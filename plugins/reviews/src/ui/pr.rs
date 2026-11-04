//! One PR under review: what it does and the draft's comments on the left;
//! the round and what you can do on the right.

use std::collections::BTreeSet;

use gpui::{
    AnyElement, App, BoxShadow, Context, Div, Entity, FocusHandle, Focusable, ScrollHandle,
    SharedString, Task, Window, div, point, prelude::*, px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::text::TextView;
use sha2::{Digest, Sha256};
use uplink_api::Host;
use uplink_api::core::github::LineComment;
use uplink_api::core::review::{Comment, MAX_ROUNDS};
use uplink_api::core::time;
use uplink_ui::appearance::{self, Appearance, Surface};
use uplink_ui::terminal::Terminal;
use uplink_ui::{Hint, Screen, Span, ctx, edit, fmt, navigate, prompt, report, toast, widgets};

use super::{
    Again, Amend, Approve, Edit, Forget, NextComment, NextPr, OpenOnGitHub, PrevComment, PrevPr,
    ShowComments, ShowSession, ShowSummary, Submit, ToggleComment, list_route, pr_route,
};
use crate::api::{self, PrView, ReviewView, Section};

// ===== constants =====

const VERDICT_WIDTH: f32 = 300.;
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
    tab: Tab,
    /// Every PR in its review, this one too.
    siblings: Vec<String>,
    /// The review's session, attached once the tab is shown.
    terminal: Option<Entity<Terminal>>,
    focus_handle: FocusHandle,
    /// What is on its way to GitHub, said in the toolbar.
    busy: Option<&'static str>,
    loading: Task<()>,
    _events: Task<()>,
}

impl PrScreen {
    pub fn new(key: String, cx: &mut Context<Self>) -> Self {
        let events = ctx::subscribe(cx, |this: &mut Self, event, cx| {
            if super::shows(event, cx) {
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
            tab: Tab::Summary,
            siblings: Vec::new(),
            terminal: None,
            focus_handle: cx.focus_handle(),
            busy: None,
            loading: Task::ready(()),
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    /// A new draft resets what was kept.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let key = self.key.clone();
        self.loading = ctx::load(
            cx,
            move |host, ws| api::of(host, ws, &key),
            |this, review, cx| this.apply(review, cx),
        );
    }

    fn apply(&mut self, review: anyhow::Result<ReviewView>, cx: &mut Context<Self>) {
        let found = review.and_then(|r| {
            self.siblings = r.prs.iter().map(|p| p.key.clone()).collect();
            r.prs
                .into_iter()
                .find(|p| p.key == self.key)
                .ok_or_else(|| anyhow::anyhow!("{} is not under review", api::short(&self.key)))
        });
        match found {
            Ok(pr) => {
                let draft = |p: &PrView| p.draft.as_ref().map(|d| d.at.clone());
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
            .and_then(|p| p.draft.as_ref())
            .map_or(&[], |d| &d.comments)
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
        self.tab = Tab::Comments;
        self.scroll.scroll_to_item(at);
        cx.notify();
    }

    /// Shows `tab`, attaching the session the first time it is shown. The
    /// session starts off the main thread if it is down.
    fn show(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        if let (Tab::Session, None, Some(pr)) = (tab, &self.terminal, &self.pr) {
            let id = pr.review.clone();
            let this = cx.entity().downgrade();
            ctx::act(
                window,
                cx,
                move |host, ws| api::attach(host, ws, &id),
                move |a, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        match Terminal::spawn("review", &a.argv, &a.env, None, cx) {
                            Ok(t) => {
                                if this.tab == Tab::Session {
                                    window.focus(&t.read(cx).focus_handle(), cx);
                                }
                                this.terminal = Some(t);
                            }
                            Err(e) => report(Err(e), window, cx),
                        }
                        cx.notify();
                    });
                },
            );
        }
        let focus = match (tab, &self.terminal) {
            (Tab::Session, Some(t)) => t.read(cx).focus_handle(),
            _ => self.focus_handle.clone(),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    /// The next or previous PR in the review.
    fn switch(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.siblings.iter().position(|k| k == &self.key) else {
            return;
        };
        let to = (at as isize + delta).rem_euclid(self.siblings.len() as isize) as usize;
        if to != at {
            navigate(pr_route(&self.siblings[to]), window, cx);
        }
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
        if self.busy.is_some() {
            return;
        }
        let fails = self
            .pr
            .as_ref()
            .and_then(|p| p.draft.as_ref())
            .is_some_and(|d| d.fails);
        let blocking = fails || self.kept().iter().any(|c| c.severity == "blocking");
        let kept = self.line_comments();
        let key = self.key.clone();
        let what = if blocking {
            "Changes requested on"
        } else {
            "Review submitted on"
        };
        self.publish(
            "Submitting…",
            what,
            move |host, ws| api::submit(host, ws, &key, &kept, blocking),
            cx,
            window,
        );
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let kept = self.line_comments();
        let key = self.key.clone();
        self.publish(
            "Approving…",
            "Approved",
            move |host, ws| api::approve(host, ws, &key, &kept),
            cx,
            window,
        );
    }

    /// Sends a review to GitHub off the main thread, saying `busy` until it
    /// lands; then toasts `done` and goes back to the list.
    fn publish(
        &mut self,
        busy: &'static str,
        done: &'static str,
        work: impl FnOnce(&Host, &str) -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
        window: &mut Window,
    ) {
        self.busy = Some(busy);
        cx.notify();
        let (host, ws) = (ctx::host(cx), ctx::workspace(cx));
        let short = api::short(&self.key).to_string();
        cx.spawn_in(window, async move |this, cx| {
            let out = cx
                .background_executor()
                .spawn(async move { work(&host, &ws) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                cx.notify();
                match out {
                    Ok(()) => {
                        toast(format!("{done} {short}"), window, cx);
                        navigate(list_route(), window, cx);
                    }
                    Err(e) => report(Err(e), window, cx),
                }
            });
        })
        .detach();
    }

    fn amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        prompt(
            format!("Amend the draft on {}", api::short(&key)),
            "What should change?",
            move |how, window, cx| {
                let key = key.clone();
                ctx::act(
                    window,
                    cx,
                    move |host, ws| api::amend(host, ws, &key, &how),
                    |_, _, _| {},
                );
            },
            window,
            cx,
        );
    }

    /// The highlighted comment on the Comments tab, else the review body.
    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.pr.as_ref().and_then(|p| p.draft.as_ref()) else {
            return;
        };
        let key = self.key.clone();
        let this = cx.entity().downgrade();
        let comment = if matches!(self.tab, Tab::Comments) {
            let Some(c) = self.at.and_then(|ix| Some((ix, draft.comments.get(ix)?))) else {
                return;
            };
            Some(c)
        } else {
            None
        };
        let (title, text) = match comment {
            Some((_, c)) => (format!("Comment on {}:{}", c.path, c.line), c.body.clone()),
            None => (
                format!("Review body of {}", api::short(&key)),
                draft.summary.clone(),
            ),
        };
        let ix = comment.map(|(ix, _)| ix);
        edit(
            title,
            text,
            move |text, window, cx| {
                let key = key.clone();
                let this = this.clone();
                ctx::act(
                    window,
                    cx,
                    move |host, ws| match ix {
                        Some(ix) => api::edit_comment(host, ws, &key, ix, &text),
                        None => api::edit_summary(host, ws, &key, &text),
                    },
                    move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| this.reload(cx));
                    },
                );
            },
            window,
            cx,
        );
    }

    fn again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        ctx::act(
            window,
            cx,
            move |host, ws| api::again(host, ws, &key),
            |_, _, _| {},
        );
    }

    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        ctx::act(
            window,
            cx,
            move |host, ws| api::forget(host, ws, &key),
            |_, window, cx| navigate(list_route(), window, cx),
        );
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

    fn render_summary(&self, pr: &PrView, a: &Appearance, cx: &App) -> (String, AnyElement) {
        let facts = [
            pr.size(),
            match pr.checks.as_deref() {
                Some(c) => format!("checks {c}"),
                None => "no checks".into(),
            },
        ];
        let Some(draft) = pr.draft.as_ref().filter(|d| !d.overview.trim().is_empty()) else {
            let body = empty(IconName::FileText, "Not written yet.", a, cx);
            return (facts.join(" · "), body);
        };
        let body = div()
            .id("overview")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(!draft.kinds.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .children(draft.kinds.iter().map(|k| badge(k, a, cx))),
                )
            })
            .when(!draft.summary.trim().is_empty(), |el| {
                el.child(
                    div()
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
                        .child(
                            a.text(div(), &a.base.text_style.meta)
                                .text_color(a.base.text.secondary.0)
                                .child("Review body · E to edit"),
                        )
                        .child(TextView::markdown("summary-md", draft.summary.clone())),
                )
            })
            .child(TextView::markdown("overview-md", draft.overview.clone()))
            .into_any_element();
        (facts.join(" · "), body)
    }

    fn render_comments(
        &self,
        pr: &PrView,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> (String, AnyElement) {
        let comments = self.comments().to_vec();
        let n = comments.len();
        let aside = if n > 0 {
            format!("{} of {n} in your review", n - self.dropped.len())
        } else {
            String::new()
        };
        let body: AnyElement = if n == 0 {
            if pr.section() == Section::Reviewing {
                empty(IconName::Clock, "No draft yet.", a, cx)
            } else {
                empty(IconName::MessageSquare, "Nothing to comment on.", a, cx)
            }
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
        (aside, body)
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

    /// The review's session, live.
    fn render_session(&self, a: &Appearance, cx: &App) -> (String, AnyElement) {
        let body = match &self.terminal {
            Some(t) => div().flex_1().min_h_0().child(t.clone()).into_any_element(),
            None => empty(IconName::SquareTerminal, "Not attached.", a, cx),
        };
        let aside = self
            .pr
            .as_ref()
            .map(|p| format!("review {}", p.review))
            .unwrap_or_default();
        (aside, body)
    }

    /// Summary, comments and the review's session: one at a time.
    fn render_tabs(&self, pr: &PrView, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let n = self.comments().len();
        let mut tabs = vec![
            (Tab::Summary, "Summary".to_string()),
            (
                Tab::Comments,
                if n > 0 {
                    format!("Comments {n}")
                } else {
                    "Comments".into()
                },
            ),
        ];
        tabs.push((Tab::Session, "Session".into()));
        let tab = self.tab;
        let (aside, body) = match tab {
            Tab::Summary => self.render_summary(pr, a, cx),
            Tab::Comments => self.render_comments(pr, a, cx),
            Tab::Session => self.render_session(a, cx),
        };
        let bar = a
            .text(div(), &a.base.text_style.meta)
            .p(px(3.))
            .flex()
            .rounded(px(a.frame.radius.button))
            .bg(a.base.surface.terminal.alpha(0.5))
            .text_color(a.base.text.secondary.0)
            .children(tabs.into_iter().enumerate().map(|(i, (t, label))| {
                div()
                    .id(("tab", i))
                    .h(px(26.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(a.frame.radius.chip))
                    .cursor_pointer()
                    .when(t == tab, |el| {
                        el.bg(a.base.fill.raised.0)
                            .text_color(a.base.text.primary.0)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.show(t, window, cx)))
                    .child(label)
                    .child(
                        div()
                            .text_color(a.base.text.tertiary.0)
                            .child((i + 1).to_string()),
                    )
            }));
        card(cx)
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(bar)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(a.base.text.secondary.0)
                            .child(aside),
                    ),
            )
            .child(body)
    }

    fn render_verdict(&self, pr: &PrView, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let s = &a.base.status;
        let verdict = Verdict::of(pr);
        let draft = pr.draft.as_ref();
        let (icon, color, title) = match verdict {
            Verdict::Reviewing => (IconName::LoaderCircle, s.working.color.0, "Reviewing"),
            Verdict::Clean => (IconName::CircleCheck, s.ok.color.0, "Draft: looks good"),
            Verdict::Blocking => (
                IconName::CircleAlert,
                s.warn.color.0,
                "Draft: needs changes",
            ),
            Verdict::Submitted => (IconName::Clock, a.base.lane.owed.0, "With the author"),
        };
        let reason = match verdict {
            Verdict::Reviewing => {
                "The session is reading the PRs. It is on the Session tab.".into()
            }
            Verdict::Clean => "Nothing blocks.".into(),
            Verdict::Blocking if draft.is_some_and(|d| d.fails) => "The PR fails as it is.".into(),
            Verdict::Blocking => "A comment blocks.".into(),
            Verdict::Submitted if pr.round >= MAX_ROUNDS => {
                "That was the last round. Press R for one more.".into()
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
        let drafted = draft.map(|d| {
            let ago = time::from_rfc3339(&d.at).map(fmt::ago);
            format!(
                "{} · {}",
                ago.unwrap_or_default(),
                &d.head[..d.head.len().min(7)]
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
            ("Drafted", div().child(drafted.unwrap_or("not yet".into()))),
        ];
        let button =
            |id: &'static str, label: &str, key: &str, primary: bool, cx: &mut Context<Self>| {
                widgets::button(id, label, key, primary, cx)
            };
        let submit = |primary, cx: &mut Context<Self>| {
            button("submit", "Submit review", "S", primary, cx)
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
        let again = |cx: &mut Context<Self>| {
            button("again", "Review again", "R", false, cx)
                .on_click(cx.listener(|this, _, w, cx| this.again(w, cx)))
        };
        let github = |cx: &mut Context<Self>| {
            button("github", "Open on GitHub", "O", false, cx)
                .on_click(cx.listener(|this, _, _, cx| this.open_on_github(cx)))
        };
        let buttons = match verdict {
            Verdict::Reviewing => vec![github(cx)],
            Verdict::Clean => vec![
                approve(true, cx),
                submit(false, cx),
                amend(cx),
                again(cx),
                github(cx),
            ],
            Verdict::Blocking => vec![
                submit(true, cx),
                approve(false, cx),
                amend(cx),
                again(cx),
                github(cx),
            ],
            Verdict::Submitted => vec![github(cx), again(cx), approve(false, cx)],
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
        if let Some(busy) = self.busy {
            out.push(Span::text(format!("· {busy}")));
        }
        if !p.author.is_empty() {
            out.push(Span::text(format!("· by {}", p.author)));
        }
        out.push(Span::text(format!("· round {}", p.round)));
        if self.siblings.len() > 1 {
            let at = self
                .siblings
                .iter()
                .position(|k| k == &self.key)
                .unwrap_or(0);
            out.push(Span::text(format!(
                "· {} of {} in {}",
                at + 1,
                self.siblings.len(),
                p.review
            )));
        }
        if p.stale() {
            out.push(Span::text("· new commits since the draft"));
        }
        out
    }

    fn live(&self, _: &App) -> bool {
        self.terminal.is_some()
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("S", "Submit"),
            Hint::new("A", "Approve"),
            Hint::new("M", "Amend"),
            Hint::new("E", "Edit"),
            Hint::new("1 2 3", "Tabs"),
            Hint::new("[ ]", "PRs"),
            Hint::new("J K", "Comments"),
            Hint::new("Space", "Keep/drop"),
            Hint::new("R", "Again"),
            Hint::new("X", "Stop watching"),
            Hint::new("O", "GitHub"),
        ]
    }
}

impl Focusable for PrScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match (self.tab, &self.terminal) {
            (Tab::Session, Some(t)) => t.read(cx).focus_handle(),
            _ => self.focus_handle.clone(),
        }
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
            .on_action(cx.listener(|this, _: &Edit, w, cx| this.edit(w, cx)))
            .on_action(cx.listener(|this, _: &Again, w, cx| this.again(w, cx)))
            .on_action(cx.listener(|this, _: &Forget, w, cx| this.forget(w, cx)))
            .on_action(cx.listener(|this, _: &OpenOnGitHub, _, cx| this.open_on_github(cx)))
            .on_action(cx.listener(|this, _: &NextComment, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &PrevComment, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &ToggleComment, _, cx| this.toggle(cx)))
            .on_action(cx.listener(|this, _: &ShowSummary, w, cx| this.show(Tab::Summary, w, cx)))
            .on_action(cx.listener(|this, _: &ShowComments, w, cx| this.show(Tab::Comments, w, cx)))
            .on_action(cx.listener(|this, _: &ShowSession, w, cx| this.show(Tab::Session, w, cx)))
            .on_action(cx.listener(|this, _: &NextPr, w, cx| this.switch(1, w, cx)))
            .on_action(cx.listener(|this, _: &PrevPr, w, cx| this.switch(-1, w, cx)));
        let Some(pr) = self.pr.clone() else {
            return root.child(
                widgets::panel(Surface::Card, cx)
                    .flex_1()
                    .p(px(18.))
                    .text_color(a.base.text.secondary.0)
                    .child(self.error.clone().unwrap_or_default()),
            );
        };
        root.child(self.render_tabs(&pr, &a, cx).flex_1().min_w_0())
            .child(self.render_verdict(&pr, &a, cx))
    }
}

// ===== private =====

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Summary,
    Comments,
    Session,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Reviewing,
    Clean,
    Blocking,
    Submitted,
}

impl Verdict {
    fn of(pr: &PrView) -> Self {
        match (pr.section(), &pr.draft) {
            (Section::Reviewing, _) => Self::Reviewing,
            (Section::Submitted, _) => Self::Submitted,
            (Section::Draft, Some(d)) if d.blocking() => Self::Blocking,
            (Section::Draft, _) => Self::Clean,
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

/// A tab with nothing to show yet.
fn empty(icon: IconName, message: &'static str, a: &Appearance, cx: &App) -> AnyElement {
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
}

/// A kind of change, coloured by what it asks of a reviewer.
fn badge(kind: &str, a: &Appearance, cx: &App) -> Div {
    let s = &a.base.status;
    let (fg, bg) = match kind {
        "fix" | "security" => (s.danger.color.0, a.tint(s.danger)),
        "feature" => (s.ok.color.0, a.tint(s.ok)),
        "performance" => (s.working.color.0, a.tint(s.working)),
        "config" => (s.warn.color.0, a.tint(s.warn)),
        _ => (a.base.text.secondary.0, a.base.fill.raised.0),
    };
    widgets::pill(kind, fg, bg, cx)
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
