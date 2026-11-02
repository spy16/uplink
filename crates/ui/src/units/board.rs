//! What needs you on the left; what is in motion on the right.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight,
    Hsla, SharedString, Subscription, Task, Window, div, prelude::*, pulsating_between, px,
    relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_api::{Kind, Lane, Row as ApiRow, Target};

use super::{
    AddTask, Close, Defer, LeftSide, Open, RightSide, Start, Surface, commands, unit_route,
};
use crate::appearance::{self, Density};
use crate::list::{List, Row, Section};
use crate::{Hint, Route, Screen, Span, ctx, fmt, navigate, widgets};

/// One breath of a fresh row's dot.
const BREATH: Duration = Duration::from_millis(2400);
const DAY_MS: i64 = 86_400_000;
/// Untouched this long, a row on you or owed is going stale, then rotting.
const STALE_MS: i64 = 2 * DAY_MS;
const ROTTING_MS: i64 = 5 * DAY_MS;
/// The most characters of a title a section header quotes.
const SHORT_TITLE: usize = 36;
pub struct BoardScreen {
    /// Your turn.
    left: Entity<List<BoardRow>>,
    /// Working, owed and deferred.
    right: Entity<List<BoardRow>>,
    /// The keys act on the right list.
    on_right: bool,
    targets: HashMap<String, Target>,
    counts: [usize; 3],
    /// Rows on you that changed since you last opened them.
    fresh: usize,
    _events: Task<()>,
    _focus: [Subscription; 2],
}

struct BoardRow(ApiRow);

impl BoardScreen {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let left = cx.new(List::new);
        let right = cx.new(List::new);
        let events = ctx::subscribe(cx, |this, event, cx| {
            if ctx::concerns(event, cx) {
                this.reload(cx);
            }
        });
        let focus = [(&left, false), (&right, true)].map(|(list, on_right)| {
            cx.on_focus(&list.read(cx).focus_handle(), window, move |this, _, cx| {
                this.on_right = on_right;
                cx.notify();
            })
        });
        let mut screen = Self {
            left,
            right,
            on_right: false,
            targets: HashMap::new(),
            counts: [0; 3],
            fresh: 0,
            _events: events,
            _focus: focus,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let Ok(units) = host.units(&ctx::workspace(cx)) else {
            return;
        };
        let board = units.board();
        self.counts = [
            board.count(Lane::YourTurn),
            board.count(Lane::Working),
            board.count(Lane::Owed),
        ];
        self.fresh = board
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .filter(|r| r.fresh)
            .count();
        self.targets = board
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .map(|r| (r.id.clone(), r.target.clone()))
            .collect();
        let (left, right): (Vec<_>, Vec<_>) = board
            .sections
            .into_iter()
            .filter(|s| s.lane != Lane::Pinned)
            .partition(|s| s.lane == Lane::YourTurn);
        let sections = |lanes: Vec<uplink_api::Section>| -> Vec<Section<BoardRow>> {
            lanes
                .into_iter()
                .map(|s| {
                    let deferred = s.lane == Lane::Deferred;
                    Section {
                        title: s.lane.title().into(),
                        color: Some(lane_color(s.lane, cx)),
                        aside: deferred.then(|| coming_back(&s.rows).into()),
                        foldable: deferred,
                        rows: s.rows.into_iter().map(BoardRow).collect(),
                    }
                })
                .collect()
        };
        let (left, right) = (sections(left), sections(right));
        self.left.update(cx, |list, cx| list.set_sections(left, cx));
        self.right
            .update(cx, |list, cx| list.set_sections(right, cx));
        cx.notify();
    }

    fn list(&self) -> &Entity<List<BoardRow>> {
        if self.on_right {
            &self.right
        } else {
            &self.left
        }
    }

    /// Moves the keys to one list, selecting its first row if none is.
    fn side(&mut self, right: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.on_right = right;
        let list = self.list().clone();
        list.update(cx, |list, cx| {
            if list.selected().is_none() {
                list.select_first(cx);
            }
        });
        window.focus(&list.read(cx).focus_handle(), cx);
        cx.notify();
    }

    /// The selected row's unit, if it is one.
    fn selected_unit(&self, cx: &App) -> Option<String> {
        let id = self.list().read(cx).selected()?;
        match self.targets.get(id)? {
            Target::Unit(slug) => Some(slug.clone()),
            Target::Plugin { .. } => None,
        }
    }

    /// Runs `f` on the selected unit, if a unit is selected.
    fn on_unit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(String, &mut Window, &mut App),
    ) {
        if let Some(slug) = self.selected_unit(cx) {
            f(slug, window, cx);
        }
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.list().read(cx).selected().cloned() else {
            return;
        };
        match self.targets.get(&id) {
            Some(Target::Unit(slug)) => navigate(unit_route(slug), window, cx),
            Some(Target::Plugin { plugin, key }) => {
                navigate(Route::new(plugin, key.clone()), window, cx)
            }
            None => {}
        }
    }
}

/// How many deferred units come back within a day, and which is next.
fn coming_back(rows: &[ApiRow]) -> String {
    let now = now_ms();
    let soon = rows
        .iter()
        .filter(|r| r.since.is_some_and(|t| t - now < DAY_MS))
        .count();
    let next = rows
        .iter()
        .filter_map(|r| Some((r.since?, r)))
        .min_by_key(|(t, _)| *t);
    let mut parts = Vec::new();
    if soon > 0 {
        parts.push(format!("{soon} back within a day"));
    }
    match next {
        Some((t, r)) => parts.push(format!("next: {} {}", short(&r.title), fmt::ago(t))),
        None => parts.push("none dated".to_string()),
    }
    parts.join(" · ")
}

/// A title cut to fit a header.
fn short(title: &str) -> String {
    match title.char_indices().nth(SHORT_TITLE) {
        Some((at, _)) => format!("{}…", title[..at].trim_end()),
        None => title.to_string(),
    }
}

fn lane_color(lane: Lane, cx: &App) -> Hsla {
    appearance::get(cx).lane(lane)
}

impl Screen for BoardScreen {
    fn title(&self, _: &App) -> SharedString {
        "Board".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        let [on_you, working, owed] = self.counts;
        let fresh = (self.fresh > 0).then(|| {
            Span::dot(
                appearance::get(cx).accent.accent,
                format!("{} new", self.fresh),
            )
        });
        vec![
            Span::dot(lane_color(Lane::YourTurn, cx), format!("{on_you} on you")),
            Span::dot(lane_color(Lane::Working, cx), format!("{working} working")),
            Span::dot(lane_color(Lane::Owed, cx), format!("{owed} owed")),
        ]
        .into_iter()
        .chain(fresh)
        .collect()
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("↵", "Open"),
            Hint::new("J K", "Move"),
            Hint::new("H L", "Side"),
            Hint::new("D", "Defer"),
            Hint::new("T", "Add task"),
            Hint::new("S", "Start agent"),
            Hint::new("X", "Close"),
            Hint::new("⌘N", "New unit"),
            Hint::new("⌘⇧J", "Next on you"),
        ]
    }

    fn commands(&self, cx: &App) -> Vec<crate::Command> {
        self.selected_unit(cx)
            .map(|slug| commands::for_unit(&slug))
            .unwrap_or_default()
    }
}

impl Focusable for BoardScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list().read(cx).focus_handle()
    }
}

impl Render for BoardScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gap = appearance::get(cx).frame.layout.panel_gap;
        div()
            .key_context("Board")
            .size_full()
            .flex()
            .gap(px(gap))
            .on_action(cx.listener(|this, _: &Open, window, cx| this.open_selected(window, cx)))
            .on_action(cx.listener(|this, _: &LeftSide, w, cx| this.side(false, w, cx)))
            .on_action(cx.listener(|this, _: &RightSide, w, cx| this.side(true, w, cx)))
            .on_action(cx.listener(|this, _: &Defer, w, cx| this.on_unit(w, cx, commands::defer)))
            .on_action(
                cx.listener(|this, _: &AddTask, w, cx| this.on_unit(w, cx, commands::add_task)),
            )
            .on_action(cx.listener(|this, _: &Close, w, cx| this.on_unit(w, cx, commands::close)))
            .on_action(cx.listener(|this, _: &Start, w, cx| {
                this.on_unit(w, cx, |s, w, cx| commands::start(&s, w, cx))
            }))
            .on_action(cx.listener(|this, _: &Surface, w, cx| {
                this.on_unit(w, cx, |s, w, cx| commands::surface(&s, w, cx))
            }))
            .children(
                [&self.left, &self.right]
                    .map(|list| div().flex_1().min_w_0().h_full().child(list.clone())),
            )
    }
}

impl Row for BoardRow {
    type Id = String;

    fn id(&self) -> String {
        self.0.id.clone()
    }

    fn render(&self, selected: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        let a = appearance::get(cx);
        let r = &self.0;
        let types = &a.base.text_style;
        let text = &a.base.text;
        let title = a
            .text(div(), &types.row_title)
            .min_w_0()
            .text_color(if r.lane == Lane::Deferred {
                text.primary.alpha(0.74)
            } else {
                text.primary.0
            })
            .when(r.fresh, |el| el.font_weight(FontWeight::SEMIBOLD))
            .truncate()
            .child(r.title.clone());
        let context = a
            .text(div(), &types.meta)
            .min_w_0()
            .text_color(if r.asking {
                a.base.status.warn.color.0
            } else {
                text.secondary.0
            })
            .truncate()
            .child(r.context.clone());
        let mark = rot(r, cx);
        let age = a
            .text(div(), &types.mono_meta)
            .w(px(70.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .text_color(mark.unwrap_or(text.tertiary.0))
            .when(selected, |el| el.child(enter_keycap(cx)))
            .children(r.since.map(fmt::ago));
        let progress = div()
            .w(px(84.))
            .flex_shrink_0()
            .children(r.progress.map(|(d, t)| progress(d, t, cx)));
        let compact = a.density == Density::Compact;
        let m = if compact {
            a.base.rows.board_compact
        } else {
            a.base.rows.board_comfortable
        };
        let title = title.text_size(px(13.5));
        // A unit on you needs no line saying so: its progress takes the line.
        let on_you = r.lane == Lane::YourTurn && r.kind == Kind::Unit && !r.asking;
        let (title, inline, progress, below) = match (compact, on_you) {
            (true, _) => (
                title.max_w(relative(0.64)),
                Some(context.flex_1()),
                Some(progress),
                None,
            ),
            (false, false) => (title.flex_1(), None, Some(progress), Some(context)),
            (false, true) => (title.flex_1(), None, None, Some(progress)),
        };
        let line = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(r.live, |el| el.child(widgets::live_dot(live_id(r), cx)))
            .child(title)
            .children(inline)
            .children(progress)
            .child(age);
        div()
            .relative()
            .h(px(m.height))
            .py(px(m.padding_y))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .children(mark.map(bar))
            .when(r.fresh, |el| el.child(fresh_dot(r, cx)))
            .child(tile(r, m.tile, selected, mark, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(line)
                    .children(below),
            )
            .into_any_element()
    }
}

fn live_id(r: &ApiRow) -> SharedString {
    format!("live-{}", r.id).into()
}

/// Warn, then danger, as a row on you or owed goes untouched.
fn rot(r: &ApiRow, cx: &App) -> Option<Hsla> {
    let a = appearance::get(cx);
    if !matches!(r.lane, Lane::YourTurn | Lane::Owed) {
        return None;
    }
    match now_ms() - r.since? {
        idle if idle >= ROTTING_MS => Some(a.base.status.danger.color.0),
        idle if idle >= STALE_MS => Some(a.base.status.warn.color.0),
        _ => None,
    }
}

/// A short bar at the row's left edge.
fn bar(color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .left(px(2.))
        .top(px(10.))
        .bottom(px(10.))
        .w(px(3.))
        .rounded_full()
        .bg(color)
}

/// A breathing accent dot at the row's left edge.
fn fresh_dot(r: &ApiRow, cx: &App) -> impl IntoElement {
    let accent = appearance::get(cx).accent.accent;
    div()
        .absolute()
        .left(px(0.))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(
            div().size(px(7.)).rounded_full().bg(accent).with_animation(
                SharedString::from(format!("fresh-{}", r.id)),
                Animation::new(BREATH)
                    .repeat()
                    .with_easing(pulsating_between(0.3, 1.)),
                |dot, delta| dot.opacity(delta),
            ),
        )
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The kind of row, as a tinted icon on a small tile; a rotting row's tile
/// takes its colour.
fn tile(r: &ApiRow, size: f32, selected: bool, mark: Option<Hsla>, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let s = &a.base.status;
    let (icon, color) = match (r.lane, r.kind) {
        (Lane::Working, _) => (IconName::LoaderCircle, s.working.color.0),
        (Lane::Owed, _) => (IconName::Clock, s.owed.color.0),
        (Lane::Deferred, _) => (IconName::Moon, s.deferred.color.0),
        (_, Kind::Pr) => (IconName::GitPullRequest, s.warn.color.0),
        (_, Kind::Ready) => (IconName::CircleCheck, s.ok.color.0),
        (_, Kind::Failed) => (IconName::TriangleAlert, s.danger.color.0),
        (_, Kind::Unit) if selected => (IconName::Terminal, a.accent.accent),
        (_, Kind::Unit) => (IconName::Terminal, mark.unwrap_or(a.base.text.secondary.0)),
    };
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(a.frame.radius.control.max(4.)))
        .bg(mark.map_or(a.base.text.chrome.alpha(0.06), |m| m.alpha(0.14)))
        .child(Icon::new(icon).size(px(a.base.icon.size)).text_color(color))
}

/// A pip per task, the done ones filled, then `1/3`.
fn progress(done: usize, total: usize, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let p = &a.base.progress_pips;
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .gap(px(p.gap))
                .children((0..total.min(8)).map(|i| {
                    div()
                        .w(px(p.width))
                        .h(px(p.height))
                        .rounded_full()
                        .bg(if i < done { a.accent.accent } else { p.empty.0 })
                })),
        )
        .child(
            a.text(div(), &a.base.text_style.mono_meta)
                .text_color(a.base.text.tertiary.0)
                .child(format!("{done}/{total}")),
        )
}

/// The ↵ cap a selected row carries.
fn enter_keycap(cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    widgets::keycap("↵", cx)
        .bg(a.accent.accent)
        .border_color(a.accent.accent)
        .text_color(a.accent.ink)
}
