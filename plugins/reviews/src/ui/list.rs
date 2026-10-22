//! Every PR under review, by where its current round stands.

use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Task, Window, div,
    prelude::*, px,
};
use gpui_kit::assets::IconName;
use uplink_ui::appearance::{self, Surface};
use uplink_ui::list::{List, Row, Section as ListSection};
use uplink_ui::{Hint, Screen, Span, ctx, navigate, report, widgets};

use super::{Again, Forget, NewReview, OpenOnGitHub, OpenPr, new_review, pr_route};
use crate::api::{self, PrView, Section};
use uplink_api::core::review::MAX_ROUNDS;

/// How often the list redraws while a run is going, for its latest step.
const POLL: Duration = Duration::from_secs(2);

pub struct ReviewsScreen {
    list: Entity<List<Item>>,
    prs: Vec<PrView>,
    polling: bool,
    _events: Task<()>,
}

struct Item(PrView);

impl ReviewsScreen {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let list = cx.new(List::new);
        let events = ctx::subscribe(cx, |this, event, cx| {
            if ctx::concerns(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            list,
            prs: Vec::new(),
            polling: false,
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        self.prs = api::list(&host, &ctx::workspace(cx)).unwrap_or_default();
        let lane = appearance::get(cx).base.lane.clone();
        let section = |title: &str, color, aside: Option<&str>, s: Section| ListSection {
            title: title.to_string().into(),
            color: Some(color),
            aside: aside.map(|a| a.to_string().into()),
            foldable: false,
            rows: self
                .prs
                .iter()
                .filter(|p| p.section() == s)
                .cloned()
                .map(Item)
                .collect(),
        };
        let sections = vec![
            section("Draft ready", lane.needs_you.0, None, Section::Draft),
            section("Reviewing", lane.working.0, None, Section::Reviewing),
            section(
                "With the author",
                lane.owed.0,
                Some("submitted; watching for new commits"),
                Section::Submitted,
            ),
        ];
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
        if self.running() {
            self.poll(cx);
        }
        cx.notify();
    }

    fn running(&self) -> bool {
        self.prs.iter().any(|p| p.running.is_some())
    }

    /// Reloads every [`POLL`] while a run is going.
    fn poll(&mut self, cx: &mut Context<Self>) {
        if self.polling {
            return;
        }
        self.polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let going = this.update(cx, |this, cx| {
                    this.reload(cx);
                    this.polling = this.running();
                    this.polling
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn selected(&self, cx: &App) -> Option<&PrView> {
        let key = self.list.read(cx).selected()?;
        self.prs.iter().find(|p| &p.key == key)
    }

    fn count(&self, s: Section) -> usize {
        self.prs.iter().filter(|p| p.section() == s).count()
    }

    fn again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected(cx).map(|p| p.key.clone()) else {
            return;
        };
        let host = ctx::host(cx);
        report(api::again(&host, &ctx::workspace(cx), &key), window, cx);
        self.reload(cx);
    }

    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected(cx).map(|p| p.key.clone()) else {
            return;
        };
        let host = ctx::host(cx);
        report(api::forget(&host, &ctx::workspace(cx), &key), window, cx);
        self.reload(cx);
    }
}

impl Screen for ReviewsScreen {
    fn title(&self, _: &App) -> SharedString {
        "Reviews".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        if self.prs.is_empty() {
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
            Hint::new("N", "Review a PR"),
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
                    navigate(pr_route(&p.key), window, cx);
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
            .when(self.prs.is_empty(), |el| {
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
            Section::Reviewing if p.running.is_none() && p.failed.is_some() => {
                (IconName::CircleX, s.danger.color.0)
            }
            Section::Reviewing => (IconName::LoaderCircle, s.working.color.0),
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
        (Section::Reviewing, _) => match (p.running, &p.failed) {
            (Some(t), _) => match p.steps.last() {
                Some(step) => format!("{}m · {}", t.as_secs() / 60, step.what),
                None => format!("{}m · starting", t.as_secs() / 60),
            },
            (None, Some(f)) => format!("failed: {}", f.error),
            (None, None) => "waiting for the next tick".into(),
        },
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
    if p.cost_usd > 0. {
        parts.push(format!("${:.2}", p.cost_usd));
    }
    parts.retain(|s| !s.is_empty());
    parts.join(" · ")
}
