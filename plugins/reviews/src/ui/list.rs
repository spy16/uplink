//! Every review, with its PRs and where each one's round stands.

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Task, Window, div,
    prelude::*, px,
};
use gpui_kit::assets::IconName;
use uplink_ui::appearance::{self, Surface};
use uplink_ui::list::{List, Row, Section as ListSection};
use uplink_ui::{Hint, Screen, Span, ctx, navigate, widgets};

use super::{Again, Forget, NewReview, OpenOnGitHub, OpenPr, new_review, review_route};
use crate::api::{self, PrView, ReviewView, Section};
use uplink_api::core::review::MAX_ROUNDS;

pub struct ReviewsScreen {
    list: Entity<List<Item>>,
    reviews: Vec<ReviewView>,
    loading: Task<()>,
    _events: Task<()>,
}

struct Item(PrView);

impl ReviewsScreen {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let list = cx.new(List::new);
        let events = ctx::subscribe(cx, |this, event, cx| {
            if super::shows(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            list,
            reviews: Vec::new(),
            loading: Task::ready(()),
            _events: events,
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
        let a = appearance::get(cx);
        let sections = self
            .reviews
            .iter()
            .map(|r| ListSection {
                title: r.title().into(),
                color: Some(if r.live {
                    a.base.lane.working.0
                } else {
                    a.base.text.tertiary.0
                }),
                aside: Some(aside(r).into()),
                foldable: false,
                rows: r.prs.iter().cloned().map(Item).collect(),
            })
            .collect();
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

    fn again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected(cx).map(|p| p.key.clone()) else {
            return;
        };
        ctx::act(
            window,
            cx,
            move |host, ws| api::again(host, ws, &key),
            |_, _, _| {},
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
            Hint::new("N", "Review PRs"),
            Hint::new("R", "Review again"),
            Hint::new("X", "Stop watching"),
            Hint::new("O", "Open on GitHub"),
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
            .on_action(cx.listener(|this, _: &OpenPr, window, cx| {
                if let Some(p) = this.selected(cx) {
                    navigate(review_route(&p.review, Some(&p.key)), window, cx);
                }
            }))
            .on_action(|_: &NewReview, w, cx| new_review(w, cx))
            .on_action(cx.listener(|this, _: &Again, w, cx| this.again(w, cx)))
            .on_action(cx.listener(|this, _: &Forget, w, cx| this.forget(w, cx)))
            .on_action(cx.listener(|this, _: &OpenOnGitHub, _, cx| {
                if let Some(url) = this.selected(cx).map(|p| p.url.clone()) {
                    cx.open_url(&url);
                }
            }))
            .when(self.reviews.is_empty(), |el| {
                el.child(
                    widgets::panel(Surface::Card, cx)
                        .p(px(18.))
                        .text_color(a.base.text.secondary.0)
                        .child("No reviews open. Press N, or paste a PR link in ⌘K, to start one."),
                )
            })
            .child(self.list.clone())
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
        let (icon, color) = match p.section() {
            Section::Reviewing => (IconName::LoaderCircle, s.working.color.0),
            _ if p.redraft().is_some() => (IconName::LoaderCircle, s.working.color.0),
            Section::Submitted => (IconName::Clock, a.base.lane.owed.0),
            Section::Draft if p.draft.as_ref().is_some_and(|d| d.blocking()) => {
                (IconName::CircleAlert, s.warn.color.0)
            }
            Section::Draft => (IconName::CircleCheck, s.ok.color.0),
        };
        div()
            .px(px(10.))
            .h(px(a.base.rows.review.height))
            .py(px(a.base.rows.review.padding_y))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(widgets::tile(icon, color, 24., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        a.text(div(), &types.row_title)
                            .min_w_0()
                            .truncate()
                            .child(p.title.clone()),
                    )
                    .child(
                        a.text(div(), &types.meta)
                            .min_w_0()
                            .truncate()
                            .text_color(a.base.text.secondary.0)
                            .child(facts(p)),
                    ),
            )
            .child(
                a.text(div(), &types.mono_meta)
                    .w(px(92.))
                    .flex()
                    .justify_end()
                    .text_color(a.base.text.tertiary.0)
                    .child(api::short(&p.key).to_string()),
            )
            .child(
                a.text(div(), &types.mono_meta)
                    .w(px(96.))
                    .flex()
                    .justify_end()
                    .gap(px(6.))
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
            .into_any_element()
    }
}

/// The meta line: who wrote it, the round, and what the round waits on.
fn facts(p: &PrView) -> String {
    let mut parts = Vec::new();
    if !p.author.is_empty() {
        parts.push(format!("by {}", p.author));
    }
    parts.push(format!("round {}", p.round));
    let comments = |n: usize| format!("{n} comment{}", if n == 1 { "" } else { "s" });
    parts.push(match (p.section(), &p.draft) {
        (Section::Reviewing, _) => "no draft yet".into(),
        _ if p.redraft().is_some() => "new draft asked for".into(),
        (Section::Draft, Some(d)) if p.stale() => format!(
            "{} · new commits since {}",
            comments(d.comments.len()),
            &d.head[..d.head.len().min(7)]
        ),
        (Section::Draft, Some(d)) => comments(d.comments.len()),
        (Section::Submitted, _) if p.round >= MAX_ROUNDS => "3 re-reviews used".into(),
        (Section::Submitted, _) if p.unresolved > 0 => format!(
            "{} open thread{}",
            p.unresolved,
            if p.unresolved == 1 { "" } else { "s" }
        ),
        (Section::Submitted, _) => "waiting for new commits".into(),
        (Section::Draft, None) => String::new(),
    });
    parts.retain(|s| !s.is_empty());
    parts.join(" · ")
}

/// The session's state and your note, on the review's heading.
fn aside(r: &ReviewView) -> String {
    let live = if r.live {
        "session live"
    } else {
        "session asleep"
    };
    match r.note.lines().next() {
        Some(note) if !note.trim().is_empty() => format!("{live} · {note}"),
        _ => live.to_string(),
    }
}
