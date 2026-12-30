//! One review: what the focused PR changes, for you to approve or decline one
//! by one with the code a key away; on the right its card and what you send.

mod code;
mod page;
mod side;
mod stay;

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{
    AnyElement, App, BoxShadow, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    ScrollHandle, SharedString, Stateful, Task, Window, canvas, div, point, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::text::TextView;
use sha2::{Digest, Sha256};
use uplink_api::Host;
use uplink_api::core::change::Answer;
use uplink_api::core::diff::Diff;
use uplink_api::core::review::{Comment, Draft};
use uplink_api::core::time;
use uplink_ui::appearance::{self, Appearance, Surface};
use uplink_ui::stream::AgentPane;
use uplink_ui::{Hint, Screen, Span, ctx, edit, fmt, navigate, prompt, report, toast, widgets};

use super::{
    Again, Amend, Approve, ApproveRest, Ask, CloseCode, Decline, Edit, ForceAgain, Forget,
    NextChange, NextPr, NextStep, OpenOnGitHub, Pause, PrevChange, PrevPr, PrevStep, Send,
    ShowChanges, ShowSession, ToggleCode, Undo, list_route,
};
use crate::api::{self, PrView, ReviewView, Section};
use crate::reading::{At, Reading};

const PR_ROW_HEIGHT: f32 = 34.;

// ===== public types =====

pub struct ReviewScreen {
    id: String,
    review: Option<ReviewView>,
    error: Option<SharedString>,
    /// The PR on show.
    focus: String,
    /// Each PR's diff, once it was on show.
    diffs: HashMap<String, Got>,
    /// The focused PR's draft over its diff, once both are here.
    reading: Option<Reading>,
    /// The highlighted part of `reading`.
    at: usize,
    /// The part with its code on show, and how many times more of it was
    /// asked for.
    open: Option<usize>,
    more: usize,
    /// The step of the open part that is highlighted, and the lines it or a
    /// row of the card points at.
    step: Option<usize>,
    marked: BTreeSet<At>,
    /// What the next draw scrolls to.
    reveal: Rc<Cell<Option<Reveal>>>,
    scroll: ScrollHandle,
    /// Shows the session instead of the changes.
    session: bool,
    /// The review's session, attached once it is shown.
    terminal: Option<Entity<AgentPane>>,
    focus_handle: FocusHandle,
    /// What you did to the draft here that is not on disk yet, oldest first.
    saves: Arc<Mutex<VecDeque<Save>>>,
    saving: bool,
    /// S was pressed while saving.
    send_next: bool,
    /// What is on its way to GitHub or the session, and the PRs it is for.
    busy: Option<(Act, Vec<String>)>,
    /// The last one that failed and why, until the next starts.
    failed: Option<(Act, Vec<String>, SharedString)>,
    loading: Task<()>,
    _events: Task<()>,
}

type Save = Box<dyn FnOnce(&Host, &str) -> anyhow::Result<()> + std::marker::Send>;

/// A diff that was asked for: the head it is at, and it or why there is none.
struct Got {
    head: String,
    diff: Option<Result<Arc<Diff>, SharedString>>,
    _task: Task<()>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reveal {
    /// The highlighted part.
    Part,
    /// The first marked line.
    Lines,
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
            diffs: HashMap::new(),
            reading: None,
            at: 0,
            open: None,
            more: 0,
            step: None,
            marked: BTreeSet::new(),
            reveal: Rc::default(),
            scroll: ScrollHandle::new(),
            session: false,
            terminal: None,
            focus_handle: cx.focus_handle(),
            saves: Arc::default(),
            saving: false,
            send_next: false,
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

    /// Takes what is on disk, unless what you did here is not there yet: the
    /// last save reloads.
    fn apply(&mut self, review: anyhow::Result<ReviewView>, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        match review {
            Ok(r) => {
                let before = self.drafted();
                if !r.prs.iter().any(|p| p.key == self.focus) {
                    self.focus = r.prs.first().map(|p| p.key.clone()).unwrap_or_default();
                }
                self.review = Some(r);
                self.error = None;
                self.fetch(cx);
                match self.drafted() == before {
                    true => self.lay(),
                    false => self.open_pr(),
                }
            }
            Err(e) => self.error = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    /// Asks for the diff the focused PR's draft read, unless it is here.
    fn fetch(&mut self, cx: &mut Context<Self>) {
        let Some((key, head)) = self
            .focused()
            .and_then(|p| Some((p.key.clone(), p.draft.as_ref()?.head.clone())))
        else {
            return;
        };
        let have = self.diffs.get(&key);
        if have.is_some_and(|g| g.head == head && !matches!(g.diff, Some(Err(_)))) {
            return;
        }
        let (k, back) = (key.clone(), key.clone());
        let task = ctx::load(
            cx,
            move |host, ws| api::diff(host, ws, &k),
            move |this, diff, cx| this.arrived(&back, diff, cx),
        );
        let got = Got {
            head,
            diff: None,
            _task: task,
        };
        self.diffs.insert(key, got);
    }

    fn arrived(&mut self, key: &str, diff: anyhow::Result<Diff>, cx: &mut Context<Self>) {
        if let Some(got) = self.diffs.get_mut(key) {
            got.diff = Some(match diff {
                Ok(diff) => Ok(Arc::new(diff)),
                Err(e) => Err(format!("{e:#}").into()),
            });
        }
        if key == self.focus {
            self.open_pr();
            cx.notify();
        }
    }

    /// Lays the focused PR's draft over its diff.
    fn lay(&mut self) {
        let diff = self.diffs.get(&self.focus).and_then(|g| g.diff.as_ref());
        let draft = self.focused().and_then(|p| p.draft.as_ref());
        self.reading = match (draft, diff) {
            (Some(draft), Some(Ok(diff))) => Some(Reading::new(draft, diff.clone())),
            _ => None,
        };
        let last = self.parts().saturating_sub(1);
        self.at = self.at.min(last);
        self.open = self.open.filter(|i| *i <= last);
    }

    /// Lays out a PR or draft not seen yet, at its first change with no
    /// answer.
    fn open_pr(&mut self) {
        self.close();
        self.at = 0;
        self.lay();
        self.at = (0..self.parts()).find(|i| self.unanswered(*i)).unwrap_or(0);
        self.reveal.set(Some(Reveal::Part));
    }

    fn close(&mut self) {
        self.open = None;
        self.more = 0;
        self.step = None;
        self.marked.clear();
    }

    fn prs(&self) -> &[PrView] {
        self.review.as_ref().map_or(&[], |r| &r.prs)
    }

    fn focused(&self) -> Option<&PrView> {
        self.prs().iter().find(|p| p.key == self.focus)
    }

    fn draft(&self) -> Option<&Draft> {
        self.focused()?.draft.as_ref()
    }

    fn draft_mut(&mut self) -> Option<&mut Draft> {
        let prs = &mut self.review.as_mut()?.prs;
        prs.iter_mut().find(|p| p.key == self.focus)?.draft.as_mut()
    }

    /// Which draft is on show.
    fn drafted(&self) -> Option<(String, String)> {
        Some((self.focus.clone(), self.draft()?.at.clone()))
    }

    fn parts(&self) -> usize {
        self.reading.as_ref().map_or(0, |r| r.parts.len())
    }

    /// The change that part `i` is, by its index in the draft.
    fn change(&self, i: usize) -> Option<usize> {
        self.reading.as_ref()?.parts.get(i)?.change
    }

    fn unanswered(&self, i: usize) -> bool {
        let answer = |ix: usize| self.draft()?.changes.get(ix)?.answer;
        self.change(i).is_some_and(|ix| answer(ix).is_none())
    }

    /// The parts with no answer that the agent has no note on.
    fn unflagged(&self) -> Vec<usize> {
        let noted = |i: usize| {
            let part = self.reading.as_ref().and_then(|r| r.parts.get(i));
            part.is_some_and(|p| !p.notes.is_empty())
        };
        (0..self.parts())
            .filter(|&i| self.unanswered(i) && !noted(i))
            .collect()
    }

    /// Your answers still go somewhere: the draft is not sent, nor on its way.
    fn answerable(&self) -> bool {
        let waits = |p: &PrView| p.section() == Section::Draft;
        self.focused().is_some_and(waits) && self.doing(&self.focus).is_none()
    }

    /// What is under way for PR `key`.
    fn doing(&self, key: &str) -> Option<Act> {
        let (act, keys) = self.busy.as_ref()?;
        keys.iter().any(|k| k == key).then_some(*act)
    }

    fn go(&mut self, i: usize, cx: &mut Context<Self>) {
        self.at = i;
        self.reveal.set(Some(Reveal::Part));
        cx.notify();
    }

    fn walk(&mut self, delta: isize, cx: &mut Context<Self>) {
        let last = self.parts().saturating_sub(1);
        self.go(self.at.saturating_add_signed(delta).min(last), cx);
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
        self.focus = key;
        self.fetch(cx);
        self.open_pr();
        cx.notify();
    }

    fn toggle_code(&mut self, cx: &mut Context<Self>) {
        let open = self.open == Some(self.at);
        self.close();
        self.open = (!open).then_some(self.at);
        self.reveal.set(Some(Reveal::Part));
        cx.notify();
    }

    fn close_code(&mut self, cx: &mut Context<Self>) {
        self.close();
        self.reveal.set(Some(Reveal::Part));
        cx.notify();
    }

    fn show_more(&mut self, cx: &mut Context<Self>) {
        self.more += 1;
        cx.notify();
    }

    /// Opens part `i` with `lines` marked and in sight.
    fn mark(&mut self, i: usize, lines: BTreeSet<At>, cx: &mut Context<Self>) {
        if self.open != Some(i) {
            self.close();
        }
        self.at = i;
        self.open = Some(i);
        let part = self.reading.as_ref().and_then(|r| r.parts.get(i));
        if let (Some(part), Some(first)) = (part, lines.first()) {
            self.more = self.more.max(part.more_for(*first));
        }
        self.marked = lines;
        self.reveal.set(Some(Reveal::Lines));
        cx.notify();
    }

    /// Shows the lines `ats` name in the part that holds them.
    fn show_lines(&mut self, ats: &[String], cx: &mut Context<Self>) {
        let Some(reading) = &self.reading else { return };
        let lines = reading.named(ats);
        if let Some(i) = reading.holding(&lines) {
            self.step = None;
            self.mark(i, lines, cx);
        }
    }

    /// Shows the lines of step `n` of part `i`; a second time, no step's.
    fn show_step(&mut self, i: usize, n: usize, cx: &mut Context<Self>) {
        if self.open == Some(i) && self.step == Some(n) {
            self.step = None;
            self.marked.clear();
            return cx.notify();
        }
        let steps = |ix: usize| Some(&self.draft()?.changes.get(ix)?.steps);
        let Some(step) = self.change(i).and_then(steps).and_then(|s| s.get(n)) else {
            return;
        };
        let Some(reading) = &self.reading else { return };
        let lines = reading.named(&step.at);
        self.mark(i, lines, cx);
        self.step = Some(n);
    }

    fn walk_steps(&mut self, delta: isize, cx: &mut Context<Self>) {
        let steps = |ix: usize| Some(self.draft()?.changes.get(ix)?.steps.len());
        let n = self.change(self.at).and_then(steps).unwrap_or(0);
        let to = match self.step.filter(|_| self.open == Some(self.at)) {
            Some(at) => at.checked_add_signed(delta).filter(|to| *to < n),
            None if delta > 0 => (n > 0).then_some(0),
            None => n.checked_sub(1),
        };
        if let Some(to) = to {
            self.show_step(self.at, to, cx);
        }
    }

    /// Answers `parts` here at once, saves it, and moves to the next change
    /// with no answer.
    fn answer(
        &mut self,
        parts: Vec<usize>,
        answer: Option<Answer>,
        why: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ixs: Vec<usize> = parts.iter().filter_map(|i| self.change(*i)).collect();
        let diff = self.reading.as_ref().map(|r| r.diff.clone());
        let (Some(diff), true) = (diff, self.answerable() && !ixs.is_empty()) else {
            return;
        };
        if let Some(draft) = self.draft_mut() {
            for ix in &ixs {
                draft.answer(*ix, answer, why, &diff);
            }
        }
        self.lay();
        if answer.is_some() {
            self.close();
            let n = self.parts();
            let after = (1..=n).map(|d| (self.at + d) % n);
            self.at = after
                .into_iter()
                .find(|i| self.unanswered(*i))
                .unwrap_or(self.at);
        } else if let Some(i) = parts.first() {
            self.at = *i;
        }
        self.reveal.set(Some(Reveal::Part));
        let (key, why) = (self.focus.clone(), why.to_string());
        self.save(
            move |host, ws| api::answer(host, ws, &key, &ixs, answer, &why),
            window,
            cx,
        );
    }

    /// Why part `part` is declined: the comment that says it.
    fn why(&self, part: &crate::reading::Part, draft: &Draft) -> Option<String> {
        let note = part.notes.first().and_then(|&i| draft.comments.get(i));
        let yours = || {
            let mut all = draft.comments.iter();
            all.find(|c| c.declines.is_some() && c.declines == part.change)
        };
        note.or_else(yours).map(|c| c.body.clone())
    }

    /// Asks why, starting from the agent's note, and declines part `i`.
    fn decline(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let part = self.reading.as_ref().and_then(|r| r.parts.get(i)).cloned();
        let (Some(part), Some(draft), true) = (part, self.draft(), self.answerable()) else {
            return;
        };
        let Some(change) = part.change.and_then(|ix| draft.changes.get(ix)) else {
            return;
        };
        let title = format!("Decline: {}", change.title);
        let text = self.why(&part, draft).unwrap_or_default();
        let (of, this) = (self.drafted(), cx.entity().downgrade());
        edit(
            title,
            text,
            move |why, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.drafted() == of {
                        this.answer(vec![i], Some(Answer::Declined), &why, window, cx);
                    }
                });
            },
            window,
            cx,
        );
    }

    /// Approves every change the agent has no note on; the PR itself when it
    /// was sent back before, or has no changes to answer.
    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answers = self.draft().is_some_and(|d| !d.changes.is_empty());
        if answers && self.answerable() {
            let rest = self.unflagged();
            return match rest.is_empty() {
                true => toast("Every change left has a note: answer it", window, cx),
                false => self.answer(rest, Some(Answer::Approved), "", window, cx),
            };
        }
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

    /// Flips the comment `ix` here at once, then saves it.
    fn toggle(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.draft_mut().and_then(|d| d.comments.get_mut(ix)) else {
            return;
        };
        c.dropped = !c.dropped;
        let key = self.focus.clone();
        self.save(move |host, ws| api::toggle(host, ws, &key, ix), window, cx);
    }

    /// Does `work` after the saves before it, off the main thread. They go on
    /// when this screen is left.
    fn save(
        &mut self,
        work: impl FnOnce(&Host, &str) -> anyhow::Result<()> + std::marker::Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Ok(mut saves) = self.saves.lock() {
            saves.push_back(Box::new(work));
        }
        if !self.saving {
            self.save_all(window, cx);
        }
        cx.notify();
    }

    fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saving = true;
        let (host, ws, saves) = (ctx::host(cx), ctx::workspace(cx), self.saves.clone());
        cx.spawn_in(window, async move |this, cx| {
            let out = cx
                .background_executor()
                .spawn(async move {
                    let next = || saves.lock().ok().and_then(|mut s| s.pop_front());
                    while let Some(work) = next() {
                        work(&host, &ws)?;
                    }
                    anyhow::Ok(())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let left = this.saves.lock().is_ok_and(|mut s| {
                    if out.is_err() {
                        s.clear();
                    }
                    !s.is_empty()
                });
                if left {
                    return this.save_all(window, cx);
                }
                this.saving = false;
                let send = std::mem::take(&mut this.send_next) && out.is_ok();
                if let Err(e) = out {
                    report(Err(e), window, cx);
                }
                if send {
                    this.send(window, cx);
                }
                this.reload(cx);
            });
        })
        .detach();
    }

    /// Sends what your answers come to; the next change with no answer while
    /// they come to nothing.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            self.send_next = true;
            return;
        }
        let Some(draft) = self.draft() else { return };
        if draft.verdict().is_none() {
            let next = (0..self.parts()).find(|i| self.unanswered(*i));
            return self.go(next.unwrap_or(self.at), cx);
        }
        let key = self.focus.clone();
        self.run(
            Act::Send,
            vec![key.clone()],
            move |host, ws| {
                let said = match api::send(host, ws, &key)? {
                    "APPROVE" => "Approved",
                    "REQUEST_CHANGES" => "Changes requested on",
                    _ => "Review sent on",
                };
                Ok(format!("{said} {}", api::short(&key)))
            },
            window,
            cx,
        );
    }

    /// Shows the session or the changes. The session is attached the first
    /// time, and started off the main thread if it is down.
    fn show(&mut self, session: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.session = session;
        if session && self.terminal.is_none() {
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
                                if this.session {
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
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    /// Asks the session about the highlighted change, and shows the session,
    /// where the answer comes.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = |ix: usize| Some(self.draft()?.changes.get(ix)?.title.clone());
        let title = self.change(self.at).and_then(title);
        let about = match &title {
            Some(t) => format!("the change “{t}” of {}", self.focus),
            None => self.focus.clone(),
        };
        let what = title.unwrap_or_else(|| api::short(&self.focus).to_string());
        let id = self.id.clone();
        let this = cx.entity().downgrade();
        prompt(
            format!("Ask about: {what}"),
            "What do you want to know?",
            move |question, window, cx| {
                let text = format!(
                    "A question about {about}: {question}\n\nAnswer here, in a few plain lines. Change the draft only if I ask for it."
                );
                let (id, this) = (id.clone(), this.clone());
                ctx::act(
                    window,
                    cx,
                    move |host, ws| api::tell(host, ws, &id, &text),
                    move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.show(true, window, cx));
                    },
                );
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
        self.run(
            Act::Again,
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

    /// Does `work` for the PRs `keys` off the main thread, showing `act`
    /// under way until it ends; then toasts what `work` says it did, or keeps
    /// why it failed.
    fn run(
        &mut self,
        act: Act,
        keys: Vec<String>,
        work: impl FnOnce(&Host, &str) -> anyhow::Result<String> + std::marker::Send + 'static,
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

    /// The review body that goes with a request for changes.
    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(draft), true) = (self.draft(), self.answerable()) else {
            return;
        };
        let (key, of) = (self.focus.clone(), self.drafted());
        let this = cx.entity().downgrade();
        edit(
            format!("Review body of {}", api::short(&key)),
            draft.summary.clone(),
            move |text, window, cx| {
                let key = key.clone();
                let _ = this.update(cx, |this, cx| {
                    if this.drafted() != of {
                        return;
                    }
                    if let Some(d) = this.draft_mut() {
                        d.summary = text.clone();
                    }
                    this.save(
                        move |host, ws| api::edit_summary(host, ws, &key, &text),
                        window,
                        cx,
                    );
                });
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

    /// The highlighted change's first line on GitHub, else the focused PR.
    fn open_on_github(&mut self, cx: &mut Context<Self>) {
        let Some(pr) = self.focused() else { return };
        let change = self.change(self.at);
        let spot = change
            .and_then(|ix| self.draft()?.changes.get(ix))
            .zip(self.reading.as_ref())
            .and_then(|(c, r)| c.spot(&r.diff));
        let url = match spot {
            Some(s) => {
                let side = if s.old { "L" } else { "R" };
                format!("{}/files#diff-{}{side}{}", pr.url, hex(&s.path), s.line)
            }
            None => pr.url.clone(),
        };
        cx.open_url(&url);
    }

    /// A row per PR, when the review has several.
    fn render_prs(&self, a: &Appearance, cx: &mut Context<Self>) -> Option<Div> {
        let s = &a.base.status;
        let types = &a.base.text_style;
        let rows = self.prs().iter().enumerate().map(|(i, p)| {
            let focused = p.key == self.focus;
            let stands = Stands::of(p);
            let (icon, color, state) = stands.look(a);
            let doing = self.doing(&p.key);
            let under_way = doing.is_some() || stands.under_way();
            let state = match (doing, p.draft.as_ref().map(|d| &d.changes)) {
                (Some(act), _) => format!("{}…", act.doing()),
                (None, Some(c)) if stands == Stands::Draft && !c.is_empty() => {
                    let done = c.iter().filter(|c| c.answer.is_some()).count();
                    format!("{done} of {} answered", c.len())
                }
                _ => state.to_string(),
            };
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
                .child(match under_way {
                    true => widgets::spinner_tile(("pr-spinner", i), s.working.color.0, 22., cx),
                    false => widgets::tile(icon, color, 22., cx),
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
                .child(
                    a.text(div(), &types.meta)
                        .flex_shrink_0()
                        .text_color(match under_way {
                            true => s.working.color.0,
                            false => a.base.text.secondary.0,
                        })
                        .child(state),
                )
        });
        let rows: Vec<_> = rows.collect();
        (rows.len() > 1).then(|| {
            widgets::panel(Surface::Card, cx)
                .flex_shrink_0()
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(rows)
        })
    }

    /// The review's session, live.
    fn render_session(&self, a: &Appearance, cx: &App) -> AnyElement {
        let body = match &self.terminal {
            Some(t) => div().flex_1().min_h_0().child(t.clone()).into_any_element(),
            None => empty(IconName::SquareTerminal, "Starting the session.", a, cx),
        };
        widgets::panel(Surface::Card, cx)
            .flex_1()
            .min_h_0()
            .p(px(14.))
            .flex()
            .flex_col()
            .child(body)
            .into_any_element()
    }
}

impl Screen for ReviewScreen {
    fn title(&self, _: &App) -> SharedString {
        match self.prs().len() {
            0 => self.id.clone().into(),
            _ => self.focused().map_or("", |p| &p.title).to_string().into(),
        }
    }

    fn subtitle(&self, _: &App) -> Vec<Span> {
        let mut out = vec![Span::mono(self.id.clone())];
        let author = self.focused().map_or("", |p| p.author.as_str());
        if !author.is_empty() {
            out.push(Span::text(format!("· by {author}")));
        }
        if let n @ 2.. = self.prs().len() {
            out.push(Span::text(format!("· {n} PRs")));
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
        if self.focused().is_none() {
            return Vec::new();
        }
        let mut out = vec![
            Hint::new("J K", "Move"),
            Hint::new("A", "Approve"),
            Hint::new("D", "Decline"),
            Hint::new("⏎", "Code"),
            Hint::new("S", "Send"),
            Hint::new("U", "Undo"),
            Hint::new("← →", "Steps"),
        ];
        if self.prs().len() > 1 {
            out.push(Hint::new("[ ]", "PRs"));
        }
        out.extend([
            Hint::new("E", "Edit body"),
            Hint::new("M", "Amend"),
            Hint::new("R", "Again"),
            Hint::new("X", "Stop watching"),
            Hint::new("P", "Pause re-review"),
        ]);
        out
    }
}

impl Focusable for ReviewScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.terminal {
            Some(t) if self.session => t.read(cx).focus_handle(cx),
            _ => self.focus_handle.clone(),
        }
    }
}

impl Render for ReviewScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let approved = Some(Answer::Approved);
        let root = div()
            .key_context("Review")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .gap(px(a.frame.layout.panel_gap))
            .on_action(cx.listener(|this, _: &Send, w, cx| this.send(w, cx)))
            .on_action(cx.listener(move |this, _: &Approve, w, cx| {
                this.answer(vec![this.at], approved, "", w, cx)
            }))
            .on_action(
                cx.listener(|this, _: &Undo, w, cx| this.answer(vec![this.at], None, "", w, cx)),
            )
            .on_action(cx.listener(|this, _: &Decline, w, cx| this.decline(this.at, w, cx)))
            .on_action(cx.listener(|this, _: &ApproveRest, w, cx| this.approve(w, cx)))
            .on_action(cx.listener(|this, _: &ToggleCode, _, cx| this.toggle_code(cx)))
            .on_action(cx.listener(|this, _: &CloseCode, _, cx| this.close_code(cx)))
            .on_action(cx.listener(|this, _: &NextStep, _, cx| this.walk_steps(1, cx)))
            .on_action(cx.listener(|this, _: &PrevStep, _, cx| this.walk_steps(-1, cx)))
            .on_action(cx.listener(|this, _: &Ask, w, cx| this.ask(w, cx)))
            .on_action(cx.listener(|this, _: &Amend, w, cx| this.amend(w, cx)))
            .on_action(cx.listener(|this, _: &Edit, w, cx| this.edit(w, cx)))
            .on_action(cx.listener(|this, _: &Again, w, cx| this.again(false, w, cx)))
            .on_action(cx.listener(|this, _: &ForceAgain, w, cx| this.again(true, w, cx)))
            .on_action(cx.listener(|this, _: &Forget, w, cx| this.forget(w, cx)))
            .on_action(cx.listener(|this, _: &Pause, w, cx| this.pause(w, cx)))
            .on_action(cx.listener(|this, _: &OpenOnGitHub, _, cx| this.open_on_github(cx)))
            .on_action(cx.listener(|this, _: &NextChange, _, cx| this.walk(1, cx)))
            .on_action(cx.listener(|this, _: &PrevChange, _, cx| this.walk(-1, cx)))
            .on_action(cx.listener(|this, _: &ShowChanges, w, cx| this.show(false, w, cx)))
            .on_action(cx.listener(|this, _: &ShowSession, w, cx| this.show(true, w, cx)))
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
        let body = match self.session {
            true => self.render_session(&a, cx),
            false => self.render_page(&pr, &a, cx),
        };
        root.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(a.frame.layout.panel_gap))
                .children(self.render_prs(&a, cx))
                .child(body),
        )
        .child(self.render_side(&pr, &a, cx))
    }
}

// ===== private =====

/// Where a PR stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stands {
    Reviewing,
    /// A draft to replace the one on show was asked for.
    Redrafting,
    /// Waiting for your answers.
    Draft,
    Submitted,
}

impl Stands {
    fn of(pr: &PrView) -> Self {
        match pr.section() {
            Section::Reviewing => Self::Reviewing,
            _ if pr.redraft().is_some() => Self::Redrafting,
            Section::Submitted => Self::Submitted,
            Section::Draft => Self::Draft,
        }
    }

    fn look(self, a: &Appearance) -> (IconName, gpui::Hsla, &'static str) {
        let s = &a.base.status;
        match self {
            Self::Reviewing => (IconName::LoaderCircle, s.working.color.0, "Reviewing"),
            Self::Redrafting => (IconName::LoaderCircle, s.working.color.0, "Redrafting"),
            Self::Draft => (IconName::CircleAlert, s.warn.color.0, "Waiting for you"),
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
    Send,
    Approve,
    Amend,
    Again,
}

impl Act {
    fn name(self) -> &'static str {
        match self {
            Self::Send => "Send",
            Self::Approve => "Approve",
            Self::Amend => "Amend",
            Self::Again => "Review again",
        }
    }

    /// While it is under way; the PR's name follows.
    fn doing(self) -> &'static str {
        match self {
            Self::Send => "Sending",
            Self::Approve => "Approving",
            Self::Amend => "Amending",
            Self::Again => "Asking to review",
        }
    }
}

/// `Approving feed#864…`.
fn under_way(act: Act, keys: &[String]) -> String {
    let names: Vec<&str> = keys.iter().map(|k| api::short(k)).collect();
    format!("{} {}…", act.doing(), names.join(", "))
}

/// `asked 4m ago`, for a PR whose draft is being replaced.
fn asked(p: &PrView) -> String {
    match p.redraft().and_then(time::from_rfc3339).map(fmt::ago) {
        Some(ago) if ago != "now" => format!("asked {ago} ago"),
        _ => "asked just now".into(),
    }
}

fn checks(checks: Option<&str>, a: &Appearance) -> (String, gpui::Hsla) {
    let s = &a.base.status;
    match checks {
        Some("passing") => ("checks pass".into(), s.ok.color.0),
        Some("failing") => ("checks fail".into(), s.danger.color.0),
        Some(other) => (format!("checks {other}"), s.working.color.0),
        None => ("no checks".into(), a.base.text.secondary.0),
    }
}

/// A boxed block: a note, a review body.
fn inset(a: &Appearance) -> Div {
    div()
        .flex_shrink_0()
        .py(px(10.))
        .px(px(14.))
        .flex()
        .flex_col()
        .gap(px(6.))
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

/// Nothing to show yet.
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

/// GitHub anchors a file in a PR's diff by the SHA-256 of its path.
fn hex(path: &str) -> String {
    Sha256::digest(path.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
