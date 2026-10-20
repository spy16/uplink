//! The core's screens: the board and a unit with its agent. Contributed
//! through [`UiPlugin`] like any plugin, but always on.

mod board;
mod fmt;
mod unit;

use gpui::{App, KeyBinding, Window, actions, prelude::*};
use gpui_kit::component::IconName;

use crate::{AnyScreen, Page, Route, UiPlugin};

pub use board::BoardScreen;
pub use unit::UnitScreen;

pub const ID: &str = "units";

actions!(units, [Open]);

pub struct Core;

impl UiPlugin for Core {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, _: &App) -> Vec<Page> {
        vec![Page {
            route: Route::new(ID, "board"),
            title: "Board".into(),
            icon: IconName::Inbox,
            pinned: false,
        }]
    }

    fn open(&self, route: &Route, window: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        let path = route.path.as_ref();
        if path == "board" {
            return Some(Box::new(cx.new(|cx| BoardScreen::new(window, cx))));
        }
        let slug = path.strip_prefix("unit/")?.to_string();
        Some(Box::new(cx.new(|cx| UnitScreen::new(slug, cx))))
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        vec![
            KeyBinding::new("enter", Open, Some("Board && !Input")),
            KeyBinding::new("cmd-]", unit::ToggleInspector, Some("Unit")),
            KeyBinding::new("cmd-shift-]", unit::NextTab, Some("Unit")),
            KeyBinding::new("cmd-enter", unit::StartAgent, Some("Unit")),
        ]
    }
}

/// Where a unit's page lives.
pub fn unit_route(slug: &str) -> Route {
    Route::new(ID, format!("unit/{slug}"))
}
