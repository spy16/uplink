//! The plugin host's UI: the window shell, the core's screens (units and
//! their agents), and widgets plugins share. Talks to the backend only
//! through `uplink_api` views and commands.

mod ctx;
pub mod list;
mod plugin;
mod screen;
mod shell;
pub mod terminal;
pub mod theme;
mod units;

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, SystemMenuType, TitlebarOptions, WindowBounds,
    WindowOptions, actions, point, prelude::*, px, size,
};
use gpui_kit::component::{Root, Theme, ThemeMode};
use uplink_api::Host;

pub use ctx::{Ctx, concerns, host, subscribe, workspace};
pub use plugin::{Command, Hint, Page, Route, UiPlugin};
pub use screen::{AnyScreen, Screen};
pub use shell::{Plugins, current_screen_commands, dismiss, navigate, overlay, switch_workspace};
pub use units::unit_route;

use shell::Shell;

actions!(uplink, [Quit]);

/// Runs the app until it quits: the main window with the core's screens and
/// whatever `plugins` returns, made once the application is up.
pub fn run(host: Arc<Host>, plugins: impl FnOnce() -> Vec<Rc<dyn UiPlugin>> + 'static) {
    gpui_platform::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| open(host, plugins(), cx));
}

fn open(host: Arc<Host>, plugins: Vec<Rc<dyn UiPlugin>>, cx: &mut App) {
    gpui_kit::component::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    cx.set_global(terminal::palette::Palette::dark());
    let workspace = host.resolve(None).unwrap_or_default();
    cx.set_global(Ctx {
        host,
        workspace: workspace.into(),
    });

    let mut all: Vec<Rc<dyn UiPlugin>> = vec![Rc::new(units::Core)];
    all.extend(plugins);
    let all = Rc::new(all);

    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
    cx.bind_keys(Shell::bindings());
    cx.bind_keys(list::bindings());
    for plugin in all.iter() {
        cx.bind_keys(plugin.bindings());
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
                traffic_light_position: Some(point(px(18.), px(18.))),
            }),
            ..Default::default()
        },
        |window, cx| {
            let shell = cx.new(|cx| Shell::new(all, window, cx));
            cx.new(|cx| Root::new(shell, window, cx))
        },
    )
    .expect("open window");
    cx.activate(true);
}
