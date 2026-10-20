//! The core's screens: the board and a unit with its agent. Contributed
//! through [`UiPlugin`] like any plugin, but always on.

mod board;
mod fmt;

use gpui::{App, KeyBinding, Window, actions, prelude::*};
use gpui_kit::component::IconName;

use crate::{AnyScreen, Page, Route, UiPlugin};

pub use board::BoardScreen;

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
        match route.path.as_ref() {
            "board" => Some(Box::new(cx.new(|cx| BoardScreen::new(window, cx)))),
            _ => None,
        }
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        vec![KeyBinding::new("enter", Open, Some("Board && !Input"))]
    }
}

/// Where a unit's page lives.
pub fn unit_route(slug: &str) -> Route {
    Route::new(ID, format!("unit/{slug}"))
}
