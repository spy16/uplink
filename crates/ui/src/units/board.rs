//! Every unit in one list: the week's pins, then what is on you, then what
//! is in motion. The selected unit can sit beside it.

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, Hsla, SharedString,
    Subscription, WeakEntity, Window, div, prelude::*, px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_api::core::workspace::WEEK_MAX;
use uplink_api::{Board, Kind, Lane, Row as ApiRow, Target, UnitView};

use super::{
    AddTask, Close, Defer, NextFilter, Open, Start, Surface, ToggleWeek, commands, unit_route,
};
use crate::appearance::{self, Density, Group, Surface as Panel};
use crate::boards::Boards;
use crate::list::{List, Row, Section};
use crate::{Hint, Route, Screen, Span, boards, ctx, fmt, navigate, widgets};

/// The dot of a unit on you that you have not opened.
const UNREAD_DOT: f32 = 8.;
const DAY_MS: i64 = 86_400_000;
const WEEK_MS: i64 = 7 * DAY_MS;
/// Untouched this long, a row on you or owed is going stale, then rotting.
const STALE_MS: i64 = 2 * DAY_MS;
const ROTTING_MS: i64 = 5 * DAY_MS;
/// The most characters of a title a section header quotes.
const SHORT_TITLE: usize = 36;
const PREVIEW_WIDTH: f32 = 420.;

pub struct BoardScreen {
    this: WeakEntity<Self>,
    list: Entity<List<BoardRow>>,
    /// Which of Your turn's rows show.
    filter: Filter,
    /// How many of Your turn's rows each filter keeps.
    kept: [usize; FILTERS.len()],
    /// How Your turn was split at the last reload.
    group: Group,
    targets: HashMap<String, Target>,
    /// Ids of the rows pinned for this week.
    week: HashSet<String>,
    counts: [usize; 3],
    /// Rows on you that changed since you last opened them.
    fresh: usize,
    /// The selected unit, while the preview shows.
    preview: Option<UnitView>,
    _subscriptions: [Subscription; 3],
}

struct BoardRow(ApiRow);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Unread,
    You,
    Agent,
}

const FILTERS: [Filter; 4] = [Filter::All, Filter::Unread, Filter::You, Filter::Agent];

impl BoardScreen {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(List::new);
        let subscriptions = [
            cx.observe_global::<Boards>(|this, cx| this.reload(cx)),
            appearance::observe(cx, |this, cx| {
                if appearance::get(cx).board.group != this.group {
                    this.reload(cx);
                }
                this.load_preview(cx);
            }),
            cx.observe(&list, |this, _, cx| this.load_preview(cx)),
        ];
        let mut screen = Self {
            this: cx.entity().downgrade(),
            list,
            filter: Filter::All,
            kept: [0; FILTERS.len()],
            group: Group::Lane,
            targets: HashMap::new(),
            week: HashSet::new(),
            counts: [0; 3],
            fresh: 0,
            preview: None,
            _subscriptions: subscriptions,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let board = Board::clone(&boards::get(cx));
        self.counts = [Lane::YourTurn, Lane::Working, Lane::Owed].map(|l| count(&board, l));
        let rows = || board.sections.iter().flat_map(|s| &s.rows);
        self.fresh = rows().filter(|r| r.fresh).count();
        self.targets = rows().map(|r| (r.id.clone(), r.target.clone())).collect();
        self.week = rows().filter(|r| r.week).map(|r| r.id.clone()).collect();
        self.group = appearance::get(cx).board.group;

        let mut week = Vec::new();
        let mut yours = Vec::new();
        let mut rest = Vec::new();
        for s in board.sections {
            let (pinned, rows): (Vec<ApiRow>, Vec<ApiRow>) =
                s.rows.into_iter().filter(is_unit).partition(|r| r.week);
            week.extend(pinned);
            match s.lane {
                Lane::Pinned => {}
                Lane::YourTurn => yours = rows,
                lane => rest.push((lane, rows)),
            }
        }
        self.kept = FILTERS.map(|f| yours.iter().filter(|r| f.keeps(r)).count());
        let filter = self.filter;
        yours.retain(|r| filter.keeps(r));

        let a = appearance::get(cx);
        let lane = |lane: Lane, title: SharedString, rows: Vec<ApiRow>| {
            let deferred = lane == Lane::Deferred;
            Section {
                title,
                color: Some(a.lane(lane)),
                aside: deferred.then(|| coming_back(&rows).into()),
                foldable: deferred,
                rows: rows.into_iter().map(BoardRow).collect(),
            }
        };
        let mut sections = Vec::new();
        if !week.is_empty() {
            sections.push(Section {
                title: "This week".into(),
                color: Some(a.accent.accent),
                aside: Some(format!("{} of {WEEK_MAX} · until Sunday", week.len()).into()),
                foldable: false,
                rows: week.into_iter().map(BoardRow).collect(),
            });
        }
        match self.group {
            Group::Lane => {
                sections.push(lane(Lane::YourTurn, Lane::YourTurn.title().into(), yours))
            }
            Group::Age => sections.extend(
                by_age(yours)
                    .into_iter()
                    .filter(|(_, rows)| !rows.is_empty())
                    .map(|(title, rows)| lane(Lane::YourTurn, title.into(), rows)),
            ),
        }
        sections.extend(
            rest.into_iter()
                .map(|(l, rows)| lane(l, l.title().into(), rows)),
        );
        self.list
            .update(cx, |list, cx| list.set_sections(sections, cx));
        self.load_preview(cx);
        cx.notify();
    }

    /// Reads the selected unit again when the preview shows.
    fn load_preview(&mut self, cx: &mut Context<Self>) {
        let slug = appearance::get(cx)
            .board
            .preview
            .then(|| self.selected_unit(cx))
            .flatten();
        let host = ctx::host(cx);
        let ws = ctx::workspace(cx);
        self.preview = slug.and_then(|slug| host.units(&ws).ok()?.unit(&slug).ok());
        cx.notify();
    }

    fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.reload(cx);
    }

    fn next_filter(&mut self, cx: &mut Context<Self>) {
        let at = FILTERS.iter().position(|f| *f == self.filter).unwrap_or(0);
        self.set_filter(FILTERS[(at + 1) % FILTERS.len()], cx);
    }

    /// The selected row's unit, if it is one.
    fn selected_unit(&self, cx: &App) -> Option<String> {
        let id = self.list.read(cx).selected()?;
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

    /// Pins the selected unit for this week, or unpins it.
    fn toggle_week(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self
            .list
            .read(cx)
            .selected()
            .is_some_and(|id| !self.week.contains(id));
        self.on_unit(window, cx, |slug, w, cx| commands::week(&slug, on, w, cx));
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.list.read(cx).selected().cloned() else {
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

    /// The selected unit's open tasks and PRs.
    fn render_preview(&self, cx: &App) -> AnyElement {
        let a = appearance::get(cx);
        let types = &a.base.text_style;
        let text = &a.base.text;
        let panel = widgets::panel(Panel::Card, cx)
            .id("board-preview")
            .w(px(PREVIEW_WIDTH))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(10.));
        let Some(u) = &self.preview else {
            return panel
                .child(
                    a.text(div(), &types.meta)
                        .text_color(text.tertiary.0)
                        .child("Select a unit"),
                )
                .into_any_element();
        };
        let (done, total) = u.progress;
        let open = u.tasks.iter().filter(|t| !t.done).map(|t| {
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(widgets::checkbox(false, 14., cx).mt(px(2.)))
                .child(
                    a.text(div(), &types.body)
                        .min_w_0()
                        .text_color(text.primary.0)
                        .child(format!("@{} {}", t.who, t.what)),
                )
        });
        let prs = u.prs.iter().map(|p| {
            a.text(div(), &types.meta)
                .flex()
                .gap(px(8.))
                .child(div().text_color(text.primary.0).child(p.label.clone()))
                .children(
                    p.state
                        .clone()
                        .map(|s| div().text_color(text.tertiary.0).child(s)),
                )
                .children(p.title.clone().map(|t| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(text.secondary.0)
                        .child(t)
                }))
        });
        panel
            .child(
                a.text(div(), &types.heading)
                    .text_color(text.primary.0)
                    .child(u.title.clone()),
            )
            .child(
                a.text(div(), &types.meta)
                    .text_color(text.secondary.0)
                    .child(format!("{done}/{total} done · {} open", total - done)),
            )
            .children(open)
            .when(!u.prs.is_empty(), |el| {
                el.child(
                    a.text(div(), &types.label)
                        .mt(px(6.))
                        .text_color(text.tertiary.0)
                        .child("PRs"),
                )
                .children(prs)
            })
            .into_any_element()
    }
}

/// Plugins' rows count on their own sidebar pages; the board lists units.
fn is_unit(r: &ApiRow) -> bool {
    matches!(r.target, Target::Unit(_))
}

/// A lane's units.
pub(super) fn count(board: &Board, lane: Lane) -> usize {
    board
        .sections
        .iter()
        .find(|s| s.lane == lane)
        .map_or(0, |s| s.rows.iter().filter(|r| is_unit(r)).count())
}

/// Your turn split by how long each row has waited, oldest first.
fn by_age(rows: Vec<ApiRow>) -> [(&'static str, Vec<ApiRow>); 3] {
    let now = now_ms();
    let mut out = [
        ("Your turn · over a week", Vec::new()),
        ("Your turn · 1 to 7 days", Vec::new()),
        ("Your turn · today", Vec::new()),
    ];
    for r in rows {
        let at = match now - r.since.unwrap_or(now) {
            idle if idle >= WEEK_MS => 0,
            idle if idle >= DAY_MS => 1,
            _ => 2,
        };
        out[at].1.push(r);
    }
    out
}

impl Filter {
    fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Unread => "Unread",
            Filter::You => "@you",
            Filter::Agent => "@agent",
        }
    }

    fn keeps(self, r: &ApiRow) -> bool {
        match self {
            Filter::All => true,
            Filter::Unread => r.fresh,
            Filter::You => r.who == "you",
            Filter::Agent => r.who == "agent",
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

    /// The filters on Your turn, each with how many rows it keeps.
    fn status(&self, cx: &App) -> Option<AnyElement> {
        let a = appearance::get(cx);
        let chips = FILTERS.iter().zip(self.kept).map(|(&f, n)| {
            let on = f == self.filter;
            let this = self.this.clone();
            a.text(div(), &a.base.text_style.meta)
                .id(f.label())
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(26.))
                .px(px(10.))
                .rounded(px(a.frame.radius.button))
                .cursor_pointer()
                .map(|el| {
                    if on {
                        el.bg(a.accent.soft)
                            .border_1()
                            .border_color(a.accent.line)
                            .text_color(a.base.text.primary.0)
                    } else {
                        el.bg(a.base.fill.raised.0)
                            .text_color(a.base.text.secondary.0)
                            .hover(|el| el.bg(a.base.fill.hover.0))
                    }
                })
                .child(f.label())
                .child(
                    a.text(div(), &a.base.text_style.mono_meta)
                        .text_color(a.base.text.tertiary.0)
                        .child(n.to_string()),
                )
                .on_click(move |_, _, cx| {
                    this.update(cx, |this, cx| this.set_filter(f, cx)).ok();
                })
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .children(chips)
                .into_any_element(),
        )
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("↵", "Open"),
            Hint::new("J K", "Move"),
            Hint::new("P", "This week"),
            Hint::new("F", "Filter"),
            Hint::new("D", "Defer"),
            Hint::new("T", "Add task"),
            Hint::new("S", "Start agent"),
            Hint::new("X", "Close"),
            Hint::new("⌘N", "New unit"),
            Hint::new("⌘⇧J", "Next on you"),
        ]
    }

    fn commands(&self, cx: &App) -> Vec<crate::Command> {
        let Some(slug) = self.selected_unit(cx) else {
            return Vec::new();
        };
        let on = !self.week.contains(&format!("unit:{slug}"));
        let title = if on {
            "Pin for this week"
        } else {
            "Unpin from this week"
        };
        let pin = slug.clone();
        let mut out = commands::for_unit(&slug);
        out.push(
            crate::Command::new("This unit", title, move |w, cx| {
                commands::week(&pin, on, w, cx)
            })
            .key("P")
            .icon(IconName::Pin),
        );
        out
    }
}

impl Focusable for BoardScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle()
    }
}

impl Render for BoardScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let preview = a.board.preview.then(|| self.render_preview(cx));
        let list = if self.targets.is_empty() {
            first_steps(cx).into_any_element()
        } else {
            self.list.clone().into_any_element()
        };
        div()
            .key_context("Board")
            .size_full()
            .flex()
            .items_start()
            .gap(px(a.frame.layout.panel_gap))
            .on_action(cx.listener(|this, _: &Open, window, cx| this.open_selected(window, cx)))
            .on_action(cx.listener(|this, _: &NextFilter, _, cx| this.next_filter(cx)))
            .on_action(cx.listener(|this, _: &ToggleWeek, w, cx| this.toggle_week(w, cx)))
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
            .child(div().flex_1().min_w_0().h_full().child(list))
            .children(preview)
    }
}

/// What to do first, while there is nothing on the board.
fn first_steps(cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let types = &a.base.text_style;
    let (title, next) = if ctx::host(cx).workspaces().is_empty() {
        (
            "No workspace yet",
            "Run `uplink init ~/uplink` in a terminal, then open Uplink again.",
        )
    } else {
        (
            "No units yet",
            "⌘N opens one, or `uplink new <title>` in a terminal.",
        )
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .child(a.text(div(), &types.heading).child(title))
        .child(
            a.text(div(), &types.body)
                .text_color(a.base.text.secondary.0)
                .child(next),
        )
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
        let on_you = r.lane == Lane::YourTurn && r.kind == Kind::Unit;
        let unread = r.fresh;
        let quiet = r.lane == Lane::Deferred || (on_you && !unread);
        let title = a
            .text(div(), &types.row_title)
            .min_w_0()
            .text_size(px(13.5))
            .text_color(if quiet {
                text.primary.alpha(0.74)
            } else {
                text.primary.0
            })
            .when(unread, |el| el.font_weight(FontWeight::SEMIBOLD))
            .truncate()
            .child(r.title.clone());
        let context = a
            .text(div(), &types.meta)
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_color(if r.asking {
                a.base.status.warn.color.0
            } else if quiet {
                text.tertiary.0
            } else {
                text.secondary.0
            })
            .when(on_you && !r.asking, |el| {
                el.child(widgets::owner(&r.who, &a))
            })
            .child(div().min_w_0().truncate().child(r.context.clone()));
        let stale = rot(r, cx);
        let age = a
            .text(div(), &types.mono_meta)
            .w(px(70.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .text_color(stale.unwrap_or(text.tertiary.0))
            .when(selected, |el| el.child(enter_keycap(cx)))
            .children(r.since.map(fmt::ago));
        let done = a
            .text(div(), &types.mono_meta)
            .flex_shrink_0()
            .text_color(text.tertiary.0)
            .children(r.progress.map(|(done, total)| format!("{done}/{total}")));
        let compact = a.density == Density::Compact;
        let m = if compact {
            a.base.rows.board_compact
        } else {
            a.base.rows.board_comfortable
        };
        let (title, inline, below) = if compact {
            (title.max_w(relative(0.64)), Some(context.flex_1()), None)
        } else {
            (title.flex_1(), None, Some(context))
        };
        let line = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(title)
            .children(inline)
            .children(r.mark.map(|m| widgets::mark(m, cx)))
            .child(done)
            .child(age);
        div()
            .relative()
            .h(px(m.height))
            .py(px(m.padding_y))
            .px(px(10.))
            .rounded(px(a.frame.radius.control))
            .when(unread, |el| el.bg(a.base.fill.raised.0))
            .flex()
            .items_center()
            .gap(px(12.))
            .children(stale.map(bar))
            .child(tile(r, m.tile, selected, stale, cx))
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

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// What the row is, where the eye lands first. A unit on you says how it
/// stands: an accent dot until you open it, a question while its agent asks,
/// then a bare glyph. Every other row is its kind as a tinted icon on a tile,
/// which takes a rotting row's colour.
fn tile(r: &ApiRow, size: f32, selected: bool, stale: Option<Hsla>, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let s = &a.base.status;
    let on_you = r.lane == Lane::YourTurn && r.kind == Kind::Unit;
    let tile = div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(a.frame.radius.control.max(4.)));
    if on_you && r.fresh && !r.asking {
        return tile
            .bg(a.accent.soft)
            .border_1()
            .border_color(a.accent.line)
            .child(
                div()
                    .size(px(UNREAD_DOT))
                    .rounded_full()
                    .bg(a.accent.accent),
            );
    }
    let (icon, color) = match (r.lane, r.kind) {
        (Lane::Working, _) => (IconName::LoaderCircle, s.working.color.0),
        (Lane::Owed, _) => (IconName::Clock, s.owed.color.0),
        (Lane::Deferred, _) => (IconName::Moon, s.deferred.color.0),
        (_, Kind::Pr) => (IconName::GitPullRequest, s.warn.color.0),
        (_, Kind::Ready) => (IconName::CircleCheck, s.ok.color.0),
        (_, Kind::Failed) => (IconName::TriangleAlert, s.danger.color.0),
        (_, Kind::Unit) if r.asking => (IconName::MessageCircleQuestionMark, s.warn.color.0),
        (_, Kind::Unit) if selected => (IconName::Terminal, a.accent.accent),
        (_, Kind::Unit) => (IconName::Terminal, stale.unwrap_or(a.base.text.tertiary.0)),
    };
    let fill = match stale {
        Some(stale) => stale.alpha(0.14),
        None if r.asking => a.tint(s.warn),
        None if on_you => gpui::transparent_black(),
        None => a.base.text.chrome.alpha(0.06),
    };
    tile.bg(fill)
        .child(Icon::new(icon).size(px(a.base.icon.size)).text_color(color))
}

/// The ↵ cap a selected row carries.
fn enter_keycap(cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    widgets::keycap("↵", cx)
        .bg(a.accent.accent)
        .border_color(a.accent.accent)
        .text_color(a.accent.ink)
}
