//! ⌃Tab: what waits on you, to jump to. Tab moves on while ⌃ is held, and
//! letting go of ⌃ opens the one picked.

use gpui::{
    App, Context, FocusHandle, Focusable, KeyBinding, ModifiersChangedEvent, ScrollHandle, Window,
    actions, div, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_api::{Kind, Lane, Row};

use crate::appearance::{self, Surface};
use crate::shell::current_unit;
use crate::{boards, dismiss, overlay, units, widgets};

// ===== constants =====

actions!(switcher, [Open, Next, Prev, Pick]);

const WIDTH: f32 = 560.;
/// Fixed, so it stays put as you Tab through it.
const HEIGHT: f32 = 360.;
/// Kept clear above and below it in a short window.
const MARGIN: f32 = 48.;
const ITEM_HEIGHT: f32 = 44.;

// ===== public API =====

pub struct Switcher {
    rows: Vec<Row>,
    selected: usize,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

/// The in-switcher keys come after ⌃Tab's own binding, so they win there.
pub fn bindings() -> Vec<KeyBinding> {
    let inside = Some("Switcher");
    vec![
        KeyBinding::new("ctrl-tab", Open, None),
        KeyBinding::new("ctrl-tab", Next, inside),
        KeyBinding::new("ctrl-shift-tab", Prev, inside),
        KeyBinding::new("down", Next, inside),
        KeyBinding::new("up", Prev, inside),
        KeyBinding::new("enter", Pick, inside),
    ]
}

pub fn open(window: &mut Window, cx: &mut App) {
    let here = current_unit(cx).map(|slug| format!("unit:{slug}"));
    let rows: Vec<Row> = boards::get(cx)
        .sections
        .iter()
        .filter(|s| s.lane == Lane::YourTurn)
        .flat_map(|s| s.rows.iter())
        .filter(|r| r.kind == Kind::Unit && !r.working && Some(&r.id) != here.as_ref())
        .cloned()
        .collect();
    let view = cx.new(|cx| Switcher {
        rows,
        selected: 0,
        scroll: ScrollHandle::new(),
        focus: cx.focus_handle(),
    });
    let focus = view.read(cx).focus.clone();
    overlay(view.into(), window, cx);
    window.focus(&focus, cx);
}

impl Switcher {
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.rows.len() as isize;
        if n > 0 {
            self.selected = (self.selected as isize + delta).rem_euclid(n) as usize;
            self.scroll.scroll_to_item(self.selected);
            cx.notify();
        }
    }

    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.rows.get(self.selected).map(|r| r.target.clone());
        dismiss(window, cx);
        if let Some(target) = target {
            units::open_target(&target, window, cx);
        }
    }

    fn released(&mut self, e: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !e.modifiers.control {
            self.pick(window, cx);
        }
    }
}

impl Focusable for Switcher {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let height = (window.viewport_size().height - px(2. * MARGIN)).min(px(HEIGHT));
        let types = &a.base.text_style;
        let rows = self.rows.iter().enumerate().map(|(i, r)| {
            let selected = i == self.selected;
            let icon = match r.kind {
                Kind::Unit => IconName::Terminal,
                Kind::Pr => IconName::GitPullRequest,
                Kind::Ready => IconName::CircleCheck,
                Kind::Failed => IconName::TriangleAlert,
                Kind::Reminder => IconName::Bell,
            };
            div()
                .id(i)
                .flex_shrink_0()
                .h(px(ITEM_HEIGHT))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(a.frame.radius.chip))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .hover(|el| el.bg(a.base.fill.hover.0))
                .when(selected, |el| {
                    el.bg(a.accent.soft).border_color(a.accent.line)
                })
                .child(
                    Icon::new(icon)
                        .size(px(a.base.icon.size))
                        .text_color(if selected {
                            a.accent.accent
                        } else {
                            a.base.text.secondary.0
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().truncate().text_size(px(13.5)).child(r.title.clone()))
                        .child(
                            a.text(div(), &types.meta)
                                .truncate()
                                .text_color(a.base.text.secondary.0)
                                .child(r.context.clone()),
                        ),
                )
                .children(r.mark.map(|m| widgets::mark(m, cx)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.selected = i;
                    this.pick(window, cx);
                }))
        });
        div()
            .key_context("Switcher")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .on_action(cx.listener(|this, _: &Next, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Prev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Pick, window, cx| this.pick(window, cx)))
            .on_modifiers_changed(cx.listener(Self::released))
            .child(
                widgets::panel(Surface::Overlay, cx)
                    .rounded(px(a.frame.radius.button.max(6.)))
                    .w(px(WIDTH))
                    .h(height)
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        a.text(div(), &types.label)
                            .px(px(10.))
                            .py(px(6.))
                            .text_color(a.base.text.tertiary.0)
                            .child(types.label.case("On you")),
                    )
                    .child(
                        div()
                            .id("switcher-rows")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .flex()
                            .flex_col()
                            .children(rows),
                    )
                    .when(self.rows.is_empty(), |el| {
                        el.child(
                            div()
                                .px(px(10.))
                                .pb(px(10.))
                                .text_color(a.base.text.secondary.0)
                                .child("Nothing waits on you."),
                        )
                    }),
            )
    }
}
