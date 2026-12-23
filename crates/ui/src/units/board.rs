//! Every unit in one list: the week's pins, then what is on you, then what
//! is in motion. The selected unit can sit beside it.

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight, Hsla,
    SharedString, Subscription, WeakEntity, Window, div, linear_color_stop, linear_gradient,
    prelude::*, px, relative,
};
use gpui_kit::assets::IconName;
use uplink_api::core::workspace::WEEK_MAX;
use uplink_api::{Board, Lane, Row as ApiRow, Target, TaskView, Turn, UnitPr, UnitView};

use super::{
    AddTask, Close, Defer, FocusOnly, NextFilter, Open, OpenPr1, OpenPr2, OpenPr3, OpenPr4, Start,
    Surface, ToggleWeek, avatar, commands, focus_only, toggle_focus_only, unit_route,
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
/// How many PRs and next tasks the preview lists.
const PREVIEW_PRS: usize = 4;
const PREVIEW_TASKS: usize = 3;
const EMBLEM: f32 = 52.;
const NEXT_AVATAR: f32 = 18.;
/// The blocks a row's progress is drawn in.
const BLOCKS: usize = 10;

pub struct BoardScreen {
    this: WeakEntity<Self>,
    list: Entity<List<BoardRow>>,
    /// Which of On deck's rows show.
    filter: Filter,
    /// How many of On deck's rows each filter keeps.
    kept: [usize; FILTERS.len()],
    /// How On deck was split at the last reload.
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
        let rows = || board.sections.iter().flat_map(|s| &s.rows);
        self.counts = [
            count(&board, Lane::YourTurn),
            rows().filter(|r| is_unit(r) && r.working).count(),
            count(&board, Lane::Owed),
        ];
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
        week.sort_by_key(|r| r.working);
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
        let focus = focus_only(cx);
        if focus || !week.is_empty() {
            let mode = if focus { " · ⇧F shows all" } else { "" };
            sections.push(Section {
                title: "Focus".into(),
                color: Some(a.accent.accent),
                aside: Some(format!("{} of {WEEK_MAX} · until Sunday{mode}", week.len()).into()),
                foldable: false,
                rows: week.into_iter().map(BoardRow).collect(),
            });
        }
        if !focus {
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
        }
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

    /// Opens the preview's `i`th PR in the browser.
    fn open_pr(&mut self, i: usize, cx: &mut Context<Self>) {
        let url = self
            .preview
            .as_ref()
            .and_then(|u| shown_prs(u).get(i)?.url.clone());
        if let Some(url) = url {
            cx.open_url(&url);
        }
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

    /// The selected unit: a banner in its state's colour, what it waits on,
    /// its PRs and its next tasks.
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
            .flex()
            .flex_col();
        let Some(u) = &self.preview else {
            return panel
                .p(px(20.))
                .child(
                    a.text(div(), &types.meta)
                        .text_color(text.tertiary.0)
                        .child("Select a unit"),
                )
                .into_any_element();
        };
        let (done, total) = u.progress;
        let open: Vec<&TaskView> = u.tasks.iter().filter(|t| !t.done).collect();
        let owed = |who: &str| open.iter().filter(|t| t.who == who).count();
        let open_prs = u
            .prs
            .iter()
            .filter(|p| p.state.as_deref() == Some("open"))
            .count();
        let pills = [
            Some(format!("{done} / {total} done")),
            (owed("agent") > 0).then(|| format!("{} agent", owed("agent"))),
            (owed("you") > 0).then(|| format!("{} you", owed("you"))),
            (open_prs > 0).then(|| format!("{open_prs} PRs open")),
        ];
        let white = gpui::white();
        let color = state_color(u, cx);
        let shifted = Hsla {
            h: (color.h + 0.08) % 1.,
            ..color
        };
        let fraction = if total == 0 {
            0.
        } else {
            done as f32 / total as f32
        };
        let banner =
            div()
                .p(px(20.))
                .rounded_t(px(a.frame.radius.panel))
                .bg(linear_gradient(
                    135.,
                    linear_color_stop(color, 0.),
                    linear_color_stop(shifted, 1.),
                ))
                .text_color(white)
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .child(avatar::blob(&u.slug, EMBLEM, None, false, cx))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    a.text(div(), &types.label)
                                        .text_color(white.alpha(0.85))
                                        .child(state_label(u)),
                                )
                                .child(a.text(div(), &types.title).child(u.title.clone())),
                        ),
                )
                .child(div().flex().flex_wrap().gap(px(8.)).children(
                    pills.into_iter().flatten().map(|pill| {
                        a.text(div(), &types.meta)
                            .font_weight(FontWeight::SEMIBOLD)
                            .px(px(11.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(white.alpha(0.18))
                            .child(pill)
                    }),
                ))
                .child(
                    div().h(px(6.)).rounded_full().bg(white.alpha(0.25)).child(
                        div()
                            .h_full()
                            .w(relative(fraction))
                            .rounded_full()
                            .bg(white),
                    ),
                );
        let heading = |title: &'static str| {
            a.text(div(), &types.label)
                .text_color(text.tertiary.0)
                .child(title)
        };
        let prs = shown_prs(u)
            .into_iter()
            .enumerate()
            .map(|(i, p)| pr_card(i, p, cx));
        let next = open.iter().take(PREVIEW_TASKS).map(|t| {
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(match t.who.as_str() {
                    "agent" => avatar::blob(&u.slug, NEXT_AVATAR, None, false, cx),
                    who => avatar::person(who, cx)
                        .size(px(NEXT_AVATAR))
                        .flex_shrink_0()
                        .into_any_element(),
                })
                .when(!matches!(t.who.as_str(), "agent" | "you"), |el| {
                    el.child(widgets::owner(&t.who, &a))
                })
                .child(
                    a.text(div(), &types.body)
                        .min_w_0()
                        .text_color(text.primary.0)
                        .child(t.what.clone()),
                )
        });
        panel
            .child(banner)
            .child(
                div()
                    .p(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(heading("Summary"))
                    .child(
                        a.text(div(), &types.body)
                            .text_color(text.primary.0)
                            .child(summary(u)),
                    )
                    .when(!u.prs.is_empty(), |el| {
                        el.child(heading("Pull requests").mt(px(8.))).children(prs)
                    })
                    .when(!open.is_empty(), |el| {
                        el.child(heading("Up next").mt(px(8.))).children(next)
                    }),
            )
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
        .map_or(0, |s| {
            s.rows.iter().filter(|r| is_unit(r) && !r.working).count()
        })
}

/// On deck split by how long each row has waited, oldest first.
fn by_age(rows: Vec<ApiRow>) -> [(&'static str, Vec<ApiRow>); 3] {
    let now = now_ms();
    let mut out = [
        ("On deck · over a week", Vec::new()),
        ("On deck · 1 to 7 days", Vec::new()),
        ("On deck · today", Vec::new()),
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
            Span::dot(
                appearance::get(cx).base.status.working.color.0,
                format!("{working} working"),
            ),
            Span::dot(lane_color(Lane::Owed, cx), format!("{owed} owed")),
        ]
        .into_iter()
        .chain(fresh)
        .collect()
    }

    /// The filters on On deck, each with how many rows it keeps.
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
            Hint::new("P", "Focus"),
            Hint::new("⇧F", "Focus only"),
            Hint::new("1–4", "Open PR"),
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
            "Add to Focus"
        } else {
            "Remove from Focus"
        };
        let pin = slug.clone();
        let mut out = commands::for_unit(&slug, cx);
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
            .on_action(cx.listener(|this, _: &FocusOnly, _, cx| {
                toggle_focus_only(cx);
                this.reload(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleWeek, w, cx| this.toggle_week(w, cx)))
            .on_action(cx.listener(|this, _: &OpenPr1, _, cx| this.open_pr(0, cx)))
            .on_action(cx.listener(|this, _: &OpenPr2, _, cx| this.open_pr(1, cx)))
            .on_action(cx.listener(|this, _: &OpenPr3, _, cx| this.open_pr(2, cx)))
            .on_action(cx.listener(|this, _: &OpenPr4, _, cx| this.open_pr(3, cx)))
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
        let unread = r.fresh;
        let quiet = r.lane == Lane::Deferred;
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
            .truncate()
            .text_color(if r.asking {
                a.base.status.warn.color.0
            } else if quiet {
                text.tertiary.0
            } else {
                text.secondary.0
            })
            .child(r.context.clone());
        let stale = rot(r, cx);
        let color = owner_color(r, cx);
        let age = a
            .text(div(), &types.mono_meta)
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .text_color(stale.unwrap_or(text.tertiary.0))
            .when(selected, |el| el.child(enter_keycap(cx)))
            .children(r.since.map(fmt::ago));
        let blocks = r.progress.map(|(done, total)| {
            let fill = match stale {
                Some(stale) => stale,
                None if done == total => a.base.status.ok.color.0,
                None => color,
            };
            let filled = (done * BLOCKS).div_ceil(total.max(1)).min(BLOCKS);
            div().flex().gap(px(2.)).children((0..BLOCKS).map(|i| {
                div()
                    .w(px(6.))
                    .h(px(10.))
                    .rounded(px(2.))
                    .bg(if i < filled {
                        fill
                    } else {
                        text.chrome.alpha(0.1)
                    })
            }))
        });
        let compact = a.density == Density::Compact;
        let m = if compact {
            a.base.rows.board_compact
        } else {
            a.base.rows.board_comfortable
        };
        let words = if compact {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(title.max_w(relative(0.5)))
                .child(context.flex_1())
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(title)
                .child(context)
        };
        let side = div()
            .flex_shrink_0()
            .flex()
            .items_end()
            .gap(px(if compact { 10. } else { 5. }))
            .map(|el| {
                if compact {
                    el.items_center()
                } else {
                    el.flex_col()
                }
            })
            .children(blocks)
            .child(age);
        div()
            .h(px(m.height))
            .py(px(m.padding_y))
            .px(px(10.))
            .rounded(px(a.frame.radius.control))
            .when(unread, |el| el.bg(a.base.fill.raised.0))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(avatar(r, m.tile, color, cx))
            .child(div().flex_1().min_w_0().child(words))
            .children(r.mark.map(|m| widgets::mark(m, cx)))
            .child(side)
            .into_any_element()
    }
}

/// Warn, then danger, as a row on you or owed goes untouched.
fn rot(r: &ApiRow, cx: &App) -> Option<Hsla> {
    let a = appearance::get(cx);
    if r.working || !matches!(r.lane, Lane::YourTurn | Lane::Owed) {
        return None;
    }
    match now_ms() - r.since? {
        idle if idle >= ROTTING_MS => Some(a.base.status.danger.color.0),
        idle if idle >= STALE_MS => Some(a.base.status.warn.color.0),
        _ => None,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// The unit's creature, glowing in `color` while its agent works. A person
/// badge says the move is a person's; `?` that the agent asks.
fn avatar(r: &ApiRow, size: f32, color: Hsla, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let surface = a.surface(Panel::Card);
    let working = r.working;
    let slug = r.id.strip_prefix("unit:").unwrap_or(&r.id);
    let badge = (size * 0.55).round();
    let person = !working && !r.asking && r.who != "agent";
    let asleep = !working && !r.asking && r.since.is_some_and(|t| now_ms() - t >= STALE_MS);
    let live = working.then(|| ElementId::from(SharedString::from(format!("blob-{}", r.id))));
    let corner = |el: Div, d: f32| {
        el.absolute()
            .size(px(d))
            .rounded_full()
            .border_2()
            .border_color(surface)
    };
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .when(r.lane == Lane::Deferred, |el| el.opacity(0.5))
        .child(avatar::blob(
            slug,
            size,
            live.map(|id| (id, color)),
            asleep,
            cx,
        ))
        .when(person, |el| {
            el.child(
                corner(div(), badge)
                    .right(px(-4.))
                    .bottom(px(-4.))
                    .bg(surface)
                    .child(avatar::person(&r.who, cx)),
            )
        })
        .when(r.asking, |el| {
            el.child(
                corner(a.text(div(), &a.base.text_style.label), UNREAD_DOT * 2.)
                    .top(px(-4.))
                    .right(px(-4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(9.))
                    .font_weight(FontWeight::BOLD)
                    .bg(a.base.status.warn.color.0)
                    .text_color(gpui::white())
                    .child("?"),
            )
        })
        .when(r.fresh && !r.asking, |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .size(px(UNREAD_DOT))
                    .rounded_full()
                    .border_1()
                    .border_color(surface)
                    .bg(a.accent.accent),
            )
        })
}

fn owner_color(r: &ApiRow, cx: &App) -> Hsla {
    let a = appearance::get(cx);
    let s = &a.base.status;
    match r.who.as_str() {
        _ if r.lane == Lane::Deferred => s.deferred.color.0,
        _ if r.asking => s.warn.color.0,
        _ if r.working => s.working.color.0,
        "you" => a.lane(Lane::YourTurn),
        "agent" => a.base.owner_tag.agent.color.0,
        _ => s.owed.color.0,
    }
}

/// The banner's colour: whose move it is.
fn state_color(u: &UnitView, cx: &App) -> Hsla {
    let a = appearance::get(cx);
    let s = &a.base.status;
    match &u.turn {
        Turn::Agent => s.working.color.0,
        Turn::Asking => s.warn.color.0,
        Turn::Waiting(_) => s.owed.color.0,
        Turn::Deferred | Turn::Done => s.deferred.color.0,
        Turn::You => match next_who(u) {
            Some("agent") => a.base.owner_tag.agent.color.0,
            _ => a.lane(Lane::YourTurn),
        },
    }
}

fn state_label(u: &UnitView) -> String {
    match &u.turn {
        Turn::Agent => "Agent working".into(),
        Turn::Asking => "Agent asking".into(),
        Turn::Waiting(name) => format!("Waiting on {name}"),
        Turn::Deferred => "Deferred".into(),
        Turn::Done => "Closed".into(),
        Turn::You => match next_who(u) {
            None => "No open tasks".into(),
            Some("agent") => "Agent stopped".into(),
            Some(_) => "Your turn".into(),
        },
    }
}

/// One or two sentences on where the unit is and what it waits on.
fn summary(u: &UnitView) -> String {
    let open: Vec<&TaskView> = u.tasks.iter().filter(|t| !t.done).collect();
    let count = |who: &str| open.iter().filter(|t| t.who == who).count();
    let left = match (count("agent"), count("you")) {
        (0, 0) => String::new(),
        (n, 0) => format!(" {} left for the agent.", tasks(n)),
        (0, n) => format!(" {} left for you.", tasks(n)),
        (n, m) => format!(" {} left for the agent, {m} for you.", tasks(n)),
    };
    let next = open.first().map_or("", |t| t.what.as_str());
    match &u.turn {
        Turn::Agent => format!(
            "Its agent is working: {}.{left}",
            u.activity.as_deref().unwrap_or("busy")
        ),
        Turn::Asking => "Its agent is asking you something. Open it to answer.".into(),
        Turn::Waiting(name) => format!("Waiting on {name}: {next}."),
        Turn::Deferred => format!("Deferred.{left}"),
        Turn::Done => "Closed.".into(),
        Turn::You => match next_who(u) {
            None => "No open tasks. Close it with X, or add one with T.".into(),
            Some("agent") => format!("Its agent is stopped.{left} Press S to start it."),
            Some(_) => format!("Your turn: {next}.{left}"),
        },
    }
}

fn tasks(n: usize) -> String {
    match n {
        1 => "1 task".into(),
        n => format!("{n} tasks"),
    }
}

fn next_who(u: &UnitView) -> Option<&str> {
    u.tasks.iter().find(|t| !t.done).map(|t| t.who.as_str())
}

/// The PRs the preview lists: open, then draft, merged, closed, in the
/// README's merge order within each.
fn shown_prs(u: &UnitView) -> Vec<&UnitPr> {
    let mut prs: Vec<&UnitPr> = u.prs.iter().collect();
    prs.sort_by_key(|p| pr_rank(p.state.as_deref()));
    prs.truncate(PREVIEW_PRS);
    prs
}

fn pr_rank(state: Option<&str>) -> u8 {
    match state {
        Some("open") => 0,
        Some("draft") => 1,
        Some("merged") => 2,
        Some("closed") => 3,
        _ => 4,
    }
}

/// A PR as a card that opens it in the browser, on a click or its number.
fn pr_card(i: usize, p: &UnitPr, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let s = &a.base.status;
    let text = &a.base.text;
    let dot = match p.state.as_deref() {
        Some("open") => s.ok.color.0,
        Some("merged") => s.owed.color.0,
        Some("closed") => s.danger.color.0,
        _ => text.tertiary.0,
    };
    let url = p.url.clone();
    let state = p.state.as_deref().unwrap_or("unknown");
    div()
        .id(("board-pr", i))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(9.))
        .rounded(px(a.frame.radius.control))
        .border_1()
        .border_color(text.chrome.alpha(0.1))
        .when(url.is_some(), |el| {
            el.cursor_pointer().hover(|el| el.bg(a.base.fill.hover.0))
        })
        .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(dot))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    a.text(div(), &a.base.text_style.body)
                        .truncate()
                        .text_color(text.primary.0)
                        .child(p.title.clone().unwrap_or_else(|| p.label.clone())),
                )
                .child(
                    a.text(div(), &a.base.text_style.mono_meta)
                        .text_color(a.accent.accent)
                        .child(format!("{} · {state}", p.label)),
                ),
        )
        .when(url.is_some(), |el| {
            el.child(widgets::keycap(&(i + 1).to_string(), cx))
        })
        .on_click(move |_, _, cx| {
            if let Some(url) = &url {
                cx.open_url(url);
            }
        })
}

/// The ↵ cap a selected row carries.
fn enter_keycap(cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    widgets::keycap("↵", cx)
        .bg(a.accent.accent)
        .border_color(a.accent.accent)
        .text_color(a.accent.ink)
}
