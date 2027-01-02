//! The plugin host's UI: the window shell, the core's screens (units and
//! their agents), and widgets plugins share. Talks to the backend only
//! through `uplink_api` views and commands.

pub mod appearance;
mod boards;
mod browser;
pub mod ctx;
mod dock;
pub mod fmt;
mod help;
mod hotkey;
pub mod list;
pub mod measure;
mod palette;
mod plugin;
mod prompt;
mod screen;
mod shell;
pub mod stream;
mod switcher;
pub mod terminal;
mod units;
pub mod widgets;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, Pixels, SystemMenuType, TitlebarOptions, WindowBounds,
    WindowOptions, actions, prelude::*, px, size,
};
use gpui_kit::component::Root;
use uplink_api::Host;
use uplink_api::core::config;

pub use boards::get as board;
pub use ctx::{Ctx, concerns, host, subscribe, workspace};
pub use plugin::{Command, Hint, Page, Route, Status, UiPlugin};
pub use prompt::{edit, prompt, prompt_described, prompt_previewed};
pub use screen::{AnyScreen, Screen, Span};
pub use shell::{
    Plugins, browse, current_screen_commands, dismiss, navigate, overlay, refresh_pages,
    switch_workspace,
};
pub use units::{blip, unit_route, unit_title};

use shell::Shell;

/// How often the config and theme files are looked at.
const RELOAD: Duration = Duration::from_secs(1);
/// Where the window was last, under `~/.uplink`.
const WINDOW: &str = "window.json";

actions!(uplink, [Quit, WiderText, NarrowerText]);

// The icons the screens use beyond gpui-kit's own.
gpui_kit::assets::icon_assets!(
    Icons,
    [
        Brain,
        Circle,
        CircleDot,
        Clock,
        FilePen,
        FoldHorizontal,
        GitPullRequest,
        Image,
        Keyboard,
        ListTodo,
        Lock,
        Palette,
        MessageSquare,
        MoveHorizontal,
        RadioTower,
        Repeat,
        SquarePen,
        Terminal,
        TramFront,
        UnfoldHorizontal,
        Wrench,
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
    appearance::init(&host.config().appearance, cx);
    let workspace = host.resolve(None).unwrap_or_default();
    cx.set_global(Ctx {
        host,
        workspace: workspace.into(),
    });
    boards::install(cx);
    measure::install(cx);

    let mut all: Vec<Rc<dyn UiPlugin>> = vec![Rc::new(units::Core)];
    all.extend(plugins);
    let all = Rc::new(all);

    cx.on_action(|_: &Quit, cx| cx.quit());
    // App-wide, not on the shell: the palette reads the shell as it opens.
    cx.on_action(|_: &shell::OpenPalette, cx| in_window(cx, palette::open));
    cx.on_action(|_: &switcher::Open, cx| in_window(cx, switcher::open));
    cx.on_action(|_: &WiderText, cx| measure::step(true, cx));
    cx.on_action(|_: &NarrowerText, cx| measure::step(false, cx));
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd->", WiderText, None),
        KeyBinding::new("cmd-<", NarrowerText, None),
    ]);
    cx.bind_keys(Shell::bindings());
    cx.bind_keys(list::bindings());
    cx.bind_keys(palette::bindings());
    cx.bind_keys(switcher::bindings());
    for plugin in all.iter() {
        cx.bind_keys(plugin.bindings());
        plugin.install(cx);
    }
    cx.bind_keys(terminal::bindings());
    cx.bind_keys(stream::bindings());
    if let Some(chord) = &ctx::host(cx).config().hotkey {
        hotkey::install(chord, cx);
    }
    dock::install(cx);
    cx.set_menus([Menu::new("Uplink").items([
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action("Quit Uplink", Quit),
    ])]);

    let bounds =
        last_bounds().unwrap_or_else(|| Bounds::centered(None, size(px(1200.), px(860.)), cx));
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
            cx.new(|cx| {
                cx.observe_window_bounds(window, |_, window, _| {
                    save_bounds(window.window_bounds().get_bounds())
                })
                .detach();
                Root::new(shell, window, cx)
            })
        },
    )
    .expect("open window");
    cx.spawn(async move |cx| {
        loop {
            let every = cx.update(|cx| appearance::get(cx).rotate);
            cx.background_executor()
                .timer(every.unwrap_or(RELOAD))
                .await;
            if every.is_some() {
                cx.update(appearance::next_backdrop);
            }
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        let mut seen = appearance::stamp();
        loop {
            cx.background_executor().timer(RELOAD).await;
            let now = appearance::stamp();
            if now != seen {
                seen = now;
                cx.update(reload);
            }
        }
    })
    .detach();
    cx.activate(true);
}

/// The look again, from the config and theme files as they are now.
pub(crate) fn reload(cx: &mut App) {
    appearance::init(&config::Config::load(None).appearance, cx);
    let lights = shell::traffic_lights(cx);
    for window in cx.windows() {
        let _ = window.update(cx, |_, window, _| window.set_traffic_light_position(lights));
    }
    cx.refresh_windows();
}

fn window_path() -> PathBuf {
    config::base_path().with_file_name(WINDOW)
}

fn last_bounds() -> Option<Bounds<Pixels>> {
    serde_json::from_slice(&std::fs::read(window_path()).ok()?).ok()
}

fn save_bounds(bounds: Bounds<Pixels>) {
    if let Ok(json) = serde_json::to_vec(&bounds) {
        let _ = std::fs::write(window_path(), json);
    }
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
