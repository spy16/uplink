//! One review: a row per PR, then every PR's summary and comments on the
//! left; the focused PR's round and what you can do with it on the right.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, BoxShadow, Context, Div, Entity, FocusHandle,
    Focusable, ScrollHandle, SharedString, Task, Window, div, point, prelude::*, pulsating_between,
    px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::text::TextView;
use sha2::{Digest, Sha256};
use uplink_api::Host;
use uplink_api::core::review::Comment;
use uplink_api::core::time;
use uplink_ui::appearance::{self, Appearance, Surface};
use uplink_ui::stream::AgentPane;
use uplink_ui::{Hint, Screen, Span, ctx, edit, fmt, navigate, prompt, report, toast, widgets};

use super::{
    Again, Amend, Approve, Edit, ForceAgain, Forget, NextComment, NextPr, OpenOnGitHub, Pause,
    PrevComment, PrevPr, ShowComments, ShowSession, ShowSummary, Submit, SubmitAll, ToggleComment,
    list_route,
};
use crate::api::{self, PrView, ReviewView, Section};

// ===== constants =====

const VERDICT_WIDTH: f32 = 300.;
/// The comment body and excerpt sit under the path, past the checkbox.
const COMMENT_INDENT: f32 = 28.;
const GUTTER: f32 = 44.;
const PR_ROW_HEIGHT: f32 = 34.;

// ===== public types =====

pub struct ReviewScreen {
    id: String,
    review: Option<ReviewView>,
    error: Option<SharedString>,
    /// The PR that S, A, M, R, X and O act on.
    focus: String,
    /// The highlighted comment: its PR and its index in that PR's draft.
    at: Option<(String, usize)>,
    summary_scroll: ScrollHandle,
    comments_scroll: ScrollHandle,
    tab: Tab,
    /// The review's session, attached once the tab is shown.
    terminal: Option<Entity<AgentPane>>,
    focus_handle: FocusHandle,
    /// What is on its way to GitHub or the session, and the PRs it is for.
    busy: Option<(Act, Vec<String>)>,
    /// The last one that failed and why, until the next starts.
    failed: Option<(Act, Vec<String>, SharedString)>,
    loading: Task<()>,
    _events: Task<()>,
}

impl ReviewScreen {
    /// `focus` is the PR to start on; the first when empty.
    pub fn new(id: String, focus: String, cx: &mut Context<Self>) -> Self {
        let events = ctx::subscribe(cx, |this: &mut Self, event, cx| {
            if super::shows(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            id,
            review: None,
            error: None,
            focus,
            at: None,
            summary_scroll: ScrollHandle::new(),
            comments_scroll: ScrollHandle::new(),
            tab: Tab::Summary,
            terminal: None,
            focus_handle: cx.focus_handle(),
            busy: None,
            failed: None,
            loading: Task::ready(()),
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.loading = ctx::load(
            cx,
            move |host, ws| api::get(host, ws, &id),
            |this, review, cx| this.apply(review, cx),
        );
    }

    /// A new draft of the highlighted comment's PR clears the highlight.
    fn apply(&mut self, review: anyhow::Result<ReviewView>, cx: &mut Context<Self>) {
        match review {
            Ok(r) => {
                if !r.prs.iter().any(|p| p.key == self.focus) {
                    self.focus = r.prs.first().map(|p| p.key.clone()).unwrap_or_default();
                }
                let drafted = |r: &ReviewView, key: &str| {
                    r.prs
                        .iter()
                        .find(|p| p.key == key)
                        .and_then(|p| p.draft.as_ref())
                        .map(|d| d.at.clone())
                };
                if let Some((key, _)) = &self.at
                    && self.review.as_ref().map(|old| drafted(old, key)) != Some(drafted(&r, key))
                {
                    self.at = None;
                }
                self.review = Some(r);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    fn prs(&self) -> &[PrView] {
        self.review.as_ref().map_or(&[], |r| &r.prs)
    }

    fn focused(&self) -> Option<&PrView> {
        self.prs().iter().find(|p| p.key == self.focus)
    }

    /// What is under way for PR `key`.
    fn doing(&self, key: &str) -> Option<Act> {
        let (act, keys) = self.busy.as_ref()?;
        keys.iter().any(|k| k == key).then_some(*act)
    }

    /// The PRs ⇧S submits.
    fn drafts(&self) -> Vec<String> {
        self.prs()
            .iter()
            .filter(|p| p.section() == Section::Draft)
            .map(|p| p.key.clone())
            .collect()
    }

    /// When the draft of `key` on show was handed over.
    fn at_hand(&self, key: &str) -> Option<String> {
        let pr = self.prs().iter().find(|p| p.key == key)?;
        Some(pr.draft.as_ref()?.at.clone())
    }

    fn comment(&self) -> Option<&Comment> {
        let (key, ix) = self.at.as_ref()?;
        let pr = self.prs().iter().find(|p| &p.key == key)?;
        pr.draft.as_ref()?.comments.get(*ix)
    }

    /// Every comment, PR by PR, as its PR's key and its index in the draft.
    fn items(&self) -> Vec<(String, usize)> {
        self.prs()
            .iter()
            .flat_map(|p| (0..comments(p).len()).map(move |ix| (p.key.clone(), ix)))
            .collect()
    }

    /// Where a PR's heading, or one of its comments, sits in the Comments
    /// list: a heading per PR, then its comments or one empty line.
    fn row(&self, key: &str, ix: Option<usize>) -> usize {
        let mut row = 0;
        for p in self.prs() {
            if p.key == key {
                return row + ix.map_or(0, |ix| ix + 1);
            }
            row += 1 + comments(p).len().max(1);
        }
        row
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = self.items();
        if items.is_empty() {
            return;
        }
        let i = match self
            .at
            .as_ref()
            .and_then(|at| items.iter().position(|i| i == at))
        {
            Some(i) => (i as isize + delta).clamp(0, items.len() as isize - 1) as usize,
            None => items
                .iter()
                .position(|(key, _)| *key == self.focus)
                .unwrap_or(0),
        };
        let (key, ix) = items[i].clone();
        self.comments_scroll
            .scroll_to_item(self.row(&key, Some(ix)));
        self.focus = key.clone();
        self.at = Some((key, ix));
        self.tab = Tab::Comments;
        cx.notify();
    }

    /// Focuses the next or previous PR and scrolls to it.
    fn switch(&mut self, delta: isize, cx: &mut Context<Self>) {
        let prs = self.prs();
        let Some(at) = prs.iter().position(|p| p.key == self.focus) else {
            return;
        };
        let to = (at as isize + delta).rem_euclid(prs.len() as isize) as usize;
        let key = prs[to].key.clone();
        self.select(key, cx);
    }

    fn select(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(at) = self.prs().iter().position(|p| p.key == key) else {
            return;
        };
        let noted = self
            .review
            .as_ref()
            .is_some_and(|r| !r.note.trim().is_empty());
        self.summary_scroll.scroll_to_item(at + usize::from(noted));
        self.comments_scroll.scroll_to_item(self.row(&key, None));
        if self.at.as_ref().is_some_and(|(k, _)| *k != key) {
            self.at = None;
        }
        self.focus = key;
        cx.notify();
    }

    /// Shows `tab`, attaching the session the first time it is shown. The
    /// session starts off the main thread if it is down.
    fn show(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        if let (Tab::Session, None) = (tab, &self.terminal) {
            let id = self.id.clone();
            let this = cx.entity().downgrade();
            ctx::act(
                window,
                cx,
                move |host, ws| api::attach(host, ws, &id),
                move |a, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        match AgentPane::spawn("review", a, window, cx) {
                            Ok(t) => {
                                if this.tab == Tab::Session {
                                    window.focus(&t.read(cx).focus_handle(cx), cx);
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
            (Tab::Session, Some(t)) => t.read(cx).focus_handle(cx),
            _ => self.focus_handle.clone(),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Flips the highlighted comment here at once, then saves it.
    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, ix)) = self.at.clone() else {
            return;
        };
        if self.doing(&key).is_some() {
            return;
        }
        let Some(c) = self
            .review
            .as_mut()
            .and_then(|r| r.prs.iter_mut().find(|p| p.key == key))
            .and_then(|p| p.draft.as_mut())
            .and_then(|d| d.comments.get_mut(ix))
        else {
            return;
        };
        c.dropped = !c.dropped;
        let at = self.at_hand(&key);
        ctx::act(
            window,
            cx,
            move |host, ws| api::toggle(host, ws, &key, at.as_deref(), ix),
            |_, _, _| {},
        );
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.focus.clone();
        let at = self.at_hand(&key);
        self.run(
            Act::Submit,
            vec![key.clone()],
            move |host, ws| {
                let blocking = api::submit(host, ws, &key, at.as_deref())?;
                Ok(format!("{} {}", said(blocking), api::short(&key)))
            },
            window,
            cx,
        );
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.focus.clone();
        let at = self.at_hand(&key);
        self.run(
            Act::Approve,
            vec![key.clone()],
            move |host, ws| {
                api::approve(host, ws, &key, at.as_deref())?;
                Ok(format!("Approved {}", api::short(&key)))
            },
            window,
            cx,
        );
    }

    /// Submits every PR with a draft you have not submitted, each with its
    /// own verdict.
    fn submit_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let drafts = self.drafts();
        if drafts.is_empty() {
            return report(Err(anyhow::anyhow!("no draft is waiting")), window, cx);
        }
        let id = self.id.clone();
        self.run(
            Act::SubmitAll,
            drafts,
            move |host, ws| {
                let done = api::submit_all(host, ws, &id)?;
                let lines: Vec<String> = done
                    .iter()
                    .map(|(key, blocking)| format!("{} {}", said(*blocking), api::short(key)))
                    .collect();
                Ok(lines.join(" · "))
            },
            window,
            cx,
        );
    }

    fn amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let key = self.focus.clone();
        let this = cx.entity().downgrade();
        prompt(
            format!("Amend the draft on {}", api::short(&key)),
            "What should change?",
            move |how, window, cx| {
                let key = key.clone();
                let _ = this.update(cx, |this, cx| {
                    this.run(
                        Act::Amend,
                        vec![key.clone()],
                        move |host, ws| {
                            api::amend(host, ws, &key, &how)?;
                            Ok(format!("Asked to amend {}", api::short(&key)))
                        },
                        window,
                        cx,
                    )
                });
            },
            window,
            cx,
        );
    }

    fn again(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.focus.clone();
        let act = if force { Act::Force } else { Act::Again };
        self.run(
            act,
            vec![key.clone()],
            move |host, ws| {
                api::again(host, ws, &key, force)?;
                Ok(format!("Asked for a new draft of {}", api::short(&key)))
            },
            window,
            cx,
        );
    }

    /// Pauses or resumes this review's re-reviews.
    fn pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.focus.clone();
        ctx::act(
            window,
            cx,
            move |host, ws| api::pause(host, ws, &key),
            toast,
        );
    }

    fn start(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Submit => self.submit(window, cx),
            Act::SubmitAll => self.submit_all(window, cx),
            Act::Approve => self.approve(window, cx),
            Act::Amend => self.amend(window, cx),
            Act::Again => self.again(false, window, cx),
            Act::Force => self.again(true, window, cx),
        }
    }

    /// Does `work` for the PRs `keys` off the main thread, showing `act`
    /// under way until it ends; then toasts what `work` says it did, or keeps
    /// why it failed.
    fn run(
        &mut self,
        act: Act,
        keys: Vec<String>,
        work: impl FnOnce(&Host, &str) -> anyhow::Result<String> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() || self.focus.is_empty() {
            return;
        }
        self.busy = Some((act, keys));
        self.failed = None;
        cx.notify();
        let (host, ws) = (ctx::host(cx), ctx::workspace(cx));
        cx.spawn_in(window, async move |this, cx| {
            let out = cx
                .background_executor()
                .spawn(async move { work(&host, &ws) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some((act, keys)) = this.busy.take() else {
                    return;
                };
                match out {
                    Ok(done) => toast(done, window, cx),
                    Err(e) => this.failed = Some((act, keys, format!("{e:#}").into())),
                }
                this.reload(cx);
            });
        })
        .detach();
    }

    /// The highlighted comment on the Comments tab, else the focused PR's
    /// review body.
    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let comment = match (self.tab, &self.at, self.comment()) {
            (Tab::Comments, Some((key, ix)), Some(c)) => Some((key.clone(), *ix, c)),
            (Tab::Comments, ..) => return,
            _ => None,
        };
        let (key, ix, title, text) = match comment {
            Some((key, ix, c)) => (
                key,
                Some(ix),
                format!("Comment on {}:{}", c.path, c.line),
                c.body.clone(),
            ),
            None => {
                let Some(draft) = self.focused().and_then(|p| p.draft.as_ref()) else {
                    return;
                };
                (
                    self.focus.clone(),
                    None,
                    format!("Review body of {}", api::short(&self.focus)),
                    draft.summary.clone(),
                )
            }
        };
        if self.doing(&key).is_some() {
            return;
        }
        let this = cx.entity().downgrade();
        let at = self.at_hand(&key);
        edit(
            title,
            text,
            move |text, window, cx| {
                let (key, at) = (key.clone(), at.clone());
                let this = this.clone();
                ctx::act(
                    window,
                    cx,
                    move |host, ws| match ix {
                        Some(ix) => api::edit_comment(host, ws, &key, at.as_deref(), ix, &text),
                        None => api::edit_summary(host, ws, &key, at.as_deref(), &text),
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

    /// Stops watching the focused PR; the list once no PR is left.
    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let key = self.focus.clone();
        let last = self.prs().len() <= 1;
        ctx::act(
            window,
            cx,
            move |host, ws| api::forget(host, ws, &key),
            move |_, window, cx| {
                if last {
                    navigate(list_route(), window, cx);
                }
            },
        );
    }

    /// The highlighted comment's line on GitHub, else the focused PR.
    fn open_on_github(&mut self, cx: &mut Context<Self>) {
        let url = match (&self.at, self.comment()) {
            (Some((key, _)), Some(c)) if self.tab == Tab::Comments => {
                let Some(pr) = self.prs().iter().find(|p| &p.key == key) else {
                    return;
                };
                format!("{}/files#diff-{}R{}", pr.url, hex(&c.path), c.line)
            }
            _ => match self.focused() {
                Some(pr) => pr.url.clone(),
                None => return,
            },
        };
        cx.open_url(&url);
    }

    /// A row per PR: its state, size, checks and how much merging it takes.
    fn render_prs(&self, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let s = &a.base.status;
        let types = &a.base.text_style;
        let rows = self.prs().iter().enumerate().map(|(i, p)| {
            let focused = p.key == self.focus;
            let verdict = Verdict::of(p);
            let (icon, color, state) = verdict.look(a);
            let doing = self.doing(&p.key);
            let under_way = doing.is_some() || verdict.under_way();
            let draft = p.draft.as_ref();
            let state = match (doing, draft.map(|d| (kept(&d.comments), d.comments.len()))) {
                (Some(act), _) => format!("{}…", act.doing()),
                (None, _) if verdict == Verdict::Redrafting => format!("{state} · {}", asked(p)),
                (None, Some((k, n))) if n > 0 => format!("{state} · {k}/{n} kept"),
                _ => state.to_string(),
            };
            let checks = checks(p.checks.as_deref(), a);
            let key = p.key.clone();
            div()
                .id(("pr", i))
                .relative()
                .h(px(PR_ROW_HEIGHT))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(a.frame.radius.button))
                .cursor_pointer()
                .when(focused, |el| {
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
                .on_click(cx.listener(move |this, _, _, cx| this.select(key.clone(), cx)))
                .child(if under_way {
                    widgets::spinner_tile(("pr-spinner", i), s.working.color.0, 22., cx)
                } else {
                    widgets::tile(icon, color, 22., cx)
                })
                .child(
                    a.text(div(), &types.mono_meta)
                        .w(px(92.))
                        .flex_shrink_0()
                        .truncate()
                        .text_color(a.base.text.secondary.0)
                        .child(api::short(&p.key).to_string()),
                )
                .child(
                    a.text(div(), &types.row_title)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(p.title.clone()),
                )
                .children(draft.map(|d| {
                    div()
                        .flex()
                        .gap(px(6.))
                        .children(d.kinds.iter().map(|k| badge(k, a, cx)))
                }))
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
                .child(
                    a.text(div(), &types.meta)
                        .w(px(64.))
                        .text_color(checks.1)
                        .child(checks.0),
                )
                .child(
                    a.text(div(), &types.meta)
                        .w(px(56.))
                        .text_color(a.base.text.secondary.0)
                        .child(draft.map(|d| d.merge.clone()).unwrap_or_default()),
                )
                .child(
                    a.text(div(), &types.meta)
                        .w(px(200.))
                        .flex()
                        .justify_end()
                        .truncate()
                        .text_color(if under_way {
                            s.working.color.0
                        } else {
                            a.base.text.secondary.0
                        })
                        .child(state),
                )
        });
        widgets::panel(Surface::Card, cx)
            .flex_shrink_0()
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows)
    }

    fn render_summary(&self, a: &Appearance, cx: &mut Context<Self>) -> (String, AnyElement) {
        let prs = self.prs();
        let (adds, dels) = prs
            .iter()
            .fold((0, 0), |(x, y), p| (x + p.additions, y + p.deletions));
        let aside = format!(
            "{} PR{} · +{adds} −{dels}",
            prs.len(),
            if prs.len() == 1 { "" } else { "s" }
        );
        let note = self
            .review
            .as_ref()
            .map(|r| r.note.trim().to_string())
            .filter(|n| !n.is_empty());
        let body = div()
            .id("overview")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.summary_scroll)
            .flex()
            .flex_col()
            .gap(px(18.))
            .children(note.map(|n| {
                inset(a)
                    .child(meta(a, "Your note"))
                    .child(a.text(div(), &a.base.text_style.body).child(n))
            }))
            .children(
                prs.iter()
                    .enumerate()
                    .map(|(i, p)| self.render_overview(i, p, a, cx)),
            )
            .into_any_element();
        (aside, body)
    }

    /// One PR's kinds, review body and what it changes.
    fn render_overview(
        &self,
        i: usize,
        p: &PrView,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = p.key == self.focus;
        let key = p.key.clone();
        let draft = p.draft.as_ref().filter(|d| !d.overview.trim().is_empty());
        div()
            .id(("overview", i))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(i > 0, |el| {
                el.pt(px(18.))
                    .border_t_1()
                    .border_color(a.frame.panel.hairline.0)
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select(key.clone(), cx)))
            .child(heading(p, focused, a))
            .child(match draft {
                None => a
                    .text(div(), &a.base.text_style.body)
                    .text_color(a.base.text.secondary.0)
                    .child("Not written yet.")
                    .into_any_element(),
                Some(d) => div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .when(!d.kinds.is_empty(), |el| {
                        el.child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .children(d.kinds.iter().map(|k| badge(k, a, cx))),
                        )
                    })
                    .when(!d.summary.trim().is_empty(), |el| {
                        el.child(
                            inset(a)
                                .child(meta(
                                    a,
                                    if focused {
                                        "Review body · E to edit"
                                    } else {
                                        "Review body"
                                    },
                                ))
                                .child(TextView::markdown(
                                    SharedString::from(format!("summary-md-{i}")),
                                    d.summary.clone(),
                                )),
                        )
                    })
                    .child(TextView::markdown(
                        SharedString::from(format!("overview-md-{i}")),
                        d.overview.clone(),
                    ))
                    .into_any_element(),
            })
            .into_any_element()
    }

    fn render_comments(&self, a: &Appearance, cx: &mut Context<Self>) -> (String, AnyElement) {
        let all: Vec<&Comment> = self.prs().iter().flat_map(comments).collect();
        let aside = match all.len() {
            0 => String::new(),
            n => format!(
                "{} of {n} in your reviews",
                all.iter().filter(|c| !c.dropped).count()
            ),
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        for p in self.prs() {
            rows.push(heading(p, p.key == self.focus, a).into_any_element());
            let cs = comments(p);
            if cs.is_empty() {
                let empty = if p.section() == Section::Reviewing {
                    "No draft yet."
                } else {
                    "Nothing to comment on."
                };
                rows.push(
                    a.text(div(), &a.base.text_style.body)
                        .flex_shrink_0()
                        .pb(px(8.))
                        .text_color(a.base.text.secondary.0)
                        .child(empty)
                        .into_any_element(),
                );
            }
            for (ix, c) in cs.iter().enumerate() {
                let n = rows.len();
                rows.push(self.render_comment(n, &p.key, ix, c, a, cx));
            }
        }
        let body = div()
            .id("comments")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.comments_scroll)
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(rows)
            .into_any_element();
        (aside, body)
    }

    fn render_comment(
        &self,
        row: usize,
        key: &str,
        ix: usize,
        c: &Comment,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kept = !c.dropped;
        let focused = self.at.as_ref().is_some_and(|(k, i)| k == key && *i == ix);
        let s = &a.base.status;
        let tag = if c.severity == "blocking" {
            widgets::pill("blocking", s.danger.color.0, a.tint(s.danger), cx)
        } else {
            widgets::pill("nit", a.base.text.secondary.0, a.base.fill.raised.0, cx)
        };
        let of = (self.prs().len() > 1).then(|| target(key, key == self.focus, a, cx));
        let key = key.to_string();
        inset(a)
            .id(("comment", row))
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
                this.focus = key.clone();
                this.at = Some((key.clone(), ix));
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(widgets::checkbox(kept, 18., cx))
                    .children(of)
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
        (format!("review {}", self.id), body)
    }

    /// Summary, comments and the review's session: one at a time.
    fn render_tabs(&self, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let n: usize = self.prs().iter().map(|p| comments(p).len()).sum();
        let drafting = self.prs().iter().any(|p| Verdict::of(p).under_way());
        let tabs = [
            (Tab::Summary, "Summary"),
            (Tab::Comments, "Comments"),
            (Tab::Session, "Session"),
        ];
        let tab = self.tab;
        let (aside, body) = match tab {
            Tab::Summary => self.render_summary(a, cx),
            Tab::Comments => self.render_comments(a, cx),
            Tab::Session => self.render_session(a, cx),
        };
        let bar = a
            .text(div(), &a.base.text_style.meta)
            .p(px(3.))
            .flex()
            .rounded(px(a.frame.radius.button))
            .bg(a.base.surface.well.alpha(0.5))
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
                    .when(t == Tab::Comments && n > 0, |el| {
                        el.child(
                            div()
                                .text_color(a.base.text.tertiary.0)
                                .child(n.to_string()),
                        )
                    })
                    .when(t == Tab::Session && drafting, |el| {
                        el.child(widgets::spinner(
                            "drafting",
                            a.base.status.working.color.0,
                            12.,
                            cx,
                        ))
                    })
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

    /// `act`'s button: a spinner while it is under way for the focused PR or
    /// the whole review, dim while anything else is.
    fn button(
        &self,
        act: Act,
        label: &str,
        key: &str,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = act.name();
        match &self.busy {
            Some((doing, keys))
                if *doing == act && (act == Act::SubmitAll || keys.contains(&self.focus)) =>
            {
                widgets::busy_button(id, &under_way(act, keys), cx).into_any_element()
            }
            Some(_) => widgets::button(id, label, key, false, cx)
                .opacity(0.4)
                .cursor_default()
                .into_any_element(),
            None => widgets::button(id, label, key, primary, cx)
                .on_click(cx.listener(move |this, _, w, cx| this.start(act, w, cx)))
                .into_any_element(),
        }
    }

    /// The focused PR: where it stands, and every button named for what it
    /// acts on.
    fn render_verdict(&self, pr: &PrView, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let s = &a.base.status;
        let name = api::short(&pr.key);
        let verdict = Verdict::of(pr);
        let doing = self.doing(&pr.key);
        let draft = pr.draft.as_ref();
        let (icon, color, title) = verdict.look(a);
        let title = match (&self.busy, doing) {
            (Some((act, keys)), Some(_)) => under_way(*act, keys),
            _ => title.to_string(),
        };
        let reason = match (doing, verdict) {
            (Some(Act::Amend | Act::Again | Act::Force), _) => "On its way to the session.".into(),
            (Some(_), _) => "On its way to GitHub.".into(),
            (None, Verdict::Reviewing) => {
                "The session is reading the PRs. It is on the Session tab.".into()
            }
            (None, Verdict::Redrafting) => format!(
                "A new draft was {}. This one stays until it lands. The session is on the Session tab.",
                asked(pr)
            ),
            (None, Verdict::Clean | Verdict::Blocking) if pr.raised.is_some() => {
                format!("Needs you: {}", pr.raised.as_deref().unwrap_or_default())
            }
            (None, Verdict::Clean) => "Nothing blocks.".into(),
            (None, Verdict::Blocking) if draft.is_some_and(|d| d.fails) => {
                "The PR fails as it is.".into()
            }
            (None, Verdict::Blocking) => "A comment blocks.".into(),
            (None, Verdict::Submitted) if pr.paused => {
                "Auto re-review is paused for this review. Press P to resume, or R for one now."
                    .into()
            }
            (None, Verdict::Submitted) if pr.round >= pr.max_rounds => {
                "That was the last round. Press R for one more.".into()
            }
            (None, Verdict::Submitted) => format!(
                "Round {} starts when every thread is resolved, or 12 hours after your review if the author pushed.",
                pr.round + 1
            ),
        };
        let drafted = draft.map(|d| {
            let ago = time::from_rfc3339(&d.at).map(fmt::ago);
            format!(
                "{} · {}",
                ago.unwrap_or_default(),
                &d.head[..d.head.len().min(7)]
            )
        });
        let stats = [
            ("Round", format!("{} of {}", pr.round, pr.max_rounds)),
            ("Open threads", pr.unresolved.to_string()),
            ("Drafted", drafted.unwrap_or("not yet".into())),
            ("Head", head(pr)),
            ("Submitted", submitted(pr).unwrap_or("not yet".into())),
        ];
        let sends = if draft.is_some_and(|d| d.blocking()) {
            "Request changes"
        } else {
            "Submit review"
        };
        let submit = (Act::Submit, format!("{sends} · {name}"), "S");
        let approve = (Act::Approve, format!("Approve {name}"), "A");
        let amend = (Act::Amend, format!("Amend {name}"), "M");
        let again = (Act::Again, format!("Review {name} again"), "R");
        let force = (Act::Force, format!("Force re-review {name}"), "⇧R");
        let acts = match verdict {
            Verdict::Reviewing => vec![],
            Verdict::Clean => vec![approve, submit, amend, again],
            Verdict::Blocking | Verdict::Redrafting => vec![submit, approve, amend, again],
            Verdict::Submitted if pr.stale() => vec![again, approve],
            Verdict::Submitted => vec![again, force, approve],
        };
        let primary = matches!(verdict, Verdict::Clean | Verdict::Blocking);
        let mut buttons: Vec<AnyElement> = acts
            .into_iter()
            .enumerate()
            .map(|(i, (act, label, key))| self.button(act, &label, key, primary && i == 0, cx))
            .collect();
        let github = widgets::button("github", &format!("Open {name} on GitHub"), "O", false, cx)
            .on_click(cx.listener(|this, _, _, cx| this.open_on_github(cx)))
            .into_any_element();
        let paused = self.review.as_ref().is_some_and(|r| r.paused);
        let label = match paused {
            true => "Resume auto re-review",
            false => "Pause auto re-review",
        };
        buttons.push(
            widgets::button("pause", label, "P", false, cx)
                .on_click(cx.listener(|this, _, w, cx| this.pause(w, cx)))
                .into_any_element(),
        );
        buttons.insert(
            if verdict == Verdict::Submitted {
                0
            } else {
                buttons.len()
            },
            github,
        );
        let hairline = a.frame.panel.hairline.0;
        let drafts = self.drafts();
        let all = (drafts.len() > 1).then(|| {
            let names: Vec<&str> = drafts.iter().map(|k| api::short(k)).collect();
            div()
                .pt(px(12.))
                .border_t_1()
                .border_color(hairline)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(self.button(
                    Act::SubmitAll,
                    &format!("Submit all · {} PRs", drafts.len()),
                    "⇧S",
                    false,
                    cx,
                ))
                .child(meta(a, names.join(", ")).truncate())
        });
        let failed = self.failed.as_ref().map(|(act, keys, why)| {
            let names: Vec<&str> = keys.iter().map(|k| api::short(k)).collect();
            inset(a)
                .bg(a.tint(s.danger))
                .border_color(s.danger.color.0.alpha(0.3))
                .child(
                    a.text(div(), &a.base.text_style.meta)
                        .text_color(s.danger.color.0)
                        .child(format!("{} failed · {}", act.name(), names.join(", "))),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(relative(1.5))
                        .text_color(a.base.text.secondary.0)
                        .child(why.clone()),
                )
        });
        let n = self.prs().len();
        let at = self.prs().iter().position(|p| p.key == pr.key).unwrap_or(0);
        let working = doing.is_some() || verdict.under_way();
        widgets::panel(Surface::Card, cx)
            .w(px(VERDICT_WIDTH))
            .flex_shrink_0()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(a.hairline(), |el| el.border_l_1().border_color(hairline))
            .child(if working {
                widgets::spinner_tile("verdict-spinner", s.working.color.0, 40., cx)
            } else {
                widgets::tile(icon, color, 40., cx)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(meta(a, "Acts on"))
                    .child(target(&pr.key, true, a, cx))
                    .when(n > 1, |el| {
                        el.child(div().flex_1())
                            .child(meta(a, format!("{} of {n}", at + 1)))
                    }),
            )
            .child(a.text(div(), &a.base.text_style.heading).child(title))
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.5))
                    .text_color(a.base.text.secondary.0)
                    .child(reason),
            )
            .when(working, |el| el.child(progress(a, cx)))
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
                            .child(a.text(div(), &a.base.text_style.mono_meta).child(value))
                    })),
            )
            .child(div().flex_1())
            .children(failed)
            .child(div().flex().flex_col().gap(px(8.)).children(buttons))
            .children(all)
    }
}

impl Screen for ReviewScreen {
    fn title(&self, _: &App) -> SharedString {
        self.review
            .as_ref()
            .map(|r| r.title().into())
            .unwrap_or_else(|| self.id.clone().into())
    }

    fn subtitle(&self, _: &App) -> Vec<Span> {
        let prs = self.prs();
        let mut out = vec![Span::mono(self.id.clone())];
        out.push(Span::text(format!(
            "· {} PR{}",
            prs.len(),
            if prs.len() == 1 { "" } else { "s" }
        )));
        let stale: Vec<&str> = prs
            .iter()
            .filter(|p| p.stale())
            .map(|p| api::short(&p.key))
            .collect();
        if !stale.is_empty() {
            out.push(Span::text(format!(
                "· new commits on {} since the draft",
                stale.join(", ")
            )));
        }
        out
    }

    fn live(&self, _: &App) -> bool {
        self.terminal.is_some()
    }

    fn status(&self, cx: &App) -> Option<AnyElement> {
        let (act, keys) = self.busy.as_ref()?;
        let a = appearance::get(cx);
        let working = a.base.status.working.color.0;
        Some(
            a.text(div(), &a.base.text_style.meta)
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(working)
                .child(widgets::spinner("busy", working, 14., cx))
                .child(under_way(*act, keys))
                .into_any_element(),
        )
    }

    fn hints(&self) -> Vec<Hint> {
        let Some(pr) = self.focused() else {
            return Vec::new();
        };
        let name = api::short(&pr.key);
        let drafts = self.drafts().len();
        let mut out = vec![Hint::new("S", format!("Submit {name}"))];
        if drafts > 1 {
            out.push(Hint::new("⇧S", format!("Submit all · {drafts} PRs")));
        }
        out.extend([
            Hint::new("A", format!("Approve {name}")),
            Hint::new("M", "Amend"),
            Hint::new("E", "Edit"),
            Hint::new("⌃1 ⌃2 ⌃3", "Tabs"),
        ]);
        if self.prs().len() > 1 {
            out.push(Hint::new("[ ]", "PRs"));
        }
        out.extend([
            Hint::new("J K", "Comments"),
            Hint::new("Space", "Keep/drop"),
            Hint::new("R", "Again"),
            Hint::new("⇧R", "Force"),
            Hint::new("X", "Stop watching"),
            Hint::new("P", "Pause re-review"),
            Hint::new("O", "GitHub"),
        ]);
        out
    }
}

impl Focusable for ReviewScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match (self.tab, &self.terminal) {
            (Tab::Session, Some(t)) => t.read(cx).focus_handle(cx),
            _ => self.focus_handle.clone(),
        }
    }
}

impl Render for ReviewScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let root = div()
            .key_context("Review")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .gap(px(a.frame.layout.panel_gap))
            .on_action(cx.listener(|this, _: &Submit, w, cx| this.submit(w, cx)))
            .on_action(cx.listener(|this, _: &SubmitAll, w, cx| this.submit_all(w, cx)))
            .on_action(cx.listener(|this, _: &Approve, w, cx| this.approve(w, cx)))
            .on_action(cx.listener(|this, _: &Amend, w, cx| this.amend(w, cx)))
            .on_action(cx.listener(|this, _: &Edit, w, cx| this.edit(w, cx)))
            .on_action(cx.listener(|this, _: &Again, w, cx| this.again(false, w, cx)))
            .on_action(cx.listener(|this, _: &ForceAgain, w, cx| this.again(true, w, cx)))
            .on_action(cx.listener(|this, _: &Forget, w, cx| this.forget(w, cx)))
            .on_action(cx.listener(|this, _: &Pause, w, cx| this.pause(w, cx)))
            .on_action(cx.listener(|this, _: &OpenOnGitHub, _, cx| this.open_on_github(cx)))
            .on_action(cx.listener(|this, _: &NextComment, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &PrevComment, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &ToggleComment, w, cx| this.toggle(w, cx)))
            .on_action(cx.listener(|this, _: &ShowSummary, w, cx| this.show(Tab::Summary, w, cx)))
            .on_action(cx.listener(|this, _: &ShowComments, w, cx| this.show(Tab::Comments, w, cx)))
            .on_action(cx.listener(|this, _: &ShowSession, w, cx| this.show(Tab::Session, w, cx)))
            .on_action(cx.listener(|this, _: &NextPr, _, cx| this.switch(1, cx)))
            .on_action(cx.listener(|this, _: &PrevPr, _, cx| this.switch(-1, cx)));
        let Some(pr) = self.focused().cloned() else {
            return root.child(
                widgets::panel(Surface::Card, cx)
                    .flex_1()
                    .p(px(18.))
                    .text_color(a.base.text.secondary.0)
                    .child(self.error.clone().unwrap_or_default()),
            );
        };
        root.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(a.frame.layout.panel_gap))
                .child(self.render_prs(&a, cx))
                .child(self.render_tabs(&a, cx)),
        )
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
    /// A draft to replace the one on show was asked for.
    Redrafting,
    Clean,
    Blocking,
    Submitted,
}

impl Verdict {
    fn of(pr: &PrView) -> Self {
        match (pr.section(), &pr.draft) {
            (Section::Reviewing, _) => Self::Reviewing,
            _ if pr.redraft().is_some() => Self::Redrafting,
            (Section::Submitted, _) => Self::Submitted,
            (Section::Draft, Some(d)) if d.blocking() => Self::Blocking,
            (Section::Draft, _) => Self::Clean,
        }
    }

    fn look(self, a: &Appearance) -> (IconName, gpui::Hsla, &'static str) {
        let s = &a.base.status;
        match self {
            Self::Reviewing => (IconName::LoaderCircle, s.working.color.0, "Reviewing"),
            Self::Redrafting => (IconName::LoaderCircle, s.working.color.0, "Redrafting"),
            Self::Clean => (IconName::CircleCheck, s.ok.color.0, "Draft: looks good"),
            Self::Blocking => (
                IconName::CircleAlert,
                s.warn.color.0,
                "Draft: needs changes",
            ),
            Self::Submitted => (IconName::Clock, a.base.lane.owed.0, "With the author"),
        }
    }

    /// The session owes a draft.
    fn under_way(self) -> bool {
        matches!(self, Self::Reviewing | Self::Redrafting)
    }
}

/// Something sent to GitHub or typed into the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Submit,
    SubmitAll,
    Approve,
    Amend,
    Again,
    Force,
}

impl Act {
    fn name(self) -> &'static str {
        match self {
            Self::Submit => "Submit",
            Self::SubmitAll => "Submit all",
            Self::Approve => "Approve",
            Self::Amend => "Amend",
            Self::Again => "Review again",
            Self::Force => "Force re-review",
        }
    }

    /// While it is under way; the PR's name follows.
    fn doing(self) -> &'static str {
        match self {
            Self::Submit | Self::SubmitAll => "Submitting",
            Self::Approve => "Approving",
            Self::Amend => "Amending",
            Self::Again | Self::Force => "Asking to review",
        }
    }
}

/// `Approving feed#864…`, `Submitting 3 PRs…`.
fn under_way(act: Act, keys: &[String]) -> String {
    match keys {
        [key] => format!("{} {}…", act.doing(), api::short(key)),
        keys => format!("{} {} PRs…", act.doing(), keys.len()),
    }
}

/// `asked 4m ago`, for a PR whose draft is being replaced.
fn asked(p: &PrView) -> String {
    match p.redraft().and_then(time::from_rfc3339).map(fmt::ago) {
        Some(ago) if ago != "now" => format!("asked {ago} ago"),
        _ => "asked just now".into(),
    }
}

/// The PR a comment is on or a panel acts on, in the accent when it is the
/// focused one.
fn target(key: &str, focused: bool, a: &Appearance, cx: &App) -> Div {
    let (fg, bg) = if focused {
        (a.accent.accent, a.accent.soft)
    } else {
        (a.base.text.secondary.0, a.base.fill.raised.0)
    };
    widgets::pill(api::short(key).to_string(), fg, bg, cx).flex_shrink_0()
}

/// A bar for work with no end in sight; it moves while the window is in
/// front.
fn progress(a: &Appearance, cx: &App) -> Div {
    let color = a.base.status.working.color;
    let bar = div().w(relative(0.35)).h_full().rounded_full().bg(color.0);
    div()
        .h(px(3.))
        .flex_shrink_0()
        .rounded_full()
        .bg(color.alpha(0.15))
        .child(if widgets::moving(cx) {
            bar.with_animation(
                "progress",
                Animation::new(Duration::from_millis(1600))
                    .repeat()
                    .with_easing(pulsating_between(0., 1.)),
                |bar, delta| bar.ml(relative(0.65 * delta)),
            )
            .into_any_element()
        } else {
            bar.into_any_element()
        })
}

fn said(blocking: bool) -> &'static str {
    if blocking {
        "Changes requested on"
    } else {
        "Review submitted on"
    }
}

/// `2h · changes requested`, once GitHub has the draft.
fn submitted(p: &PrView) -> Option<String> {
    let d = p.draft.as_ref()?;
    let mine = p.mine.as_ref().filter(|m| m.commit == d.head);
    let at = d.submitted.as_deref().or(mine.map(|m| m.at.as_str()))?;
    let state = mine.map(|m| m.state.to_lowercase().replace('_', " "));
    let parts: Vec<String> = [time::from_rfc3339(at).map(fmt::ago), state]
        .into_iter()
        .flatten()
        .collect();
    Some(parts.join(" · "))
}

/// The PR's head as last fetched, and whether the draft read it.
fn head(p: &PrView) -> String {
    let short = &p.head[..p.head.len().min(7)];
    match (&p.draft, p.stale()) {
        _ if p.head.is_empty() => "unknown".into(),
        (Some(_), false) => format!("{short} · reviewed"),
        _ => format!("{short} · not reviewed"),
    }
}

fn comments(p: &PrView) -> &[Comment] {
    p.draft.as_ref().map_or(&[], |d| &d.comments)
}

fn kept(comments: &[Comment]) -> usize {
    comments.iter().filter(|c| !c.dropped).count()
}

fn checks(checks: Option<&str>, a: &Appearance) -> (String, gpui::Hsla) {
    let s = &a.base.status;
    match checks {
        Some("passing") => ("passing".into(), s.ok.color.0),
        Some("failing") => ("failing".into(), s.danger.color.0),
        Some(other) => (other.into(), s.working.color.0),
        None => ("no checks".into(), a.base.text.secondary.0),
    }
}

/// A PR's key and title over its part of a tab.
fn heading(p: &PrView, focused: bool, a: &Appearance) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_baseline()
        .gap(px(10.))
        .child(
            a.text(div(), &a.base.text_style.mono_meta)
                .text_color(if focused {
                    a.accent.accent
                } else {
                    a.base.text.secondary.0
                })
                .child(api::short(&p.key).to_string()),
        )
        .child(
            a.text(div(), &a.base.text_style.heading)
                .min_w_0()
                .truncate()
                .child(p.title.clone()),
        )
}

/// A boxed block inside a tab: a comment, a review body, your note.
fn inset(a: &Appearance) -> Div {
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
}

fn meta(a: &Appearance, text: impl Into<SharedString>) -> Div {
    a.text(div(), &a.base.text_style.meta)
        .text_color(a.base.text.secondary.0)
        .child(text.into())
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
        .bg(a.base.surface.well.alpha(0.86))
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
