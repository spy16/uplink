//! ⌘K: the screen's commands first, then every plugin's, filtered as you
//! type. Enter runs, arrows move, Escape leaves.

use gpui::{
    App, Context, Entity, KeyBinding, ScrollHandle, Subscription, Window, actions, div, point,
    prelude::*, px,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, IconName};

use crate::appearance::{self, Surface};
use crate::shell::Dismiss;
use crate::{Command, Plugins, current_screen_commands, dismiss, overlay, widgets};

actions!(palette, [Up, Down]);

const WIDTH: f32 = 640.;
/// From the window's top.
const TOP: f32 = 92.;
/// Kept clear under the palette, so it never reaches the window's bottom.
const BOTTOM: f32 = 48.;
/// About ten commands; more scroll.
const MAX_HEIGHT: f32 = 520.;

pub struct Palette {
    input: Entity<InputState>,
    all: Vec<Command>,
    shown: Vec<Command>,
    selected: usize,
    scroll: ScrollHandle,
    _sub: Subscription,
}

pub fn bindings() -> Vec<KeyBinding> {
    // The text field binds up/down itself; these are registered later, so
    // they win inside the palette.
    vec![
        KeyBinding::new("up", Up, Some("Palette > Input")),
        KeyBinding::new("down", Down, Some("Palette > Input")),
        KeyBinding::new("ctrl-p", Up, Some("Palette")),
        KeyBinding::new("ctrl-n", Down, Some("Palette")),
        // ⌘K again puts it away.
        KeyBinding::new("cmd-k", Dismiss, Some("Palette")),
        KeyBinding::new("cmd-k", Dismiss, Some("Palette > Input")),
    ]
}

pub fn open(window: &mut Window, cx: &mut App) {
    let mut all = current_screen_commands(cx);
    let plugins = cx.global::<Plugins>().clone();
    for plugin in plugins.0.iter() {
        all.extend(plugin.commands(cx));
    }
    let view = cx.new(|cx| {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search or run…"));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut Palette, _, event, window, cx| match event {
                InputEvent::Change => this.filter(cx),
                InputEvent::PressEnter { .. } => this.run(window, cx),
                _ => {}
            },
        );
        let mut palette = Palette {
            input,
            shown: Vec::new(),
            all,
            selected: 0,
            scroll: ScrollHandle::new(),
            _sub: sub,
        };
        palette.filter(cx);
        palette
    });
    overlay(view.clone().into(), window, cx);
    let input = view.read(cx).input.clone();
    input.update(cx, |i, cx| i.focus(window, cx));
}

impl Palette {
    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().to_lowercase();
        // Whole-substring matches first, then scattered ones; each in order.
        let (mut near, far): (Vec<&Command>, Vec<&Command>) = self
            .all
            .iter()
            .filter(|c| matches(&query, &c.title.to_lowercase()))
            .partition(|c| c.title.to_lowercase().contains(query.trim()));
        near.extend(far);
        self.shown = near.into_iter().cloned().collect();
        self.selected = 0;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = self.shown.get(self.selected).cloned() else {
            return;
        };
        dismiss(window, cx);
        (command.run)(window, cx);
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.shown.is_empty() {
            return;
        }
        let n = self.shown.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(n) as usize;
        // Each group's label is a row of its own above its commands.
        let labels = self.shown[..=self.selected]
            .iter()
            .enumerate()
            .filter(|(i, c)| *i == 0 || self.shown[i - 1].group != c.group)
            .count();
        self.scroll.scroll_to_item(self.selected + labels);
        cx.notify();
    }
}

/// Every character of `query`, in order, somewhere in `text`.
fn matches(query: &str, text: &str) -> bool {
    let mut chars = text.chars();
    query
        .chars()
        .filter(|c| !c.is_whitespace())
        .all(|q| chars.any(|t| t == q))
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let tallest = (window.viewport_size().height - px(TOP + BOTTOM)).min(px(MAX_HEIGHT));
        let types = &a.base.text_style;
        let hairline = a.frame.panel.hairline.0;
        let mut rows = Vec::new();
        let mut group = None;
        for (i, c) in self.shown.iter().enumerate() {
            if group.as_ref() != Some(&c.group) {
                group = Some(c.group.clone());
                rows.push(
                    a.text(div(), &types.label)
                        .pt(px(12.))
                        .pb(px(6.))
                        .px(px(20.))
                        .text_color(a.base.text.tertiary.0)
                        .child(types.label.case(&c.group))
                        .into_any_element(),
                );
            }
            let selected = i == self.selected;
            let right = match (&c.key, c.lane) {
                (Some(k), _) => {
                    let cap = widgets::keycaps(k, cx);
                    Some(if selected {
                        div().child(
                            widgets::keycap(k, cx)
                                .bg(a.accent.accent)
                                .border_color(a.accent.accent)
                                .text_color(a.accent.ink),
                        )
                    } else {
                        cap
                    })
                }
                (None, Some(lane)) => Some(
                    a.text(div(), &types.meta)
                        .text_size(px(11.5))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(a.base.text.secondary.0)
                        .child(div().size(px(8.)).rounded_full().bg(a.lane(lane)))
                        .child(lane.title()),
                ),
                (None, None) => None,
            };
            rows.push(
                div()
                    .id(i)
                    .h(px(a.base.rows.palette_item.height))
                    .mx(px(8.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(a.frame.radius.control))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .hover(|el| el.bg(a.base.fill.hover.0))
                    .when(selected, |el| {
                        el.bg(a.accent.soft).border_color(a.accent.line)
                    })
                    .when_some(c.icon, |el, icon| {
                        el.child(Icon::new(icon).size(px(a.base.icon.size)).text_color(
                            if selected {
                                a.accent.accent
                            } else {
                                a.base.text.secondary.0
                            },
                        ))
                    })
                    .child(div().flex_1().truncate().child(c.title.clone()))
                    .children(right)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.selected = i;
                        this.run(window, cx);
                    }))
                    .into_any_element(),
            );
        }
        div()
            .key_context("Palette")
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(TOP))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .child(
                widgets::panel(Surface::Overlay, cx)
                    .rounded(px(a.frame.radius.overlay))
                    .w(px(WIDTH))
                    .max_h(tallest)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .h(px(58.))
                            .px(px(20.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .border_b_1()
                            .border_color(hairline)
                            .child(
                                Icon::new(IconName::Search)
                                    .size(px(20.))
                                    .text_color(a.accent.accent),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(17.))
                                    .child(Input::new(&self.input).appearance(false)),
                            )
                            .child(widgets::keycap("⌘K", cx)),
                    )
                    .child(
                        div()
                            .id("palette-rows")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .py(px(6.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(rows),
                    )
                    .child(
                        div()
                            .h(px(42.))
                            .px(px(20.))
                            .flex()
                            .items_center()
                            .gap(px(20.))
                            .border_t_1()
                            .border_color(hairline)
                            .bg(a.base.text.chrome.alpha(0.02))
                            .child(widgets::hint("↑ ↓", "Move", cx))
                            .child(widgets::hint("↵", "Run", cx))
                            .child(div().flex_1())
                            .child(widgets::hint("⌘K", "Close", cx)),
                    ),
            )
    }
}
