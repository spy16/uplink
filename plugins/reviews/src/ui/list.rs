//! Every PR with a review unit, by where its current round stands.

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Task, Window, div,
    prelude::*, px,
};
use gpui_kit::assets::IconName;
use uplink_ui::appearance::{self, Surface};
use uplink_ui::list::{List, Row, Section as ListSection};
use uplink_ui::{Hint, Screen, Span, ctx, navigate, widgets};

use super::{NewReview, OpenOnGitHub, OpenPr, new_review, pr_route};
use crate::api::{self, PrView, Section};

pub struct ReviewsScreen {
    list: Entity<List<Item>>,
    prs: Vec<PrView>,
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
            section(
                "Reviewing",
                lane.working.0,
                Some("the agent is reading"),
                Section::Reviewing,
            ),
            section(
                "With the author",
                lane.owed.0,
                Some("submitted; watching for new commits"),
                Section::Submitted,
            ),
        ];
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<&PrView> {
        let key = self.list.read(cx).selected()?;
        self.prs.iter().find(|p| &p.key == key)
    }

    fn count(&self, s: Section) -> usize {
        self.prs.iter().filter(|p| p.section() == s).count()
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
            Section::Reviewing => (IconName::LoaderCircle, s.working.color.0),
            Section::Submitted => (IconName::Clock, a.base.lane.owed.0),
            Section::Draft if p.current().is_some_and(|r| r.passed()) => {
                (IconName::CircleCheck, s.ok.color.0)
            }
            Section::Draft => (IconName::CircleAlert, s.warn.color.0),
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

/// The meta line: who wrote it, the round, and what the round is waiting on.
fn facts(p: &PrView) -> String {
    let mut parts = Vec::new();
    if !p.author.is_empty() {
        parts.push(format!("by {}", p.author));
    }
    parts.push(format!("round {}", p.round));
    parts.push(match p.section() {
        Section::Reviewing if p.live => "agent reading".into(),
        Section::Reviewing => "agent stopped".into(),
        Section::Draft => match (&p.unreadable, p.current()) {
            (Some(_), _) => "draft unreadable".into(),
            (None, Some(r)) => {
                let n = r.comments.len();
                let failed = p.failed().len();
                let mut out = format!("{n} comment{}", if n == 1 { "" } else { "s" });
                if failed > 0 {
                    out.push_str(&format!(
                        " · {failed} rule{} failed",
                        if failed == 1 { "" } else { "s" }
                    ));
                }
                out
            }
            (None, None) => String::new(),
        },
        Section::Submitted if p.unresolved > 0 => format!(
            "{} open thread{}",
            p.unresolved,
            if p.unresolved == 1 { "" } else { "s" }
        ),
        Section::Submitted => "waiting for new commits".into(),
    });
    parts.retain(|s| !s.is_empty());
    parts.join(" · ")
}
