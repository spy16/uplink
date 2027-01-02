//! ⌘K: the screen's commands first, then every plugin's, filtered as you
//! type. A leading [`PREFIXES`] character searches one kind of thing instead;
//! `@` what the unit on show links to, opened in the browser pane.
//! Enter runs, arrows move, Escape leaves.

use gpui::{
    App, Context, Entity, KeyBinding, ScrollHandle, Subscription, Task, Window, actions, div,
    point, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::appearance::{self, Surface};
use crate::measure;
use crate::shell::Dismiss;
use crate::shell::current_unit;
use crate::{Command, Plugins, browse, ctx, current_screen_commands, dismiss, overlay, widgets};
use uplink_api::{Resource, ResourceKind};

actions!(palette, [Up, Down]);

const WIDTH: f32 = 680.;
/// Kept clear above and below it in a short window.
const MARGIN: f32 = 48.;
/// Its height, fixed so it stays put while the list narrows.
const HEIGHT: f32 = 520.;
const ITEM_HEIGHT: f32 = 34.;
/// What a leading character searches: `>` units, `#` deferred, `?` notes,
/// `@` the unit's links.
const PREFIXES: [char; 4] = ['>', '#', '?', LINKED];
const LINKED: char = '@';

pub struct Palette {
    input: Entity<InputState>,
    all: Vec<Command>,
    shown: Vec<Command>,
    /// What the unit on show links to, once loaded.
    linked: Vec<Command>,
    selected: usize,
    scroll: ScrollHandle,
    _sub: Subscription,
    /// Loads [`Self::linked`], from the first `@` on.
    linking: Option<Task<()>>,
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
    for plugin in plugins.0.iter().filter(|p| crate::ctx::on(p.id(), cx)) {
        all.extend(plugin.commands(cx));
    }
    if appearance::get(cx).backdrops.len() > 1 {
        all.push(
            Command::new("Appearance", "Next backdrop", |_, cx| {
                appearance::next_backdrop(cx)
            })
            .icon(gpui_kit::assets::IconName::Image),
        );
    }
    all.extend([
        Command::new("Appearance", "Wider text", |_, cx| measure::step(true, cx))
            .key("⌘⇧.")
            .icon(gpui_kit::assets::IconName::UnfoldHorizontal),
        Command::new("Appearance", "Narrower text", |_, cx| {
            measure::step(false, cx)
        })
        .key("⌘⇧,")
        .icon(gpui_kit::assets::IconName::FoldHorizontal),
    ]);
    if measure::set_to(cx).is_some() {
        all.push(
            Command::new("Appearance", "Text at its usual width", |_, cx| {
                measure::set(None, cx)
            })
            .icon(gpui_kit::assets::IconName::MoveHorizontal),
        );
    }
    all.push(
        Command::new("Help", "Keyboard shortcuts", crate::shell::keys)
            .icon(gpui_kit::assets::IconName::Keyboard),
    );
    let current = appearance::get(cx).theme().map(str::to_string);
    for (id, name) in uplink_api::core::theme::all() {
        let on = current.as_deref() == Some(id.as_str());
        let mut command = Command::new("Themes", format!("Theme: {name}"), move |window, cx| {
            let chosen = uplink_api::core::theme::choose(&id).map_err(anyhow::Error::from);
            let ok = chosen.is_ok();
            crate::report(chosen, window, cx);
            if ok {
                crate::reload(cx);
            }
        })
        .icon(gpui_kit::assets::IconName::Palette);
        if on {
            command = command.aside("current");
        }
        all.push(command);
    }
    let view = cx.new(|cx| {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search or run…   > units   # deferred   ? notes   @ linked")
        });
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
            linked: Vec::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            _sub: sub,
            linking: None,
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
        let text = self.input.read(cx).value().trim().to_string();
        let plugins = cx.global::<Plugins>().clone();
        let prefix = text.chars().next().filter(|c| PREFIXES.contains(c));
        let (pool, query, key): (Vec<Command>, String, fn(&Command) -> String) = match prefix {
            Some(LINKED) => {
                self.link(cx);
                (self.linked.clone(), text[1..].trim().to_lowercase(), label)
            }
            Some(p) => (
                plugins
                    .0
                    .iter()
                    .filter(|plugin| crate::ctx::on(plugin.id(), cx))
                    .flat_map(|plugin| plugin.search(p, cx))
                    .collect(),
                text[p.len_utf8()..].trim().to_lowercase(),
                |c| c.title.to_lowercase(),
            ),
            None => (self.all.clone(), text.to_lowercase(), label),
        };
        // Whole-substring matches first, then scattered ones; each in order.
        let (mut near, far): (Vec<Command>, Vec<Command>) = pool
            .into_iter()
            .filter(|c| matches(&query, &key(c)))
            .partition(|c| key(c).contains(&query));
        near.extend(far);
        self.shown = near;
        if self.shown.is_empty() && prefix.is_none() && !text.is_empty() {
            self.shown = plugins
                .0
                .iter()
                .flat_map(|p| p.fallback(&text, cx))
                .collect();
        }
        self.selected = 0;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn link(&mut self, cx: &mut Context<Self>) {
        if self.linking.is_some() {
            return;
        }
        let Some(slug) = current_unit(cx) else {
            self.linking = Some(Task::ready(()));
            return;
        };
        self.linking = Some(ctx::load(
            cx,
            move |host, ws| host.units(ws).and_then(|u| u.resources(&slug)),
            |this, found, cx| {
                this.linked = found.unwrap_or_default().into_iter().map(link).collect();
                if this.input.read(cx).value().trim().starts_with(LINKED) {
                    this.filter(cx);
                }
            },
        ));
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
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }
}

/// A link of the unit's.
fn link(r: Resource) -> Command {
    let (group, icon) = match r.kind {
        ResourceKind::Page => ("Page", IconName::BookOpen),
        ResourceKind::Artifact => ("Artifact", IconName::Globe),
        ResourceKind::Markdown => ("Markdown", IconName::FileText),
        ResourceKind::Pr => ("PR", IconName::GitPullRequest),
    };
    let url = r.url;
    let command =
        Command::new(group, r.title, move |window, cx| browse(&url, window, cx)).icon(icon);
    match r.aside {
        Some(aside) => command.aside(aside),
        None => command,
    }
}

/// What a command is found by and shown as: `group: title`.
fn label(c: &Command) -> String {
    format!("{}: {}", c.group, c.title).to_lowercase()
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
        let height = (window.viewport_size().height - px(2. * MARGIN)).min(px(HEIGHT));
        let types = &a.base.text_style;
        let mut rows = Vec::new();
        for (i, c) in self.shown.iter().enumerate() {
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
                        .text_size(px(13.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(a.base.text.secondary.0)
                        .child(div().size(px(8.)).rounded_full().bg(a.lane(lane)))
                        .child(lane.title()),
                ),
                (None, None) => c.aside.clone().map(|aside| {
                    a.text(div(), &types.mono_meta)
                        .text_color(a.base.text.tertiary.0)
                        .child(aside)
                }),
            };
            rows.push(
                div()
                    .id(i)
                    .h(px(ITEM_HEIGHT))
                    .mx(px(6.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(15.))
                    .rounded(px(a.frame.radius.chip))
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
                    .child(
                        div().flex_1().min_w_0().truncate().child(
                            gpui::StyledText::new(format!(
                                "{}: {}",
                                c.group.to_lowercase(),
                                c.title
                            ))
                            .with_highlights([(
                                0..c.group.len() + 1,
                                gpui::HighlightStyle::color(a.base.text.tertiary.0),
                            )]),
                        ),
                    )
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
            .items_center()
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .child(
                widgets::panel(Surface::Overlay, cx)
                    .rounded(px(a.frame.radius.button.max(6.)))
                    .w(px(WIDTH))
                    .h(height)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div().p(px(6.)).child(
                            div()
                                .h(px(38.))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .text_size(px(16.))
                                .rounded(px(a.frame.radius.chip))
                                .bg(a.base.surface.well.alpha(0.8))
                                .border_1()
                                .border_color(a.accent.line)
                                .child(Input::new(&self.input).appearance(false)),
                        ),
                    )
                    .child(
                        div()
                            .id("palette-rows")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .pb(px(6.))
                            .flex()
                            .flex_col()
                            .children(rows),
                    ),
            )
    }
}
