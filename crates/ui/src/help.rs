//! The keys overlay: the screen's keys, then the app's.

use gpui::{App, Context, FocusHandle, Focusable, Window, div, prelude::*, px};

use crate::appearance::{self, Surface};
use crate::{Hint, widgets};

// ===== constants =====

const WIDTH: f32 = 520.;
const EVERYWHERE: [(&str, &str); 15] = [
    ("⌘K", "Commands"),
    ("⌘N", "New here"),
    ("⌃Tab", "On you"),
    ("⌘1…⌘6", "Pages"),
    ("⌘[ ⌘]", "Back, forward"),
    ("⌘⇧[ ⌘⇧]", "Tab before, after"),
    ("⌘⌥1…⌘⌥8", "Tabs"),
    ("⌘W", "Close tab"),
    ("⌘⇧T", "Reopen tab"),
    ("⌘B", "Sidebar"),
    ("⌘⇧W", "Next workspace"),
    ("⌘⇧B", "Browser"),
    ("⌘⇧L", "Light or dark"),
    ("⌘⇧, ⌘⇧.", "Text width"),
    ("Esc", "Close"),
];

// ===== public API =====

pub struct Help {
    screen: Vec<Hint>,
    focus: FocusHandle,
}

impl Help {
    pub fn new(screen: Vec<Hint>, cx: &mut Context<Self>) -> Self {
        Self {
            screen,
            focus: cx.focus_handle(),
        }
    }
}

impl Focusable for Help {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Help {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let section = |title: &str, rows: Vec<(&str, &str)>, cx: &App| {
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    a.text(div(), &a.base.text_style.label)
                        .text_color(a.base.text.tertiary.0)
                        .child(a.base.text_style.label.case(title)),
                )
                .children(rows.into_iter().map(|(k, l)| widgets::hint(k, l, cx)))
        };
        let screen: Vec<(&str, &str)> = self.screen.iter().map(|h| (h.key, &*h.label)).collect();
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .child(
                widgets::panel(Surface::Overlay, cx)
                    .rounded(px(a.frame.radius.button.max(6.)))
                    .w(px(WIDTH))
                    .p(px(24.))
                    .flex()
                    .gap(px(32.))
                    .when(!screen.is_empty(), |el| {
                        el.child(section("This screen", screen, cx).flex_1())
                    })
                    .child(section("Everywhere", EVERYWHERE.to_vec(), cx).flex_1()),
            )
    }
}
