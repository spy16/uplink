//! Every PR waiting on your review, in three sections by the reviewer's
//! result.

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Task, Window, div,
    prelude::*, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_ui::appearance::{self, Appearance, Surface};
use uplink_ui::list::{List, Row, Section as ListSection};
use uplink_ui::px;
use uplink_ui::{Hint, Screen, Span, ctx, navigate, report, toast, widgets};

use super::{Approve, OpenOnGitHub, OpenPr, ReviewAgain, ReviewAll, pr_route};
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
            section(
                "Ready to approve",
                lane.ready.0,
                Some("every rule passed"),
                Section::Ready,
            ),
            section("Needs you", lane.needs_you.0, None, Section::NeedsYou),
            section(
                "Pre-reviewing",
                lane.working.0,
                Some("checking against your rules"),
                Section::PreReviewing,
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

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.selected(cx) else { return };
        if p.section() != Section::Ready {
            return report(
                Err(anyhow::anyhow!("{} needs you: open it first", p.key)),
                window,
                cx,
            );
        }
        let key = p.key.clone();
        let host = ctx::host(cx);
        match api::approve(&host, &ctx::workspace(cx), &key, &[]) {
            Ok(()) => toast(format!("Approved {}", api::short(&key)), window, cx),
            Err(e) => report(Err(e), window, cx),
        }
        self.reload(cx);
    }

    fn review_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected(cx).map(|p| p.key.clone()) else {
            return;
        };
        let host = ctx::host(cx);
        report(api::hand(&host, &ctx::workspace(cx), &[&key]), window, cx);
        self.reload(cx);
    }

    fn review_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let keys = api::unreviewed(&self.prs);
        report(api::hand(&host, &ctx::workspace(cx), &keys), window, cx);
        self.reload(cx);
    }
}

impl Screen for ReviewsScreen {
    fn title(&self, _: &App) -> SharedString {
        "Reviews".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        if self.prs.is_empty() {
            return vec![Span::text("nothing waiting on your review")];
        }
        let lane = &appearance::get(cx).base.lane;
        vec![
            Span::dot(
                lane.ready.0,
                format!("{} ready", self.count(Section::Ready)),
            ),
            Span::dot(
                lane.needs_you.0,
                format!("{} need you", self.count(Section::NeedsYou)),
            ),
            Span::dot(
                lane.working.0,
                format!("{} pre-reviewing", self.count(Section::PreReviewing)),
            ),
        ]
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("↵", "Open"),
            Hint::new("J K", "Move"),
            Hint::new("A", "Approve"),
            Hint::new("R", "Review again"),
            Hint::new("⇧R", "Review all"),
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
            .on_action(cx.listener(|this, _: &Approve, w, cx| this.approve(w, cx)))
            .on_action(cx.listener(|this, _: &ReviewAgain, w, cx| this.review_again(w, cx)))
            .on_action(cx.listener(|this, _: &ReviewAll, w, cx| this.review_all(w, cx)))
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
                        .child(
                            "Nothing waiting on your review. GitHub is asked every few minutes.",
                        ),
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
        let title = a
            .text(div(), &types.row_title)
            .min_w_0()
            .truncate()
            .child(p.title.clone());
        let row = div().px(px(10.)).flex().items_center().gap(px(12.));
        let row = match p.section() {
            Section::PreReviewing => row
                .h(px(a.base.rows.review_queued.height))
                .child(widgets::tile(IconName::Clock, s.working.color.0, 20., cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(title.max_w(relative(0.64)))
                        .child(
                            a.text(div(), &types.meta)
                                .truncate()
                                .text_color(a.base.text.tertiary.0)
                                .child(format!("{} · by {}", p.waiting(), p.author)),
                        ),
                ),
            section => {
                let (icon, color) =
                    match (section, p.review.as_ref().and_then(|r| r.manual.as_ref())) {
                        (Section::Ready, _) => (IconName::CircleCheck, s.ok.color.0),
                        (_, Some(_)) => (IconName::Lock, s.warn.color.0),
                        _ => (IconName::CircleAlert, s.warn.color.0),
                    };
                row.h(px(a.base.rows.review.height))
                    .py(px(a.base.rows.review.padding_y))
                    .child(widgets::tile(icon, color, 24., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(title)
                            .child(facts(p, &a, cx)),
                    )
            }
        };
        row.child(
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

/// The meta line: what passed, or what needs you and why.
fn facts(p: &PrView, a: &Appearance, cx: &App) -> impl IntoElement {
    let s = &a.base.status;
    let secondary = a.base.text.secondary.0;
    let word = |text: String, color| div().flex_shrink_0().text_color(color).child(text);
    let mark = |ok: bool, name: &str| {
        let color = if ok { s.ok.color.0 } else { s.warn.color.0 };
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(3.))
            .text_color(color)
            .child(Icon::new(if ok { IconName::Check } else { IconName::X }).size(px(12.)))
            .child(name.to_string())
    };
    let mut parts: Vec<AnyElement> = Vec::new();
    match &p.review {
        Some(r) if p.section() == Section::Ready => {
            parts.extend(
                r.rules
                    .iter()
                    .map(|rule| mark(true, &rule.name).into_any_element()),
            );
        }
        Some(r) => {
            if r.manual.is_some() {
                let m = &a.base.always_mine;
                parts.push(
                    widgets::pill("always mine", m.title.0, m.background.0, cx)
                        .border_1()
                        .border_color(m.border.0)
                        .child(Icon::new(IconName::Lock).size(px(11.)))
                        .into_any_element(),
                );
            }
            parts.extend(
                r.rules
                    .iter()
                    .filter(|rule| !rule.ok)
                    .map(|rule| mark(false, &rule.name).into_any_element()),
            );
            let passed = r.rules.iter().filter(|rule| rule.ok).count();
            if passed > 0 {
                parts.push(word(format!("{passed} pass"), secondary).into_any_element());
            }
        }
        None => parts.push(word("result unreadable".into(), s.warn.color.0).into_any_element()),
    }
    let n = p.review.as_ref().map_or(0, |r| r.comments.len());
    if n > 0 {
        let noun = if n == 1 { "comment" } else { "comments" };
        parts.push(word(format!("· {n} {noun}"), secondary).into_any_element());
    }
    let summary = p.summary().1;
    a.text(div(), &a.base.text_style.meta)
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(8.))
        .overflow_hidden()
        .children(parts)
        .when(
            p.section() == Section::NeedsYou && !summary.is_empty(),
            |el| {
                el.child(div().flex_shrink_0().text_color(secondary).child("·"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(secondary)
                            .child(summary),
                    )
            },
        )
}
