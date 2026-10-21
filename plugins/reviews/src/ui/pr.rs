//! One PR: what it is, how it did against your rules and the reviewer's
//! comments on the left; the verdict and what you can do about it on the
//! right.

use std::collections::BTreeSet;

use gpui::{
    AnyElement, App, BoxShadow, Context, Div, FocusHandle, Focusable, FontWeight, Hsla,
    ScrollHandle, SharedString, Task, Window, div, point, prelude::*, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use sha2::{Digest, Sha256};
use uplink_api::core::github::LineComment;
use uplink_api::core::review::{Comment, Review};
use uplink_api::core::time;
use uplink_ui::appearance::{self, Appearance, Surface};
use uplink_ui::px;
use uplink_ui::{Hint, Screen, Span, ctx, fmt, navigate, prompt, report, toast, widgets};

use super::{
    Approve, NextComment, OpenOnGitHub, PrevComment, RequestChanges, ReviewAgain, ToggleComment,
    list_route,
};
use crate::api::{self, PrView, Section};

// ===== constants =====

const VERDICT_WIDTH: f32 = 300.;
const RULE_NAME_WIDTH: f32 = 120.;
/// The comment body and excerpt sit under the path, past the checkbox.
const COMMENT_INDENT: f32 = 28.;
const GUTTER: f32 = 44.;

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

    /// A new result for a new head resets what was kept.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        match api::pr(&host, &ctx::workspace(cx), &self.key) {
            Ok(pr) => {
                let head = |p: &PrView| p.review.as_ref().map(|r| r.head.clone());
                if self.pr.as_ref().map(head) != Some(head(&pr)) {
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
            .and_then(|p| p.review.as_ref())
            .map_or(&[], |r| &r.comments)
    }

    fn kept(&self) -> Vec<LineComment> {
        self.comments()
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.dropped.contains(i))
            .map(|(_, c)| LineComment {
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

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let kept = self.kept();
        match api::approve(&host, &ctx::workspace(cx), &self.key, &kept) {
            Ok(()) => {
                toast(format!("Approved {}", api::short(&self.key)), window, cx);
                navigate(list_route(), window, cx);
            }
            Err(e) => report(Err(e), window, cx),
        }
    }

    fn request_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        let kept = self.kept();
        prompt(
            format!("Request changes on {}", api::short(&key)),
            "What needs to change?",
            move |body, window, cx| {
                let host = ctx::host(cx);
                match api::request_changes(&host, &ctx::workspace(cx), &key, &body, &kept) {
                    Ok(()) => {
                        toast(
                            format!("Changes requested on {}", api::short(&key)),
                            window,
                            cx,
                        );
                        navigate(list_route(), window, cx);
                    }
                    Err(e) => report(Err(e), window, cx),
                }
            },
            window,
            cx,
        );
    }

    fn review_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        report(
            api::hand(&host, &ctx::workspace(cx), &[&self.key]),
            window,
            cx,
        );
        self.reload(cx);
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

    fn render_summary(&self, pr: &PrView, a: &Appearance, cx: &App) -> Div {
        let (label, text) = pr.summary();
        let mut facts: Vec<String> = pr
            .review
            .as_ref()
            .map(|r| r.files)
            .filter(|&f| f > 0)
            .map(|f| format!("{f} file{}", if f == 1 { "" } else { "s" }))
            .into_iter()
            .collect();
        facts.push(pr.size());
        facts.push(match pr.checks.as_deref() {
            Some(c) => format!("checks {c}"),
            None => "no checks".into(),
        });
        let tldr = label == "TL;DR";
        card(cx)
            .child(header(
                a,
                label,
                tldr.then(|| {
                    widgets::pill("AI", a.accent.accent, a.accent.soft, cx)
                        .font_weight(FontWeight::SEMIBOLD)
                }),
                Some(facts.join(" · ")),
            ))
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(relative(1.6))
                    .text_color(if tldr {
                        a.base.text.primary.0
                    } else {
                        a.base.text.secondary.0
                    })
                    .child(if text.is_empty() {
                        "No description.".to_string()
                    } else {
                        text
                    }),
            )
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
        let review = pr.review.as_ref();
        if pr.section() == Section::PreReviewing {
            let names: Vec<String> = review
                .map(|r| r.rules.iter().map(|rule| rule.name.clone()).collect())
                .unwrap_or_default();
            let waiting = div()
                .text_color(s.working.color.0)
                .child(pr.waiting().to_string());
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
                                .child(div().text_color(s.working.color.0).child("queued")),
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
            let (icon, message) = if pr.section() == Section::PreReviewing {
                (IconName::Clock, "The reviewer hasn't reached this PR yet.")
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
        let review = pr.review.as_ref();
        let (icon, color, title) = match verdict {
            Verdict::PreReviewing => (IconName::LoaderCircle, s.working.color.0, "Pre-reviewing"),
            Verdict::Ready => (IconName::CircleCheck, s.ok.color.0, "Ready to approve"),
            Verdict::NeedsYou => (IconName::CircleAlert, s.warn.color.0, "Needs you"),
            Verdict::Mine => (IconName::Lock, s.warn.color.0, "Yours to review"),
        };
        let reason = match verdict {
            Verdict::PreReviewing => capitalise(pr.waiting()),
            Verdict::Ready => "Every rule passed.".into(),
            Verdict::Mine => format!(
                "It touches {}.",
                review.and_then(|r| r.manual.clone()).unwrap_or_default()
            ),
            Verdict::NeedsYou if pr.unreadable.is_some() => "The result would not read.".into(),
            Verdict::NeedsYou => {
                let failed = pr.failed();
                format!(
                    "{} rule{} failed: {}.",
                    failed.len(),
                    if failed.len() == 1 { "" } else { "s" },
                    failed.join(", ")
                )
            }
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
                "Files",
                div().child(
                    review
                        .map(|r| r.files)
                        .filter(|&f| f > 0)
                        .map_or("—".into(), |f| f.to_string()),
                ),
            ),
            ("Diff", diff),
            ("Checks", div().text_color(checks.1).child(checks.0)),
            (
                "Comments",
                div().child(if n == 0 {
                    "none".to_string()
                } else {
                    format!("{} of {n} kept", n - self.dropped.len())
                }),
            ),
            (
                "Reviewed",
                div().child(reviewed.unwrap_or("not yet".into())),
            ),
        ];
        let button =
            |id: &'static str, label: &str, key: &str, primary: bool, cx: &mut Context<Self>| {
                widgets::button(id, label, key, primary, cx)
            };
        let approve = |label, primary, cx: &mut Context<Self>| {
            button("approve", label, "A", primary, cx)
                .on_click(cx.listener(|this, _, w, cx| this.approve(w, cx)))
        };
        let changes = |primary, cx: &mut Context<Self>| {
            button("changes", "Request changes", "C", primary, cx)
                .on_click(cx.listener(|this, _, w, cx| this.request_changes(w, cx)))
        };
        let github = |primary, cx: &mut Context<Self>| {
            button("github", "Open on GitHub", "O", primary, cx)
                .on_click(cx.listener(|this, _, _, cx| this.open_on_github(cx)))
        };
        let again = |cx: &mut Context<Self>| {
            button("again", "Review again", "R", false, cx)
                .on_click(cx.listener(|this, _, w, cx| this.review_again(w, cx)))
        };
        let buttons = match verdict {
            Verdict::PreReviewing => vec![github(false, cx), again(cx)],
            Verdict::Ready => vec![approve("Approve", true, cx), github(false, cx), again(cx)],
            Verdict::NeedsYou => vec![
                changes(true, cx),
                approve("Approve anyway", false, cx),
                github(false, cx),
                again(cx),
            ],
            Verdict::Mine => vec![
                github(true, cx),
                changes(false, cx),
                approve("Approve", false, cx),
            ],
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
            .when(verdict == Verdict::PreReviewing, |el| {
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
        let mut out = vec![
            Span::mono(p.key.clone()),
            Span::text(format!("· by {}", p.author)),
        ];
        if let Some(r) = &p.review {
            let ago = time::from_rfc3339(&r.reviewed_at).map(fmt::ago);
            out.push(Span::text(format!(
                "· reviewed {} at",
                ago.map_or("".into(), |a| format!("{a} ago"))
            )));
            out.push(Span::mono(r.head[..r.head.len().min(7)].to_string()));
        }
        out
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("A", "Approve"),
            Hint::new("C", "Request changes"),
            Hint::new("J K", "Comments"),
            Hint::new("Space", "Keep/drop"),
            Hint::new("O", "Open on GitHub"),
            Hint::new("⌘[", "Back"),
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
            .on_action(cx.listener(|this, _: &Approve, w, cx| this.approve(w, cx)))
            .on_action(cx.listener(|this, _: &RequestChanges, w, cx| this.request_changes(w, cx)))
            .on_action(cx.listener(|this, _: &ReviewAgain, w, cx| this.review_again(w, cx)))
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
        let manual = pr
            .review
            .as_ref()
            .and_then(|r| r.manual.clone())
            .filter(|_| pr.section() != Section::PreReviewing);
        let mut left = Vec::new();
        if let Some(m) = manual {
            left.push(banner(&m, &a, cx));
        }
        left.push(self.render_summary(&pr, &a, cx));
        left.push(self.render_rules(&pr, &a, cx));
        left.push(self.render_comments(&pr, &a, cx));
        root.child(widgets::stack(left, cx).flex_1().min_w_0())
            .child(self.render_verdict(&pr, &a, cx))
    }
}

// ===== private =====

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    PreReviewing,
    Ready,
    NeedsYou,
    Mine,
}

impl Verdict {
    fn of(pr: &PrView) -> Self {
        match pr.section() {
            Section::PreReviewing => Self::PreReviewing,
            Section::Ready => Self::Ready,
            Section::NeedsYou
                if pr
                    .review
                    .as_ref()
                    .is_some_and(|r: &Review| r.manual.is_some()) =>
            {
                Self::Mine
            }
            Section::NeedsYou => Self::NeedsYou,
        }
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

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// GitHub anchors a file in a PR's diff by the SHA-256 of its path.
fn hex(path: &str) -> String {
    Sha256::digest(path.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
