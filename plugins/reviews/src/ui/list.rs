//! Every PR under review, one table row each, grouped by whose move it is
//! or by the review it is in.

use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, SharedString, Subscription,
    Task, Window, div, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use uplink_api::core::review::Next;
use uplink_api::core::time;
use uplink_ui::appearance::{self, Appearance, Surface};
use uplink_ui::list::{List, Row, Section as ListSection, SelectNext, SelectPrev, ToList};
use uplink_ui::{Hint, Screen, Span, ctx, fmt, navigate, toast, widgets};

use super::{
    Again, ClearSearch, ForceAgain, Forget, Group, OpenOnGitHub, OpenPr, Pause, Search,
    review_route,
};
use crate::api::{self, PrView, ReviewView, Section};

/// Column widths; the title takes the rest.
const STATE: f32 = 18.;
const PR: f32 = 84.;
const AUTHOR: f32 = 116.;
const KIND: f32 = 84.;
const BLOCKING: f32 = 56.;
const NITS: f32 = 36.;
const ROUND: f32 = 40.;
const CHECKS: f32 = 22.;
const SIZE: f32 = 84.;
const SINCE: f32 = 36.;
/// From the list's edge to a row's content: its margin, border and padding.
const INSET: f32 = 17.;
const GAP: f32 = 12.;

pub struct ReviewsScreen {
    list: Entity<List<Item>>,
    reviews: Vec<ReviewView>,
    /// Sections are reviews, not turns.
    by_review: bool,
    search: Entity<InputState>,
    loading: Task<()>,
    _events: Task<()>,
    _search: Subscription,
}

struct Item(PrView);

impl ReviewsScreen {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| List::new(cx).plain());
        let events = ctx::subscribe(cx, |this, event, cx| {
            if super::shows(event, cx) {
                this.reload(cx);
            }
        });
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search by repo, number, title or author   ⌘F")
        });
        let search_sub = cx.subscribe_in(
            &search,
            window,
            |this: &mut Self, _, event, window, cx| match event {
                InputEvent::Change => {
                    this.relist(cx);
                    this.list.update(cx, |l, cx| l.select_first(cx));
                }
                InputEvent::PressEnter { .. } => this.open_pr(window, cx),
                _ => {}
            },
        );
        let mut screen = Self {
            list,
            reviews: Vec::new(),
            by_review: false,
            search,
            loading: Task::ready(()),
            _events: events,
            _search: search_sub,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = ctx::load(
            cx,
            |host, ws| api::list(host, ws).unwrap_or_default(),
            |this, reviews, cx| this.show(reviews, cx),
        );
    }

    fn show(&mut self, reviews: Vec<ReviewView>, cx: &mut Context<Self>) {
        self.reviews = reviews;
        self.relist(cx);
    }

    /// The PRs the search finds, whole words first, by whose move it is or
    /// by review.
    fn relist(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        let base = &appearance::get(cx).base;
        let lane = &base.lane;
        let rows = |prs: &mut dyn Iterator<Item = &PrView>| {
            let mut rows: Vec<(bool, Turn, Item)> = prs
                .filter_map(|p| found(p, &terms).map(|whole| (!whole, turn(p), Item(p.clone()))))
                .collect();
            rows.sort_by_key(|(far, turn, _)| (*far, *turn));
            rows.into_iter().map(|(_, _, item)| item).collect()
        };
        let sections = if self.by_review {
            self.reviews
                .iter()
                .map(|r| ListSection {
                    title: r
                        .note
                        .lines()
                        .next()
                        .filter(|n| !n.is_empty())
                        .map_or_else(|| r.title(), str::to_string)
                        .into(),
                    color: None,
                    aside: Some(
                        match r.paused {
                            true => format!("{} PRs · re-review paused", r.prs.len()),
                            false => format!("{} PRs", r.prs.len()),
                        }
                        .into(),
                    ),
                    foldable: false,
                    rows: rows(&mut r.prs.iter()),
                })
                .filter(|s| !s.rows.is_empty())
                .collect()
        } else {
            let section = |title: &str, color, of: Turn| ListSection {
                title: title.to_string().into(),
                color,
                aside: None,
                foldable: false,
                rows: rows(&mut self.prs().filter(|p| turn(p) == of)),
            };
            vec![
                section(
                    "Ready to approve",
                    Some(base.status.ok.color.0),
                    Turn::Ready,
                ),
                section("Needs you", Some(lane.needs_you.0), Turn::You),
                section("Reviewing", Some(lane.working.0), Turn::Agent),
                section("With authors", Some(lane.owed.0), Turn::Author),
                section("Waiting merge", None, Turn::Merge),
            ]
        };
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<&PrView> {
        let key = self.list.read(cx).selected()?;
        self.prs().find(|p| &p.key == key)
    }

    fn prs(&self) -> impl Iterator<Item = &PrView> {
        self.reviews.iter().flat_map(|r| &r.prs)
    }

    fn count(&self, s: Section) -> usize {
        self.prs().filter(|p| p.section() == s).count()
    }

    /// Clears the search; with none, lets Escape go on.
    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.read(cx).value().is_empty() {
            cx.propagate();
            return;
        }
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.relist(cx);
    }

    fn open_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.selected(cx) {
            navigate(review_route(&p.review, Some(&p.key)), window, cx);
        }
    }

    fn again(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected(cx).map(|p| p.key.clone()) else {
            return;
        };
        ctx::act(
            window,
            cx,
            move |host, ws| api::again(host, ws, &key, force),
            |_, _, _| {},
        );
    }

    fn pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected(cx).map(|p| p.key.clone()) else {
            return;
        };
        ctx::act(
            window,
            cx,
            move |host, ws| api::pause(host, ws, &key),
            toast,
        );
    }

    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected(cx).map(|p| p.key.clone()) else {
            return;
        };
        ctx::act(
            window,
            cx,
            move |host, ws| api::forget(host, ws, &key),
            |_, _, _| {},
        );
    }
}

impl Screen for ReviewsScreen {
    fn title(&self, _: &App) -> SharedString {
        "Reviews".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        if self.reviews.is_empty() {
            return vec![Span::text("no reviews open")];
        }
        let lane = &appearance::get(cx).base.lane;
        vec![
            Span::dot(
                lane.needs_you.0,
                format!("{} drafts", self.count(Section::Draft)),
            ),
            Span::dot(
                lane.working.0,
                format!("{} reviewing", self.count(Section::Reviewing)),
            ),
            Span::dot(
                lane.owed.0,
                format!("{} with authors", self.count(Section::Submitted)),
            ),
        ]
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("↵", "Open"),
            Hint::new("J K", "Move"),
            Hint::new("⌘F", "Search"),
            Hint::new("⌘N", "Review PRs"),
            Hint::new("R", "Review again"),
            Hint::new("⇧R", "Force"),
            Hint::new("X", "Stop watching"),
            Hint::new("O", "Open on GitHub"),
            Hint::new("P", "Pause re-review"),
            Hint::new(
                "G",
                if self.by_review {
                    "Group by turn"
                } else {
                    "Group by review"
                },
            ),
        ]
    }
}

impl Focusable for ReviewsScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle()
    }
}

impl Render for ReviewsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        div()
            .key_context("Reviews")
            .size_full()
            .on_action(cx.listener(|this, _: &OpenPr, w, cx| this.open_pr(w, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                this.list.update(cx, |l, cx| l.step(1, cx))
            }))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.list.update(cx, |l, cx| l.step(-1, cx))
            }))
            .on_action(cx.listener(|this, _: &ToList, window, cx| {
                window.focus(&this.list.read(cx).focus_handle(), cx)
            }))
            .on_action(cx.listener(|this, _: &Search, window, cx| {
                this.search.update(cx, |s, cx| s.focus(window, cx))
            }))
            .on_action(cx.listener(|this, _: &ClearSearch, w, cx| this.clear_search(w, cx)))
            .on_action(cx.listener(|this, _: &Again, w, cx| this.again(false, w, cx)))
            .on_action(cx.listener(|this, _: &ForceAgain, w, cx| this.again(true, w, cx)))
            .on_action(cx.listener(|this, _: &Forget, w, cx| this.forget(w, cx)))
            .on_action(cx.listener(|this, _: &Pause, w, cx| this.pause(w, cx)))
            .on_action(cx.listener(|this, _: &Group, _, cx| {
                this.by_review = !this.by_review;
                this.relist(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenOnGitHub, _, cx| {
                if let Some(url) = this.selected(cx).map(|p| p.url.clone()) {
                    cx.open_url(&url);
                }
            }))
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(super::counts(cx).is_some_and(|c| c.full), |el| {
                let danger = a.base.status.danger;
                el.child(
                    a.text(div(), &a.base.text_style.meta)
                        .px(px(14.))
                        .py(px(9.))
                        .rounded(px(a.frame.radius.panel))
                        .bg(a.tint(danger))
                        .text_color(danger.color.0)
                        .child(
                            "Backlog full: the review loop picks up no more PRs until you \
                             send or drop some of the drafts that wait on you.",
                        ),
                )
            })
            .map(|el| {
                if self.reviews.is_empty() {
                    return el.child(
                        widgets::panel(Surface::Card, cx)
                            .p(px(18.))
                            .text_color(a.base.text.secondary.0)
                            .child(
                                "No reviews open. Press ⌘N, or paste a PR link in ⌘K, to start one.",
                            ),
                    );
                }
                el.child(
                    widgets::panel(Surface::Card, cx)
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(
                            div().key_context("Search").p(px(8.)).child(
                                div()
                                    .h(px(30.))
                                    .px(px(8.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(a.frame.radius.chip))
                                    .bg(a.base.surface.well.alpha(0.5))
                                    .child(Input::new(&self.search).appearance(false)),
                            ),
                        )
                        .child(header(&a))
                        .child(div().flex_1().min_h_0().child(self.list.clone())),
                )
            })
    }
}

impl Row for Item {
    type Id = String;

    fn id(&self) -> String {
        self.0.key.clone()
    }

    fn render(&self, _: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        let a = appearance::get(cx);
        let p = &self.0;
        let s = &a.base.status;
        let types = &a.base.text_style;
        let quiet = a.base.text.tertiary.0;
        let draft = p.draft.as_ref();
        let state = match turn(p) {
            Turn::Agent => widgets::spinner(
                SharedString::from(format!("spin-{}", p.key)),
                s.working.color.0,
                14.,
                cx,
            ),
            Turn::You => icon(IconName::CircleAlert, s.warn.color.0, &a),
            Turn::Ready => icon(IconName::CircleCheck, s.ok.color.0, &a),
            Turn::Author => icon(IconName::Clock, a.base.lane.owed.0, &a),
            Turn::Merge => icon(IconName::CircleCheck, quiet, &a),
        };
        let severity =
            |of: &str| draft.map_or(0, |d| d.kept().filter(|c| c.severity == of).count());
        let blocking = severity("blocking");
        let since = match turn(p) {
            Turn::Agent => p.redraft(),
            Turn::You | Turn::Ready => draft.map(|d| d.at.as_str()),
            Turn::Author | Turn::Merge => draft.and_then(|d| d.submitted.as_deref()),
        };
        let checks = match p.checks.as_deref() {
            Some("passing") => Some(icon(IconName::CircleCheck, s.ok.color.0, &a)),
            Some("failing") => Some(icon(IconName::CircleAlert, s.danger.color.0, &a)),
            Some("pending") => Some(icon(IconName::Clock, quiet, &a)),
            _ => None,
        };
        cells()
            .h(px(a.base.rows.review.height))
            .child(div().w(px(STATE)).flex_shrink_0().child(state))
            .child(
                a.text(cell(PR), &types.mono_meta)
                    .text_color(a.base.text.secondary.0)
                    .child(api::short(&p.key).to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(
                        a.text(div(), &types.row_title)
                            .min_w_0()
                            .truncate()
                            .child(p.title.clone()),
                    )
                    .when_some(
                        p.raised
                            .clone()
                            .filter(|_| matches!(turn(p), Turn::You | Turn::Ready)),
                        |el, why| {
                            el.child(
                                a.text(div(), &types.meta)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(a.base.lane.needs_you.0)
                                    .child(why),
                            )
                        },
                    )
                    .when_some(
                        progress(p).filter(|_| turn(p) == Turn::Author),
                        |el, said| {
                            el.child(
                                a.text(div(), &types.meta)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(a.base.lane.owed.0)
                                    .child(said),
                            )
                        },
                    ),
            )
            .child(
                a.text(cell(AUTHOR), &types.meta)
                    .text_color(a.base.text.secondary.0)
                    .child(p.author.clone()),
            )
            .child(
                a.text(cell(KIND), &types.meta)
                    .text_color(a.base.text.secondary.0)
                    .child(draft.map(|d| d.kinds.join(", ")).unwrap_or_default()),
            )
            .child(
                a.text(cell(BLOCKING).flex().justify_end(), &types.mono_meta)
                    .text_color(if blocking > 0 {
                        s.danger.color.0
                    } else {
                        quiet
                    })
                    .child(count(draft.map(|_| blocking))),
            )
            .child(
                a.text(cell(NITS).flex().justify_end(), &types.mono_meta)
                    .text_color(a.base.text.secondary.0)
                    .child(count(draft.map(|_| severity("nit")))),
            )
            .child(
                a.text(cell(ROUND).flex().justify_end(), &types.mono_meta)
                    .text_color(if p.round >= p.max_rounds {
                        s.warn.color.0
                    } else {
                        a.base.text.secondary.0
                    })
                    .child(format!("{}/{}", p.round, p.max_rounds)),
            )
            .child(cell(CHECKS).flex().justify_center().children(checks))
            .child(
                a.text(
                    cell(SIZE).flex().justify_end().gap(px(6.)),
                    &types.mono_meta,
                )
                .child(
                    div()
                        .text_color(s.ok.color.0)
                        .child(format!("+{}", p.additions)),
                )
                .child(
                    div()
                        .text_color(s.danger.color.0)
                        .child(format!("−{}", p.deletions)),
                ),
            )
            .child(
                a.text(cell(SINCE).flex().justify_end(), &types.mono_meta)
                    .text_color(quiet)
                    .child(
                        since
                            .and_then(time::from_rfc3339)
                            .map(fmt::ago)
                            .unwrap_or_default(),
                    ),
            )
            .into_any_element()
    }
}

/// Whose move a PR waits on, in the order the list shows them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    /// A draft with nothing blocking, for you to approve.
    Ready,
    /// A draft you have not submitted.
    You,
    /// Its session is drafting.
    Agent,
    /// Submitted; the author is next.
    Author,
    /// You approved it.
    Merge,
}

fn turn(p: &PrView) -> Turn {
    match p.section() {
        _ if p.redraft().is_some() => Turn::Agent,
        Section::Reviewing => Turn::Agent,
        Section::Draft if p.draft.as_ref().is_some_and(|d| d.blocking()) => Turn::You,
        Section::Draft => Turn::Ready,
        Section::Submitted if p.mine.as_ref().is_some_and(|m| m.state == "APPROVED") => Turn::Merge,
        Section::Submitted => Turn::Author,
    }
}

/// What the author did since your review, and when it earns a re-review.
fn progress(p: &PrView) -> Option<String> {
    let open = match p.unresolved {
        1 => "1 thread open".to_string(),
        n => format!("{n} threads open"),
    };
    Some(match p.next {
        Next::Quiet => return None,
        Next::Open { .. } | Next::Due if p.paused => format!("{open} · re-review paused"),
        Next::Open { due_ms: Some(due) } => {
            format!("pushed · {open} · re-review {}", fmt::ago(due))
        }
        Next::Open { due_ms: None } => format!("{open} · re-review once resolved or answered"),
        Next::Due => "re-review due".into(),
        Next::Asked => "re-review asked".into(),
        Next::Capped => "changed · rounds spent, R to review again".into(),
    })
}

/// Whether each term is in one of the PR's fields, its letters in order, and
/// if so whether each is there whole.
fn found(p: &PrView, terms: &[&str]) -> Option<bool> {
    let kinds = p
        .draft
        .as_ref()
        .map(|d| d.kinds.join(" "))
        .unwrap_or_default();
    let fields = [&p.key, &p.title, &p.author, &kinds].map(|f| f.to_lowercase());
    let mut whole = true;
    for t in terms {
        let t = t.trim_start_matches('#');
        if fields.iter().any(|f| f.contains(t)) {
            continue;
        }
        whole = false;
        if !fields.iter().any(|f| scattered(t, f)) {
            return None;
        }
    }
    Some(whole)
}

/// Every character of `query`, in order, somewhere in `text`.
fn scattered(query: &str, text: &str) -> bool {
    let mut chars = text.chars();
    query.chars().all(|q| chars.any(|c| c == q))
}

/// The column names, lined up with the rows under them.
fn header(a: &Appearance) -> Div {
    let label = &a.base.text_style.label;
    let name = |w: Option<f32>, text: &str, right: bool| {
        a.text(w.map_or_else(|| div().flex_1().min_w_0(), cell), label)
            .when(right, |el| el.flex().justify_end())
            .child(label.case(text))
    };
    cells()
        .h(px(32.))
        .mx(px(INSET - 10.))
        .text_color(a.base.text.tertiary.0)
        .border_b_1()
        .border_color(a.frame.panel.hairline.0)
        .child(div().w(px(STATE)).flex_shrink_0())
        .child(name(Some(PR), "PR", false))
        .child(name(None, "Title", false))
        .child(name(Some(AUTHOR), "Author", false))
        .child(name(Some(KIND), "Type", false))
        .child(name(Some(BLOCKING), "Block", true))
        .child(name(Some(NITS), "Nits", true))
        .child(name(Some(ROUND), "Rnd", true))
        .child(name(Some(CHECKS), "CI", false))
        .child(name(Some(SIZE), "Size", true))
        .child(name(Some(SINCE), "Age", true))
}

/// A row of cells, padded as the list pads its rows.
fn cells() -> Div {
    div().px(px(10.)).flex().items_center().gap(px(GAP))
}

fn cell(width: f32) -> Div {
    div().w(px(width)).flex_shrink_0().min_w_0().truncate()
}

fn icon(name: IconName, color: gpui::Hsla, a: &Appearance) -> AnyElement {
    Icon::new(name)
        .size(px(a.base.icon.size_small))
        .text_color(color)
        .into_any_element()
}

/// A finding count; blank before there is a draft.
fn count(n: Option<usize>) -> String {
    match n {
        Some(0) => "–".into(),
        Some(n) => n.to_string(),
        None => String::new(),
    }
}
