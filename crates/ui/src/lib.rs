//! The plugin host's UI: the window shell, the core's screens (units and
//! their agents), and widgets plugins share. Talks to the backend only
//! through `uplink_api` views and commands.

pub mod appearance;
mod boards;
mod browser;
pub mod ctx;
pub mod fmt;
mod hotkey;
pub mod list;
mod palette;
mod plugin;
mod prompt;
mod screen;
mod shell;
mod slow;
pub mod terminal;
mod units;
pub mod widgets;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, SystemMenuType, TitlebarOptions, WindowBounds,
    WindowOptions, actions, prelude::*, px, size,
};
use gpui_kit::component::{Root, Theme, ThemeMode};
use uplink_api::Host;

pub use ctx::{Ctx, concerns, host, subscribe, workspace};
pub use plugin::{Command, Hint, Page, Route, Status, UiPlugin};
pub use prompt::{edit, prompt, prompt_described, prompt_previewed};
pub use screen::{AnyScreen, Screen, Span};
pub use shell::{
    Plugins, browse, current_screen_commands, dismiss, navigate, overlay, refresh_pages,
    switch_workspace,
};
pub use units::unit_route;

use shell::Shell;

actions!(uplink, [Quit]);

// The icons the screens use beyond gpui-kit's own.
gpui_kit::assets::icon_assets!(
    Icons,
    [
        Clock,
        GitPullRequest,
        Image,
        Keyboard,
        Lock,
        MessageSquare,
        SquarePen,
        Terminal,
        X
    ]
);

/// Runs `f` in the focused window, for app-wide actions that need one. It
/// runs once the current dispatch is over: until then the window is busy.
pub fn in_window(cx: &mut App, f: impl FnOnce(&mut gpui::Window, &mut App) + 'static) {
    cx.defer(move |cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, cx| f(window, cx));
        }
    });
}

/// Shows an error as a toast; nothing on success.
pub fn report(result: anyhow::Result<()>, window: &mut gpui::Window, cx: &mut App) {
    use gpui_kit::component::{WindowExt, notification::Notification};
    if let Err(e) = result {
        window.push_notification(Notification::error(format!("{e:#}")), cx);
    }
}

/// Says something went through, as a toast.
pub fn toast(message: impl Into<gpui::SharedString>, window: &mut gpui::Window, cx: &mut App) {
    use gpui_kit::component::{WindowExt, notification::Notification};
    window.push_notification(Notification::success(message), cx);
}

/// Runs the app until it quits: the main window with the core's screens and
/// whatever `plugins` returns, made once the application is up.
pub fn run(host: Arc<Host>, plugins: impl FnOnce() -> Vec<Rc<dyn UiPlugin>> + 'static) {
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx| open(host, plugins(), cx));
}

fn open(host: Arc<Host>, plugins: Vec<Rc<dyn UiPlugin>>, cx: &mut App) {
    gpui_kit::component::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    appearance::init(&host.config().appearance, cx);
    let a = appearance::get(cx);
    let term = &a.base.text_style.terminal;
    cx.set_global(terminal::palette::Palette {
        background: a.base.surface.terminal.0,
        cursor: a.accent.accent.alpha(0.7),
        font_family: a.mono.clone(),
        font_size: term.size,
        line_height: term.line_px.map_or(1.4, |l| l / term.size),
        ..terminal::palette::Palette::dark()
    });
    let kit = Theme::global_mut(cx);
    kit.font_family = a.font.clone();
    kit.mono_font_family = a.mono.clone();
    kit.caret = a.accent.accent;
    kit.selection = a.accent.accent.alpha(0.3);
    kit.ring = a.accent.line;
    kit.foreground = a.base.text.primary.0;
    kit.muted_foreground = a.base.text.tertiary.0;
    let workspace = host.resolve(None).unwrap_or_default();
    cx.set_global(Ctx {
        host,
        workspace: workspace.into(),
    });
    slow::watch(cx);
    boards::install(cx);

    let mut all: Vec<Rc<dyn UiPlugin>> = vec![Rc::new(units::Core)];
    all.extend(plugins);
    let all = Rc::new(all);

    cx.on_action(|_: &Quit, cx| cx.quit());
    // App-wide, not on the shell: the palette reads the shell as it opens.
    cx.on_action(|_: &shell::OpenPalette, cx| in_window(cx, palette::open));
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
    cx.bind_keys(Shell::bindings());
    cx.bind_keys(list::bindings());
    cx.bind_keys(palette::bindings());
    for plugin in all.iter() {
        cx.bind_keys(plugin.bindings());
        plugin.install(cx);
    }
    cx.bind_keys(terminal::bindings());
    if let Some(chord) = &ctx::host(cx).config().hotkey {
        hotkey::install(chord, cx);
    }
    cx.set_menus([Menu::new("Uplink").items([
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action("Quit Uplink", Quit),
    ])]);

    let bounds = Bounds::centered(None, size(px(1320.), px(860.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Uplink".into()),
                appears_transparent: true,
                traffic_light_position: Some(shell::traffic_lights(cx)),
            }),
            ..Default::default()
        },
        |window, cx| {
            let shell = cx.new(|cx| Shell::new(all, window, cx));
            cx.new(|cx| Root::new(shell, window, cx))
        },
    )
    .expect("open window");
    if let Some(every) = appearance::get(cx).rotate {
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(every).await;
                cx.update(appearance::next_backdrop);
            }
        })
        .detach();
    }
    cx.activate(true);
}

/// gpui-kit's assets and the extra icons.
struct Assets;

impl gpui::AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        match Icons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path)?;
        all.extend(Icons.list(path)?);
        Ok(all)
    }
}
