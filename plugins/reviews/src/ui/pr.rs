//! One review unit's PR: what it does and how it did against your rules and
//! the agent's comments on the left; the round and what you can do on the
//! right.

use std::collections::BTreeSet;

use gpui::{
    AnyElement, App, BoxShadow, Context, Div, FocusHandle, Focusable, FontWeight, Hsla,
    ScrollHandle, SharedString, Task, Window, div, point, prelude::*, px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::text::TextView;
use sha2::{Digest, Sha256};
use uplink_api::core::github::LineComment;
use uplink_api::core::review::{Comment, MAX_ROUNDS};
use uplink_api::core::time;
use uplink_ui::appearance::{self, Appearance, Surface};
use uplink_ui::{
    Hint, Screen, Span, ctx, fmt, navigate, prompt, report, toast, unit_route, widgets,
};

use super::{
    Amend, Approve, NextComment, OpenAgent, OpenOnGitHub, PrevComment, Submit, ToggleComment,
    list_route,
};
use crate::api::{self, PrView, Section};

// ===== constants =====

const VERDICT_WIDTH: f32 = 300.;
const RULE_NAME_WIDTH: f32 = 120.;
/// The comment body and excerpt sit under the path, past the checkbox.
const COMMENT_INDENT: f32 = 28.;
const GUTTER: f32 = 44.;
/// The approach panel's share of the left column, at most.
const APPROACH_SHARE: f32 = 0.45;

// ===== public types =====

pub struct PrScreen {
    key: String,
    pr: Option<PrView>,
    error: Option<SharedString>,
    /// The highlighted comment.
    at: Option<usize>,
    /// Comments left out of your review, by index.
    dropped: BTreeSet<usize>,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
    _events: Task<()>,
}

impl PrScreen {
    pub fn new(key: String, cx: &mut Context<Self>) -> Self {
        let events = ctx::subscribe(cx, |this: &mut Self, event, cx| {
            if ctx::concerns(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            key,
            pr: None,
            error: None,
            at: None,
            dropped: BTreeSet::new(),
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    /// A new draft resets what was kept.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        match api::pr(&host, &ctx::workspace(cx), &self.key) {
            Ok(pr) => {
                let draft = |p: &PrView| p.current().map(|r| (r.round, r.reviewed_at.clone()));
                if self.pr.as_ref().map(draft) != Some(draft(&pr)) {
                    self.dropped.clear();
                    self.at = None;
                }
                self.pr = Some(pr);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    fn comments(&self) -> &[Comment] {
        self.pr
            .as_ref()
            .and_then(|p| p.current())
            .map_or(&[], |r| &r.comments)
    }

    fn kept(&self) -> Vec<&Comment> {
        self.comments()
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.dropped.contains(i))
            .map(|(_, c)| c)
            .collect()
    }

    fn line_comments(&self) -> Vec<LineComment> {
        self.kept()
            .into_iter()
            .map(|c| LineComment {
                path: c.path.clone(),
                line: c.line,
                body: c.body.clone(),
            })
            .collect()
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.comments().len();
        if n == 0 {
            return;
        }
        let at = match self.at {
            Some(at) => (at as isize + delta).clamp(0, n as isize - 1) as usize,
            None => 0,
        };
        self.at = Some(at);
        self.scroll.scroll_to_item(at);
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.at
            && !self.dropped.remove(&at)
        {
            self.dropped.insert(at);
        }
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let blocking = self.kept().iter().any(|c| c.severity == "blocking");
        let kept = self.line_comments();
        match api::submit(&host, &ctx::workspace(cx), &self.key, &kept, blocking) {
            Ok(()) => {
                let what = if blocking {
                    "Changes requested on"
                } else {
                    "Review submitted on"
                };
                toast(format!("{what} {}", api::short(&self.key)), window, cx);
                navigate(list_route(), window, cx);
            }
            Err(e) => report(Err(e), window, cx),
        }
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let kept = self.line_comments();
        match api::approve(&host, &ctx::workspace(cx), &self.key, &kept) {
            Ok(()) => {
                toast(format!("Approved {}", api::short(&self.key)), window, cx);
                navigate(list_route(), window, cx);
            }
            Err(e) => report(Err(e), window, cx),
        }
    }

    fn amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        prompt(
            format!("Amend the draft on {}", api::short(&key)),
            "What should change?",
            move |how, window, cx| {
                let host = ctx::host(cx);
                report(
                    api::amend(&host, &ctx::workspace(cx), &key, &how),
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn open_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pr) = &self.pr {
            navigate(unit_route(&pr.slug), window, cx);
        }
    }

    /// The highlighted comment's line on GitHub, else the PR.
    fn open_on_github(&mut self, cx: &mut Context<Self>) {
        let Some(pr) = &self.pr else { return };
        let url = match self.at.and_then(|at| self.comments().get(at)) {
            Some(c) => format!("{}/files#diff-{}R{}", pr.url, hex(&c.path), c.line),
            None => pr.url.clone(),
        };
        cx.open_url(&url);
    }

    fn render_approach(&self, pr: &PrView, a: &Appearance, cx: &App) -> Div {
        let facts = [
            pr.size(),
            match pr.checks.as_deref() {
                Some(c) => format!("checks {c}"),
                None => "no checks".into(),
            },
        ];
        let body: AnyElement = match &pr.approach {
            Some(text) => div()
                .id("approach")
                .min_h_0()
                .overflow_y_scroll()
                .child(TextView::markdown("approach-md", text.clone()))
                .into_any_element(),
            None => div()
                .text_color(a.base.text.secondary.0)
                .child("The agent has not written it yet.")
                .into_any_element(),
        };
        card(cx)
            .flex_shrink(1.)
            .max_h(relative(APPROACH_SHARE))
            .child(header(a, "Approach", None, Some(facts.join(" · "))))
            .child(body)
    }

    fn render_rules(&self, pr: &PrView, a: &Appearance, cx: &App) -> Div {
        let s = &a.base.status;
        let el = card(cx).child(header(a, "Rules", None, None));
        if let Some(e) = &pr.unreadable {
            return el.child(
                div()
                    .text_color(s.warn.color.0)
                    .child(format!("The reviewer's result would not read: {e}")),
            );
        }
        let review = pr.current();
        if pr.section() == Section::Reviewing {
            let names: Vec<String> = review
                .map(|r| r.rules.iter().map(|rule| rule.name.clone()).collect())
                .unwrap_or_default();
            let waiting = div().text_color(s.working.color.0).child(reading(pr));
            if names.is_empty() {
                return el.child(waiting);
            }
            return el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(names.into_iter().map(|name| {
                        rule_row(
                            Icon::new(IconName::LoaderCircle).text_color(s.working.color.0),
                            &name,
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(
                                    div().w(px(120.)).h(px(8.)).rounded_full().bg(a
                                        .base
                                        .text
                                        .chrome
                                        .alpha(0.07)),
                                )
                                .child(div().flex_1())
                                .child(div().text_color(s.working.color.0).child("reading")),
                            None,
                            a,
                        )
                    })),
            );
        }
        let Some(r) = review else { return el };
        if r.rules.iter().all(|rule| rule.ok) {
            return el.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .children(r.rules.iter().map(|rule| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(a.base.rows.rule_row.height))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(a.frame.radius.control))
                            .bg(s.ok.color.alpha(0.08))
                            .border_1()
                            .border_color(s.ok.color.alpha(0.16))
                            .child(
                                Icon::new(IconName::Check)
                                    .size(px(14.))
                                    .text_color(s.ok.color.0),
                            )
                            .child(div().truncate().child(rule.name.clone()))
                    })),
            );
        }
        let passed: Vec<&str> = r
            .rules
            .iter()
            .filter(|rule| rule.ok)
            .map(|rule| rule.name.as_str())
            .collect();
        el.child(div().flex().flex_col().gap(px(4.)).children(
            r.rules.iter().filter(|rule| !rule.ok).map(|rule| {
                rule_row(
                    Icon::new(IconName::X).text_color(s.warn.color.0),
                    &rule.name,
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(a.base.text.secondary.0)
                        .child(rule.note.clone()),
                    Some(s.warn.color.0),
                    a,
                )
            }),
        ))
        .when(!passed.is_empty(), |el| {
            el.child(
                a.text(div(), &a.base.text_style.meta)
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .children(passed.into_iter().map(|name| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_color(s.ok.color.0)
                            .child(Icon::new(IconName::Check).size(px(12.)))
                            .child(
                                div()
                                    .text_color(a.base.text.secondary.0)
                                    .child(name.to_string()),
                            )
                    })),
            )
        })
    }

    fn render_comments(&self, pr: &PrView, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let comments = self.comments().to_vec();
        let n = comments.len();
        let aside = (n > 0).then(|| format!("{n} · {} in your review", n - self.dropped.len()));
        let body: AnyElement = if n == 0 {
            let (icon, message) = if pr.section() == Section::Reviewing {
                (
                    IconName::Clock,
                    "The agent has not written this round's draft yet.",
                )
            } else {
                (IconName::MessageSquare, "Nothing to comment on.")
            };
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .text_color(a.base.text.secondary.0)
                .child(widgets::tile(icon, a.base.text.secondary.0, 36., cx))
                .child(message)
                .into_any_element()
        } else {
            div()
                .id("comments")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(
                    comments
                        .iter()
                        .enumerate()
                        .map(|(i, c)| self.render_comment(i, c, a, cx)),
                )
                .into_any_element()
        };
        card(cx)
            .flex_1()
            .min_h_0()
            .child(header(a, "Comments", None, aside))
            .child(body)
    }

    fn render_comment(
        &self,
        ix: usize,
        c: &Comment,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kept = !self.dropped.contains(&ix);
        let focused = self.at == Some(ix);
        let s = &a.base.status;
        let tag = if c.severity == "blocking" {
            widgets::pill("blocking", s.danger.color.0, a.tint(s.danger), cx)
        } else {
            widgets::pill("nit", a.base.text.secondary.0, a.base.fill.raised.0, cx)
        };
        div()
            .id(("comment", ix))
            .flex_shrink_0()
            .py(px(12.))
            .px(px(14.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(a.frame.radius.button))
            .bg(a.base.fill.inset_card.0)
            .border_1()
            .border_color(a.base.fill.raised.0)
            .when(focused, |el| {
                el.border_color(a.accent.line).shadow(vec![BoxShadow {
                    color: a.accent.glow,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(3.),
                    inset: false,
                }])
            })
            .when(!kept, |el| el.opacity(0.55))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.at = Some(ix);
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(widgets::checkbox(kept, 18., cx))
                    .child(
                        a.text(div(), &a.base.text_style.mono_meta)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(a.base.text.secondary.0)
                            .child(format!("{}:{}", c.path, c.line)),
                    )
                    .child(tag),
            )
            .child(
                a.text(div(), &a.base.text_style.body)
                    .pl(px(COMMENT_INDENT))
                    .child(c.body.clone()),
            )
            .when(!c.excerpt.is_empty(), |el| el.child(excerpt(c, a)))
            .into_any_element()
    }

    fn render_verdict(&self, pr: &PrView, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let s = &a.base.status;
        let verdict = Verdict::of(pr);
        let review = pr.current();
        let (icon, color, title) = match verdict {
            Verdict::Reviewing => (IconName::LoaderCircle, s.working.color.0, "Reviewing"),
            Verdict::Ready => (IconName::CircleCheck, s.ok.color.0, "Draft: looks good"),
            Verdict::NeedsYou => (
                IconName::CircleAlert,
                s.warn.color.0,
                "Draft: needs changes",
            ),
            Verdict::Mine => (IconName::Lock, s.warn.color.0, "Yours to review"),
            Verdict::Submitted => (IconName::Clock, a.base.lane.owed.0, "With the author"),
        };
        let reason = match verdict {
            Verdict::Reviewing => reading(pr),
            Verdict::Ready => "Every rule passed and nothing blocks.".into(),
            Verdict::Mine => format!(
                "It touches {}.",
                review.and_then(|r| r.manual.clone()).unwrap_or_default()
            ),
            Verdict::NeedsYou if pr.unreadable.is_some() => "The draft would not read.".into(),
            Verdict::NeedsYou => {
                let failed = pr.failed();
                if failed.is_empty() {
                    "A comment blocks.".into()
                } else {
                    format!(
                        "{} rule{} failed: {}.",
                        failed.len(),
                        if failed.len() == 1 { "" } else { "s" },
                        failed.join(", ")
                    )
                }
            }
            Verdict::Submitted if pr.round >= MAX_ROUNDS => {
                "This was the last round. New commits come to you.".into()
            }
            Verdict::Submitted => format!(
                "Round {} starts when the author pushes and resolves every thread.",
                pr.round + 1
            ),
        };
        let n = self.comments().len();
        let checks = match pr.checks.as_deref() {
            Some("passing") => ("passing".to_string(), s.ok.color.0),
            Some("failing") => ("failing".to_string(), s.danger.color.0),
            Some(other) => (other.to_string(), s.working.color.0),
            None => ("none".to_string(), a.base.text.secondary.0),
        };
        let reviewed = review.map(|r| {
            let ago = time::from_rfc3339(&r.reviewed_at).map(fmt::ago);
            format!(
                "{} · {}",
                ago.unwrap_or_default(),
                &r.head[..r.head.len().min(7)]
            )
        });
        let diff = div()
            .flex()
            .gap(px(6.))
            .child(
                div()
                    .text_color(s.ok.color.0)
                    .child(format!("+{}", pr.additions)),
            )
            .child(
                div()
                    .text_color(s.danger.color.0)
                    .child(format!("−{}", pr.deletions)),
            );
        let stats = [
            (
                "Round",
                div().child(format!("{} of {MAX_ROUNDS}", pr.round)),
            ),
            ("Diff", diff),
            ("Checks", div().text_color(checks.1).child(checks.0)),
            ("Open threads", div().child(pr.unresolved.to_string())),
            (
                "Comments",
                div().child(if n == 0 {
                    "none".to_string()
                } else {
                    format!("{} of {n} kept", n - self.dropped.len())
                }),
            ),
            ("Drafted", div().child(reviewed.unwrap_or("not yet".into()))),
        ];
        let button =
            |id: &'static str, label: &str, key: &str, primary: bool, cx: &mut Context<Self>| {
                widgets::button(id, label, key, primary, cx)
            };
        let submit = |cx: &mut Context<Self>| {
            button("submit", "Submit review", "S", true, cx)
                .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx)))
        };
        let approve = |primary, cx: &mut Context<Self>| {
            button("approve", "Approve", "A", primary, cx)
                .on_click(cx.listener(|this, _, w, cx| this.approve(w, cx)))
        };
        let amend = |cx: &mut Context<Self>| {
            button("amend", "Amend draft", "M", false, cx)
                .on_click(cx.listener(|this, _, w, cx| this.amend(w, cx)))
        };
        let agent = |cx: &mut Context<Self>| {
            button("agent", "Open agent", "T", false, cx)
                .on_click(cx.listener(|this, _, w, cx| this.open_agent(w, cx)))
        };
        let github = |cx: &mut Context<Self>| {
            button("github", "Open on GitHub", "O", false, cx)
                .on_click(cx.listener(|this, _, _, cx| this.open_on_github(cx)))
        };
        let buttons = match verdict {
            Verdict::Reviewing => vec![agent(cx), github(cx)],
            Verdict::Ready => vec![approve(true, cx), amend(cx), agent(cx), github(cx)],
            Verdict::NeedsYou | Verdict::Mine => vec![
                submit(cx),
                approve(false, cx),
                amend(cx),
                agent(cx),
                github(cx),
            ],
            Verdict::Submitted => vec![github(cx), agent(cx), approve(false, cx)],
        };
        let hairline = a.frame.panel.hairline.0;
        widgets::panel(Surface::Card, cx)
            .w(px(VERDICT_WIDTH))
            .flex_shrink_0()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(a.hairline(), |el| el.border_l_1().border_color(hairline))
            .child(widgets::tile(icon, color, 40., cx))
            .child(a.text(div(), &a.base.text_style.heading).child(title))
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.5))
                    .text_color(a.base.text.secondary.0)
                    .child(reason),
            )
            .when(verdict == Verdict::Reviewing, |el| {
                el.child(
                    div()
                        .h(px(3.))
                        .rounded_full()
                        .bg(s.working.color.alpha(0.15))
                        .child(
                            div()
                                .w(relative(0.35))
                                .h_full()
                                .rounded_full()
                                .bg(s.working.color.0),
                        ),
                )
            })
            .child(
                div()
                    .pt(px(6.))
                    .flex()
                    .flex_col()
                    .children(stats.into_iter().map(|(label, value)| {
                        div()
                            .h(px(34.))
                            .flex()
                            .items_center()
                            .border_t_1()
                            .border_color(hairline)
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.5))
                                    .text_color(a.base.text.secondary.0)
                                    .child(label),
                            )
                            .child(a.text(value, &a.base.text_style.mono_meta))
                    })),
            )
            .child(div().flex_1())
            .child(div().flex().flex_col().gap(px(8.)).children(buttons))
    }
}

impl Screen for PrScreen {
    fn title(&self, _: &App) -> SharedString {
        self.pr
            .as_ref()
            .map(|p| p.title.clone().into())
            .unwrap_or_else(|| self.key.clone().into())
    }

    fn subtitle(&self, _: &App) -> Vec<Span> {
        let Some(p) = self.pr.as_ref() else {
            return Vec::new();
        };
        let mut out = vec![Span::mono(p.key.clone())];
        if !p.author.is_empty() {
            out.push(Span::text(format!("· by {}", p.author)));
        }
        out.push(Span::text(format!("· round {}", p.round)));
        if p.stale() {
            out.push(Span::text("· new commits since the draft"));
        }
        out
    }

    fn live(&self, _: &App) -> bool {
        self.pr.as_ref().is_some_and(|p| p.live)
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("S", "Submit"),
            Hint::new("A", "Approve"),
            Hint::new("M", "Amend"),
            Hint::new("J K", "Comments"),
            Hint::new("Space", "Keep/drop"),
            Hint::new("T", "Agent"),
            Hint::new("O", "GitHub"),
        ]
    }
}

impl Focusable for PrScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PrScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let root = div()
            .key_context("Pr")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .gap(px(a.frame.layout.panel_gap))
            .on_action(cx.listener(|this, _: &Submit, w, cx| this.submit(w, cx)))
            .on_action(cx.listener(|this, _: &Approve, w, cx| this.approve(w, cx)))
            .on_action(cx.listener(|this, _: &Amend, w, cx| this.amend(w, cx)))
            .on_action(cx.listener(|this, _: &OpenAgent, w, cx| this.open_agent(w, cx)))
            .on_action(cx.listener(|this, _: &OpenOnGitHub, _, cx| this.open_on_github(cx)))
            .on_action(cx.listener(|this, _: &NextComment, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &PrevComment, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &ToggleComment, _, cx| this.toggle(cx)));
        let Some(pr) = self.pr.clone() else {
            return root.child(
                widgets::panel(Surface::Card, cx)
                    .flex_1()
                    .p(px(18.))
                    .text_color(a.base.text.secondary.0)
                    .child(self.error.clone().unwrap_or_default()),
            );
        };
        let manual = pr.current().and_then(|r| r.manual.clone());
        let mut left = Vec::new();
        if let Some(m) = manual {
            left.push(banner(&m, &a, cx));
        }
        left.push(self.render_approach(&pr, &a, cx));
        left.push(self.render_rules(&pr, &a, cx));
        left.push(self.render_comments(&pr, &a, cx));
        root.child(widgets::stack(left, cx).flex_1().min_w_0())
            .child(self.render_verdict(&pr, &a, cx))
    }
}

// ===== private =====

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Reviewing,
    Ready,
    NeedsYou,
    Mine,
    Submitted,
}

impl Verdict {
    fn of(pr: &PrView) -> Self {
        match (pr.section(), pr.current()) {
            (Section::Reviewing, _) => Self::Reviewing,
            (Section::Submitted, _) => Self::Submitted,
            (Section::Draft, Some(r)) if r.manual.is_some() => Self::Mine,
            (Section::Draft, Some(r)) if r.passed() => Self::Ready,
            (Section::Draft, _) => Self::NeedsYou,
        }
    }
}

/// What a round still being drafted is waiting on.
fn reading(pr: &PrView) -> String {
    match (pr.live, pr.round) {
        (false, _) => "The agent stopped before it wrote a draft. Open it with T.".into(),
        (true, 1) => "The agent is reading the PR.".into(),
        (true, n) => format!("Round {n}: the agent is reading the new commits."),
    }
}

/// A left-column panel.
fn card(cx: &App) -> Div {
    widgets::panel(Surface::Card, cx)
        .flex_shrink_0()
        .pt(px(14.))
        .px(px(18.))
        .pb(px(16.))
        .flex()
        .flex_col()
        .gap(px(10.))
}

/// A panel's label with an optional tag, and what it says about itself on
/// the right.
fn header(a: &Appearance, label: &str, tag: Option<Div>, aside: Option<String>) -> Div {
    let l = &a.base.text_style.label;
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            a.text(div(), l)
                .text_color(a.base.text.tertiary.0)
                .child(l.case(label)),
        )
        .children(tag)
        .child(div().flex_1())
        .children(aside.map(|s| {
            div()
                .text_size(px(12.))
                .text_color(a.base.text.secondary.0)
                .child(s)
        }))
}

fn rule_row(icon: Icon, name: &str, rest: Div, tint: Option<Hsla>, a: &Appearance) -> Div {
    div()
        .h(px(a.base.rows.rule_row.height))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(a.frame.radius.control))
        .when_some(tint, |el, t| {
            el.bg(t.alpha(0.08)).border_1().border_color(t.alpha(0.18))
        })
        .child(div().w(px(20.)).child(icon.size(px(16.))))
        .child(
            div()
                .w(px(RULE_NAME_WIDTH))
                .flex_shrink_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(name.to_string()),
        )
        .child(rest)
}

/// The PR touches something you always review yourself.
fn banner(what: &str, a: &Appearance, cx: &App) -> Div {
    let m = &a.base.always_mine;
    div()
        .flex_shrink_0()
        .py(px(14.))
        .px(px(18.))
        .flex()
        .items_center()
        .gap(px(14.))
        .rounded(px(a.frame.radius.panel))
        .bg(m.background.0)
        .border_1()
        .border_color(m.border.0)
        .child(widgets::tile(
            IconName::Lock,
            a.base.status.warn.color.0,
            38.,
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(m.title.0)
                        .child(format!("Always mine · {what}")),
                )
                .child(div().text_size(px(12.5)).text_color(m.text.0).child(
                    "You review this kind of change yourself, so it never counts as ready.",
                )),
        )
}

/// The lines around a comment, numbered, its own line marked.
fn excerpt(c: &Comment, a: &Appearance) -> impl IntoElement {
    a.text(div(), &a.base.text_style.code)
        .ml(px(COMMENT_INDENT))
        .py(px(6.))
        .rounded(px(a.frame.radius.button))
        .bg(a.base.surface.terminal.alpha(0.86))
        .overflow_hidden()
        .children(c.excerpt.iter().enumerate().map(|(i, line)| {
            let n = c.excerpt_from as usize + i;
            let here = n == c.line as usize;
            div()
                .relative()
                .flex()
                .pr(px(12.))
                .when(here, |el| {
                    el.bg(a.accent.soft).child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(2.))
                            .bg(a.accent.accent),
                    )
                })
                .child(
                    div()
                        .w(px(GUTTER))
                        .flex_shrink_0()
                        .pr(px(12.))
                        .flex()
                        .justify_end()
                        .text_color(if here {
                            a.accent.accent
                        } else {
                            a.base.syntax.line_number.0
                        })
                        .child(n.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(a.base.syntax.plain.0)
                        .child(line.replace('\t', "    ")),
                )
        }))
}

/// GitHub anchors a file in a PR's diff by the SHA-256 of its path.
fn hex(path: &str) -> String {
    Sha256::digest(path.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
