//! ⌘K: the screen's commands first, then every plugin's, filtered as you
//! type. Enter runs, arrows move, Escape leaves.

use gpui::{
    App, Context, Entity, KeyBinding, Subscription, Window, actions, div, prelude::*, px, rgb,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::{Command, Plugins, current_screen_commands, dismiss, overlay, theme};

actions!(palette, [Up, Down]);

/// Rows shown at once.
const SHOWN: usize = 14;

pub struct Palette {
    input: Entity<InputState>,
    all: Vec<Command>,
    shown: Vec<Command>,
    selected: usize,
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
        self.shown = near.into_iter().take(SHOWN).cloned().collect();
        self.selected = 0;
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = Vec::new();
        let mut group = None;
        for (i, c) in self.shown.iter().enumerate() {
            if group.as_ref() != Some(&c.group) {
                group = Some(c.group.clone());
                rows.push(
                    div()
                        .px(px(10.))
                        .pt_2()
                        .pb_1()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(c.group.clone())
                        .into_any_element(),
                );
            }
            let selected = i == self.selected;
            rows.push(
                div()
                    .id(i)
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected, |el| el.bg(rgb(theme::SELECTION)))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(if selected {
                                theme::TEXT_STRONG
                            } else {
                                theme::TEXT
                            }))
                            .child(c.title.clone()),
                    )
                    .children(c.key.clone().map(|k| {
                        div()
                            .text_xs()
                            .text_color(rgb(if selected {
                                theme::TEXT_ON_SELECTION
                            } else {
                                theme::TEXT_MUTED
                            }))
                            .child(k)
                    }))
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
            .pt(px(120.))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .child(
                div()
                    .w(px(640.))
                    .h_auto()
                    .flex()
                    .flex_col()
                    .rounded(px(12.))
                    .bg(rgb(theme::OVERLAY))
                    .border_1()
                    .border_color(rgb(theme::CONTROL_EDGE))
                    .shadow_lg()
                    .overflow_hidden()
                    .child(div().p_2().child(Input::new(&self.input)))
                    .child(div().p(px(6.)).flex().flex_col().children(rows))
                    .child(
                        div()
                            .h(px(32.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .gap_4()
                            .border_t_1()
                            .border_color(rgb(theme::SEPARATOR))
                            .bg(rgb(theme::SIDEBAR))
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("↑↓ Move")
                            .child("↵ Run")
                            .child(div().flex_1())
                            .child("esc Close"),
                    ),
            )
    }
}
