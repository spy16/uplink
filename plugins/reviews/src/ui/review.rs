//! One review: the focused PR's impact card on the left; its diff on the
//! right, split by what it does or file by file, with the draft's comments.

mod card;
mod chunks;
mod diff;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, BoxShadow, Context, Div, Entity, FocusHandle,
    Focusable, ListAlignment, ListState, ScrollHandle, SharedString, Stateful, Task, Window,
    canvas, div, point, prelude::*, pulsating_between, px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::text::TextView;
use sha2::{Digest, Sha256};
use uplink_api::Host;
use uplink_api::core::card::Level;
use uplink_api::core::review::Comment;
use uplink_api::core::time;
use uplink_ui::appearance::{self, Appearance, Surface};
use uplink_ui::stream::AgentPane;
use uplink_ui::{Hint, Screen, Span, ctx, edit, fmt, navigate, prompt, report, toast, widgets};

use super::{
    Again, Amend, Approve, Ask, Edit, ForceAgain, Forget, NextPr, NextStop, OpenOnGitHub, Pause,
    PrevPr, PrevStop, ShowChunks, ShowDiff, ShowSession, Submit, SubmitAll, ToggleComment,
    list_route,
};
use crate::api::{self, PrView, ReviewView, Section};
use crate::reading::{Part, Reading, Row as PartRow};

// ===== constants =====

const GUTTER: f32 = 44.;
/// Rows of code the Diff tab keeps above the comment it scrolls to.
const ABOVE: usize = 8;
const PR_ROW_HEIGHT: f32 = 34.;

// ===== public types =====

pub struct ReviewScreen {
    id: String,
    review: Option<ReviewView>,
    error: Option<SharedString>,
    /// The PR on show, which every key acts on.
    focus: String,
    /// Each PR's draft over its diff, by key.
    read: HashMap<String, Read>,
    /// Where J and K are in the focused PR.
    at: At,
    /// The line of pseudocode picked in the open part.
    step: Option<usize>,
    /// Parts opened since the page was, by PR.
    seen: HashSet<(String, usize)>,
    /// Parts whose every row shows.
    whole: HashSet<(String, usize)>,
    parts_scroll: ScrollHandle,
    /// Set to scroll the highlighted comment into view as it is drawn.
    reveal: Rc<Cell<bool>>,
    /// The Diff tab's rows, and what is in view of them.
    rows: Vec<diff::Row>,
    lines: ListState,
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
            read: HashMap::new(),
            at: At::default(),
            step: None,
            seen: HashSet::new(),
            whole: HashSet::new(),
            parts_scroll: ScrollHandle::new(),
            reveal: Rc::default(),
            rows: Vec::new(),
            lines: ListState::new(0, ListAlignment::Top, px(600.)),
            tab: Tab::Chunks,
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

    fn apply(&mut self, review: anyhow::Result<ReviewView>, cx: &mut Context<Self>) {
        match review {
            Ok(r) => {
                if !r.prs.iter().any(|p| p.key == self.focus) {
                    self.focus = r.prs.first().map(|p| p.key.clone()).unwrap_or_default();
                    self.at = At::default();
                }
                self.review = Some(r);
                self.error = None;
                self.read_focused(cx);
            }
            Err(e) => self.error = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    /// Lays the focused PR's draft over its diff, unless that is done or under
    /// way for this draft and head. One that failed is tried again, its error
    /// on show until then.
    fn read_focused(&mut self, cx: &mut Context<Self>) {
        let Some(pr) = self.focused() else { return };
        let key = pr.key.clone();
        let of = match &pr.draft {
            Some(d) => format!("{} {}", d.head, d.at),
            None => pr.head.clone(),
        };
        if pr.draft.is_none() && pr.head.is_empty() {
            return;
        }
        let mut got = None;
        match self.read.remove(&key) {
            Some(r) if r.of == of && !matches!(r.got, Some(Err(_))) => {
                self.read.insert(key, r);
                return self.lay_rows();
            }
            Some(r) if r.of == of => got = r.got,
            Some(_) => {
                self.seen.retain(|(k, _)| *k != key);
                self.whole.retain(|(k, _)| *k != key);
                self.at = At::default();
                self.step = None;
            }
            None => {}
        }
        let (k, back) = (key.clone(), key.clone());
        let task = ctx::load(
            cx,
            move |host, ws| api::reading(host, ws, &k),
            move |this, got, cx| this.arrived(back, got, cx),
        );
        self.read.insert(
            key,
            Read {
                of,
                got,
                _task: task,
            },
        );
        self.lay_rows();
    }

    fn arrived(&mut self, key: String, got: anyhow::Result<Reading>, cx: &mut Context<Self>) {
        if let Some(r) = self.read.get_mut(&key) {
            r.got = Some(match got {
                Ok(reading) => Ok(Arc::new(reading)),
                Err(e) => Err(format!("{e:#}").into()),
            });
        }
        if key == self.focus {
            if self.at == At::default()
                && let Some(first) = self.stops().first()
            {
                self.go(*first);
            }
            self.lay_rows();
            cx.notify();
        }
    }

    /// `key`'s draft over its diff, or why there is none; `None` while it is
    /// on its way.
    fn reading(&self, key: &str) -> Option<Result<&Reading, &SharedString>> {
        let got = self.read.get(key)?.got.as_ref()?;
        Some(got.as_ref().map(|r| &**r))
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

    /// The highlighted comment.
    fn comment(&self) -> Option<(usize, &Comment)> {
        let ix = self.at.comment?;
        Some((ix, comments(self.focused()?).get(ix)?))
    }

    /// Where J and K stop in the focused PR: each part worth a look, then its
    /// comments; then the comments no part shows.
    fn stops(&self) -> Vec<At> {
        let Some(pr) = self.focused() else {
            return Vec::new();
        };
        let alone = |ix| At {
            part: None,
            comment: Some(ix),
        };
        let Some(Ok(reading)) = self.reading(&pr.key) else {
            return (0..comments(pr).len()).map(alone).collect();
        };
        let mut out = Vec::new();
        for (i, p) in reading.parts.iter().enumerate() {
            let part = Some(i);
            if p.chunk.level != Level::Skip {
                out.push(At {
                    part,
                    comment: None,
                });
            }
            out.extend(p.comments.iter().map(|&ix| At {
                part,
                comment: Some(ix),
            }));
        }
        out.extend(reading.loose.iter().copied().map(alone));
        out
    }

    /// To the next or previous stop, and on to the next PR past the last.
    fn walk(&mut self, delta: isize, cx: &mut Context<Self>) {
        let stops = self.stops();
        let from = stops.iter().position(|s| *s == self.at);
        let to = match from {
            Some(i) => i as isize + delta,
            None => 0,
        };
        match usize::try_from(to).ok().and_then(|to| stops.get(to)) {
            Some(stop) => {
                self.go(*stop);
                self.reveal();
            }
            None if self.prs().len() > 1 => {
                let at = self.prs().iter().position(|p| p.key == self.focus);
                let next = at.and_then(|at| self.prs().get(at.checked_add_signed(delta)?));
                if let Some(key) = next.map(|p| p.key.clone()) {
                    self.select(key, cx);
                }
            }
            None => {}
        }
        cx.notify();
    }

    fn go(&mut self, to: At) {
        if self.at.part != to.part {
            self.step = None;
        }
        self.at = to;
        if let Some(part) = to.part {
            self.seen.insert((self.focus.clone(), part));
        }
    }

    /// Scrolls the tab on show to where J and K are.
    fn reveal(&self) {
        match self.tab {
            Tab::Chunks => match (self.at.comment, self.at.part) {
                (Some(_), _) => self.reveal.set(true),
                (None, Some(part)) => self.parts_scroll.scroll_to_item(part),
                (None, None) => {}
            },
            Tab::Diff => {
                let first = || {
                    let Some(Ok(r)) = self.reading(&self.focus) else {
                        return None;
                    };
                    let rows = &r.parts.get(self.at.part?)?.rows;
                    let line = rows.iter().find_map(|r| match *r {
                        PartRow::Line(f, l) => Some(diff::Row::Line(f, l)),
                        _ => None,
                    });
                    line.or(match rows.first()? {
                        PartRow::File(f) => Some(diff::Row::File(*f)),
                        _ => None,
                    })
                };
                match (self.at.comment, first()) {
                    (Some(ix), _) => self.show_row(diff::Row::Comment(ix), ABOVE),
                    (None, Some(row)) => self.show_row(row, 1),
                    (None, None) => {}
                }
            }
            Tab::Session => {}
        }
    }

    /// Opens part `i`, or closes it.
    fn toggle_part(&mut self, i: usize, cx: &mut Context<Self>) {
        let part = (self.at.part != Some(i)).then_some(i);
        self.go(At {
            part,
            comment: None,
        });
        cx.notify();
    }

    /// Opens the part that holds the first of the lines `ats` name.
    fn open_at(&mut self, ats: &[String], cx: &mut Context<Self>) {
        let Some(Ok(reading)) = self.reading(&self.focus) else {
            return;
        };
        let named = reading.named(ats);
        let holds = |p: &Part| {
            let line = |r: &PartRow| matches!(*r, PartRow::Line(f, l) if named.contains(&(f, l)));
            p.rows.iter().any(line)
        };
        let Some(i) = reading.parts.iter().position(holds) else {
            return;
        };
        self.tab = Tab::Chunks;
        self.go(At {
            part: Some(i),
            comment: None,
        });
        self.reveal();
        cx.notify();
    }

    /// Focuses the next or previous PR.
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
        if self.focus == key || !self.prs().iter().any(|p| p.key == key) {
            return;
        }
        self.focus = key;
        self.at = At::default();
        self.step = None;
        self.read_focused(cx);
        if let Some(first) = self.stops().first() {
            self.go(*first);
        }
        self.parts_scroll.scroll_to_item(0);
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
        self.reveal();
        cx.notify();
    }

    /// Flips the highlighted comment here at once, then saves it.
    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.at.comment else {
            return;
        };
        self.toggle_comment(ix, window, cx);
    }

    fn toggle_comment(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.focus.clone();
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
        ctx::act(
            window,
            cx,
            move |host, ws| api::toggle(host, ws, &key, ix),
            |_, _, _| {},
        );
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.focus.clone();
        self.run(
            Act::Submit,
            vec![key.clone()],
            move |host, ws| {
                let blocking = api::submit(host, ws, &key)?;
                Ok(format!("{} {}", said(blocking), api::short(&key)))
            },
            window,
            cx,
        );
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.focus.clone();
        self.run(
            Act::Approve,
            vec![key.clone()],
            move |host, ws| {
                api::approve(host, ws, &key)?;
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

    /// Asks the session about the open part, and shows the session, where the
    /// answer comes.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let part = match (self.reading(&self.focus), self.at.part) {
            (Some(Ok(r)), Some(i)) => r.parts.get(i),
            _ => None,
        };
        let what = match part {
            Some(p) => format!("“{}”", p.chunk.title),
            None => api::short(&self.focus).to_string(),
        };
        let about = match part {
            Some(p) => format!("the chunk “{}” of {}", p.chunk.title, self.focus),
            None => self.focus.clone(),
        };
        let id = self.id.clone();
        let this = cx.entity().downgrade();
        prompt(
            format!("Ask about {what}"),
            "What do you want to know?",
            move |question, window, cx| {
                let text = format!(
                    "A question about {about}: {question}\n\nAnswer here, in a few lines. Change the draft only if I ask for it."
                );
                let (id, this) = (id.clone(), this.clone());
                ctx::act(
                    window,
                    cx,
                    move |host, ws| api::tell(host, ws, &id, &text),
                    move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.show(Tab::Session, window, cx));
                    },
                );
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

    /// The highlighted comment, else the focused PR's review body.
    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let comment = self.comment().map(|(ix, c)| (self.focus.clone(), ix, c));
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
        let Some(pr) = self.focused() else { return };
        let url = match self.comment() {
            Some((_, c)) => format!("{}/files#diff-{}R{}", pr.url, hex(&c.path), c.line),
            None => pr.url.clone(),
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

    /// Laid over the highlighted comment: once asked to, scrolls the Chunks tab
    /// just far enough to show all of it, or its top when it is too tall.
    fn scroll_here(&self) -> impl IntoElement + use<> {
        let (asked, scroll) = (self.reveal.clone(), self.parts_scroll.clone());
        canvas(
            move |at, window, _| {
                if !asked.take() {
                    return;
                }
                let view = scroll.bounds();
                let margin = px(12.);
                let over = view.top() - at.top() + margin;
                let under = at.bottom() - view.bottom() + margin;
                let by = match () {
                    () if over > px(0.) => over,
                    () if under > px(0.) => -under.min(at.top() - view.top()),
                    () => return,
                };
                scroll.set_offset(scroll.offset() + point(px(0.), by));
                window.request_animation_frame();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// A comment on the focused PR; with the lines the agent quoted when
    /// `quoted`, where the diff is not beside it.
    fn render_comment(
        &self,
        ix: usize,
        c: &Comment,
        quoted: bool,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = self.at.comment == Some(ix);
        let s = &a.base.status;
        let blocks = c.severity == "blocking";
        let (name, color, tint) = match blocks {
            true => ("Blocking", s.danger.color.0, a.tint(s.danger)),
            false => ("Nit", a.base.text.secondary.0, a.base.fill.raised.0),
        };
        let label = if c.dropped { "Put back" } else { "Drop" };
        inset(a)
            .relative()
            .id(("comment", ix))
            .bg(tint)
            .when(focused, |el| {
                el.border_color(a.accent.line).shadow(vec![BoxShadow {
                    color: a.accent.glow,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(3.),
                    inset: false,
                }])
            })
            .when(c.dropped, |el| el.opacity(0.55))
            .when(focused, |el| el.child(self.scroll_here()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.at.comment = Some(ix);
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        a.text(div(), &a.base.text_style.meta)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(name),
                    )
                    .child(
                        a.text(div(), &a.base.text_style.mono_meta)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(a.base.text.secondary.0)
                            .child(format!("{}:{}", c.path, c.line)),
                    )
                    .child(
                        meta(a, label)
                            .id(("drop", ix))
                            .cursor_pointer()
                            .hover(|el| el.text_color(a.base.text.primary.0))
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.toggle_comment(ix, w, cx)),
                            ),
                    )
                    .when(focused, |el| el.child(widgets::keycap("Space", cx))),
            )
            .child(a.text(div(), &a.base.text_style.body).child(c.body.clone()))
            .when(quoted && !c.excerpt.is_empty(), |el| {
                el.child(excerpt(c, a))
            })
            .into_any_element()
    }

    /// The review's session, live.
    fn render_session(&self, a: &Appearance, cx: &App) -> (String, AnyElement) {
        let body = match &self.terminal {
            Some(t) => div().flex_1().min_h_0().child(t.clone()).into_any_element(),
            None => empty(IconName::SquareTerminal, "Starting the session.", a, cx),
        };
        (format!("review {}", self.id), body)
    }

    /// The chunks, the whole diff and the review's session: one at a time.
    fn render_tabs(&self, pr: &PrView, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let drafting = self.prs().iter().any(|p| Verdict::of(p).under_way());
        let tabs = [
            (Tab::Chunks, "Chunks"),
            (Tab::Diff, "Diff"),
            (Tab::Session, "Session"),
        ];
        let tab = self.tab;
        let (aside, body) = match tab {
            Tab::Chunks => self.render_chunks(pr, a, cx),
            Tab::Diff => self.render_diff(pr, a, cx),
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
            Hint::new("J K", "Next chunk or comment"),
            Hint::new("Space", "Keep/drop"),
            Hint::new("Q", "Ask"),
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
            .on_action(cx.listener(|this, _: &NextStop, _, cx| this.walk(1, cx)))
            .on_action(cx.listener(|this, _: &PrevStop, _, cx| this.walk(-1, cx)))
            .on_action(cx.listener(|this, _: &ToggleComment, w, cx| this.toggle(w, cx)))
            .on_action(cx.listener(|this, _: &Ask, w, cx| this.ask(w, cx)))
            .on_action(cx.listener(|this, _: &ShowChunks, w, cx| this.show(Tab::Chunks, w, cx)))
            .on_action(cx.listener(|this, _: &ShowDiff, w, cx| this.show(Tab::Diff, w, cx)))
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
        root.child(self.render_card(&pr, &a, cx)).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(a.frame.layout.panel_gap))
                .when(self.prs().len() > 1, |el| el.child(self.render_prs(&a, cx)))
                .child(self.render_tabs(&pr, &a, cx)),
        )
    }
}

// ===== private =====

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Chunks,
    Diff,
    Session,
}

/// Where J and K are: a part of the focused PR, a comment in it, or a comment
/// no part shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct At {
    part: Option<usize>,
    comment: Option<usize>,
}

/// A PR's draft laid over its diff, off the main thread.
struct Read {
    /// The draft and head it is for.
    of: String,
    /// `None` until it arrives.
    got: Option<Result<Arc<Reading>, SharedString>>,
    _task: Task<()>,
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
fn empty(icon: IconName, message: &str, a: &Appearance, cx: &App) -> AnyElement {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .text_color(a.base.text.secondary.0)
        .child(widgets::tile(icon, a.base.text.secondary.0, 36., cx))
        .child(message.to_string())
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
