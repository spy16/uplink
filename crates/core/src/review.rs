//! Reviews: PRs you hand over together, read by one agent session that drafts
//! a review of each for you to submit.
//!
//! ```text
//! <root>/review.md                    your instructions to the reviewer
//! <root>/review-card.md               the rows of every PR's card: see [`crate::card`]
//! <root>/.uplink/reviews/<id>.json    the review: your note, its PRs, each one's round and draft
//! ```
//!
//! The session is a tmux session with no unit behind it, like control's. The
//! agent hands each draft back with `uplink review draft`, read by [`parse`].
//! What you submitted is GitHub's to say ([`crate::github::Pr::mine`]), so
//! the review never tracks it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::agent::{Agent, Hooks};
use crate::card::{self, Fact, Slot};
use crate::change::{self, Answer, Change, Spot};
use crate::diff::Diff;
use crate::github::{Key, Pr};
use crate::session::{self, Launch, Space};
use crate::{Error, Result, store, time};

// ===== constants =====

pub const RULES: &str = "review.md";
const RULES_BODY: &str = include_str!("../assets/workspace/review.md");
/// Under the workspace's `.uplink/`.
pub const DIR: &str = "reviews";
/// What holds whatever `review.md` says: the agent publishes nothing, and its
/// drafts are ones GitHub accepts.
const CONTRACT: &str = include_str!("../assets/reviewer.md");
const KINDS: &[&str] = &[
    "feature",
    "fix",
    "performance",
    "security",
    "refactor",
    "config",
    "docs",
    "test",
    "chore",
];
const SEVERITIES: &[&str] = &["blocking", "nit"];
const MERGES: &[&str] = &["blind", "skim", "careful"];
/// Why an auto review's last round waits for you.
const LAST_ROUND: &str = "the last round: re-reviews stop here";
/// Why every auto review waits for you while `review.md` names no case to post.
const NO_RAISE: &str = "review.md has no Raise section, so every draft waits for you";
/// The review's body once you overrule the agent: what it wrote may speak of
/// what you dropped.
const OVERRULED: &str = "Changes requested: see the comments on the lines.";
/// How long after your review new commits earn a re-review with threads still
/// open.
pub const PUSH_WAIT_MS: i64 = 12 * 60 * 60 * 1000;

// ===== public types =====

/// PRs reviewed together by one session. Its file existing is what "under
/// review" means.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Review {
    /// Also the session's name, so it holds no `~`, `.` or `:`.
    pub id: String,
    /// What you said when you handed the PRs over.
    pub note: String,
    /// The conversation, so a restart resumes it.
    pub session: String,
    /// In the order you gave them.
    pub prs: Vec<PrReview>,
    /// Picked up by the review loop: its drafts post on their own unless
    /// they are raised to you.
    pub auto: bool,
    /// No re-review is asked on its own; R still asks one.
    pub paused: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PrReview {
    pub key: Key,
    /// 1 for the first review, one more per re-review.
    pub round: u32,
    pub draft: Option<Draft>,
    /// The head and resolved threads a re-review was asked at, so it is asked
    /// once per state.
    pub asked: Option<String>,
    /// Threads resolved when you last submitted.
    pub resolved: Option<u32>,
}

/// Where a PR you reviewed stands for its next round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Not submitted, approved, or nothing new since your review.
    Quiet,
    /// The author moved but threads are open; with a push, the re-review is
    /// due at this time anyway, in ms.
    Open { due_ms: Option<i64> },
    /// A re-review is due.
    Due,
    /// A re-review was asked in this state.
    Asked,
    /// The author moved, but the rounds are spent.
    Capped,
}

/// The agent's draft, pinned to the head it read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub head: String,
    /// When it was handed over, RFC 3339.
    pub at: String,
    /// What kind of change the PR is: `feature`, `fix`, `performance`…
    pub kinds: Vec<String>,
    /// What the PR changes and how, for you: GitHub markdown.
    pub overview: String,
    /// The review's body as it will be published.
    pub summary: String,
    /// The PR cannot merge as it is, whatever its comments say.
    pub fails: bool,
    /// How much reading merging it takes: `blind`, `skim` or `careful`.
    pub merge: String,
    /// Why, in one line.
    pub merge_why: String,
    /// What the PR does, for you to decide on one by one; none in a draft
    /// from before there were changes.
    pub changes: Vec<Change>,
    /// What the changed lines in none of them are.
    pub rest: String,
    /// The card's rows.
    pub facts: Vec<Fact>,
    pub comments: Vec<Comment>,
    /// What the person must decide, in one line, when the agent cannot.
    pub ask: Option<String>,
    /// When a draft to replace this one was asked for, RFC 3339; the agent
    /// never sets it.
    pub redraft: Option<String>,
    /// When GitHub took it, RFC 3339; the agent never sets it.
    pub submitted: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub path: String,
    /// In the new file, unless `old`.
    pub line: u32,
    /// The line is one the PR removes, by its old number.
    pub old: bool,
    /// `blocking` · `nit`.
    pub severity: String,
    pub body: String,
    pub excerpt_from: u32,
    pub excerpt: Vec<String>,
    /// You left it out of the review; the agent never sets it.
    pub dropped: bool,
    /// Yours, made by declining this change; the agent never sets it.
    pub declines: Option<usize>,
}

// ===== public API =====

/// Writes the starter instructions unless the person has some.
pub fn ensure_rules(root: &Path) -> Result<()> {
    if root.join(RULES).exists() {
        return Ok(());
    }
    store::write(&root.join(RULES), RULES_BODY)
}

pub fn read(internal: &Path, id: &str) -> Option<Review> {
    let text = store::read(&path(internal, id)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write(internal: &Path, review: &Review) -> Result<()> {
    let body = serde_json::to_string_pretty(review).map_err(|e| Error::Invalid {
        what: "review".into(),
        value: e.to_string(),
    })?;
    store::write(&path(internal, &review.id), &body)
}

pub fn delete(internal: &Path, id: &str) {
    let _ = std::fs::remove_file(path(internal, id));
}

/// Every review, in id order.
pub fn list(internal: &Path) -> Vec<Review> {
    let Ok(entries) = std::fs::read_dir(internal.join(DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<Review> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| store::read(&e.path()).ok())
        .filter_map(|t| serde_json::from_str::<Review>(&t).ok())
        .filter(|r| !r.id.is_empty())
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// An id no review has: `web-934` for `acme/web#934`, then `web-934-2`…
pub fn new_id(internal: &Path, key: &str) -> String {
    let base: String = key
        .split_once('/')
        .map_or(key, |(_, rest)| rest)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    (1..)
        .map(|n| match n {
            1 => base.clone(),
            n => format!("{base}-{n}"),
        })
        .find(|id| !path(internal, id).exists())
        .unwrap_or(base)
}

/// The tmux session. `~` cannot appear in a slug, so no unit can take it, and
/// it sits outside the `uplink-` prefix that lists units' sessions.
pub fn session(space: &Space, id: &str) -> String {
    match space.name.as_str() {
        "" => format!("uplink~review~{id}"),
        s => format!("uplink~{s}~review~{id}"),
    }
}

/// The review a tmux session named by [`session`] belongs to.
pub fn id_of<'a>(space: &Space, session: &'a str) -> Option<&'a str> {
    session.strip_prefix(&self::session(space, ""))
}

pub fn live(space: &Space, id: &str) -> bool {
    session::alive_at(&session(space, id))
}

/// Where `pr` stands for a re-review. One is due once, since your last
/// review, the author pushed, resolved more threads or answered yours, and
/// either no thread is open, every open thread you started is answered, or a
/// push is [`PUSH_WAIT_MS`] past your review. Never after you
/// approved, never past `max_rounds`, never twice in one state.
pub fn next(pr_review: &PrReview, pr: &Pr, max_rounds: u32, now_ms: i64) -> Next {
    let (Some(draft), Some(mine)) = (&pr_review.draft, &pr.mine) else {
        return Next::Quiet;
    };
    let pushed = mine.commit != pr.head && draft.head != pr.head;
    let resolved = pr_review.resolved.is_some_and(|n| pr.resolved > n);
    let reviewed = Some(mine.at.as_str())
        .filter(|at| !at.is_empty())
        .or(draft.submitted.as_deref())
        .and_then(time::from_rfc3339);
    let replied = pr
        .answered
        .as_deref()
        .and_then(time::from_rfc3339)
        .zip(reviewed)
        .is_some_and(|(answered, reviewed)| answered > reviewed);
    if mine.state == "APPROVED" || pr.head.is_empty() || !(pushed || resolved || replied) {
        return Next::Quiet;
    }
    if pr_review.asked.as_deref() == Some(state(pr).as_str()) {
        return Next::Asked;
    }
    if pr_review.round >= max_rounds {
        return Next::Capped;
    }
    let due_ms = reviewed.filter(|_| pushed).map(|at| at + PUSH_WAIT_MS);
    match due_ms {
        _ if pr.unresolved == 0 || (replied && pr.waiting == 0) => Next::Due,
        Some(due) if now_ms >= due => Next::Due,
        _ => Next::Open { due_ms },
    }
}

/// An auto review's draft is raised unless `rules` (`review.md`) has a
/// heading starting `Raise`.
pub fn take(mut draft: Draft, auto: bool, rules: &str) -> Draft {
    if auto && draft.ask.is_none() && !has_raise(rules) {
        draft.ask = Some(NO_RAISE.to_string());
    }
    draft
}

/// What a round asked of `pr` is recorded as in [`PrReview::asked`].
pub fn state(pr: &Pr) -> String {
    match &pr.answered {
        Some(at) => format!("{}:{}:{at}", pr.head, pr.resolved),
        None => format!("{}:{}", pr.head, pr.resolved),
    }
}

/// What a re-review of `key` is asked with: the author pushed past `since`
/// to `head`, or resolved threads at it; `open` threads are still open.
pub fn again(key: &str, since: &str, head: &str, open: u32) -> String {
    match (since == head, open) {
        (true, _) => format!(
            "Re-review {key}: no new commits since {since}, but the author resolved or answered threads. Read their replies first."
        ),
        (false, 0) => format!("Re-review {key}: new commits since {since}, and no thread is open."),
        (false, n) => {
            format!("Re-review {key}: new commits since {since}; {n} threads are still open.")
        }
    }
}

/// Starts the review's session if it is down, resuming its conversation.
/// `prompt` is its next input; a new conversation gets the opening first.
/// True when it started it.
pub fn start(
    root: &Path,
    space: &Space,
    agent: &dyn Agent,
    review: &Review,
    prompt: Option<&str>,
) -> Result<bool> {
    let name = session(space, &review.id);
    if session::alive_at(&name) {
        return Ok(false);
    }
    ensure_rules(root)?;
    card::ensure(root)?;
    let instructions = format!(
        "{CONTRACT}\n{}\nThe person's instructions follow.\n\n{}",
        format(&card::slots(root)),
        store::read(&root.join(RULES))?
    );
    let resume = agent.exists(space, root, &review.session);
    let opening = match prompt {
        _ if resume => prompt.map(str::to_string),
        Some(p) => Some(format!("{}\n\n{p}", opening(review))),
        None => Some(opening(review)),
    };
    let launch = Launch {
        session: &name,
        dir: root,
        env: &space.env,
        id: Some(&review.session),
        resume,
        hooks: Hooks::Review(&review.id),
        extra: None,
        instructions: Some(&instructions),
        prompt: opening.as_deref(),
    };
    session::spawn_at(root, &launch, agent).map_err(|detail| Error::Session {
        slug: review.id.clone(),
        detail,
    })
}

/// Types `text` at the review's session, starting it if it is down.
pub fn tell(
    root: &Path,
    space: &Space,
    agent: &dyn Agent,
    review: &Review,
    text: &str,
) -> Result<()> {
    let name = session(space, &review.id);
    if session::alive_at(&name) {
        return session::send_to(&name, text).map_err(|detail| Error::Session {
            slug: review.id.clone(),
            detail,
        });
    }
    start(root, space, agent, review, Some(text)).map(|_| ())
}

pub fn attach_argv(space: &Space, id: &str) -> Vec<String> {
    session::attach_argv_at(&session(space, id))
}

pub fn kill(space: &Space, id: &str) {
    session::kill_at(&session(space, id));
}

/// A draft as the agent hands it over, held to what GitHub and the app need;
/// its card to `slots`.
pub fn parse(text: &str, slots: &[Slot]) -> Result<Draft> {
    let mut draft: Draft =
        serde_json::from_str(text).map_err(|e| Error::BadDraft(e.to_string()))?;
    let bad = |why: String| Err(Error::BadDraft(why));
    if draft.head.trim().is_empty() {
        return bad("`head` is empty".into());
    }
    if draft.summary.trim().is_empty() {
        return bad("`summary` is empty".into());
    }
    if draft.kinds.is_empty()
        || draft.kinds.len() > 3
        || draft.kinds.iter().any(|k| !KINDS.contains(&k.as_str()))
    {
        return bad(format!("`kinds` is 1 to 3 of {}", KINDS.join(", ")));
    }
    if !MERGES.contains(&draft.merge.as_str()) || draft.merge_why.trim().is_empty() {
        return bad(format!(
            "`merge` is one of {}, with a `merge_why`",
            MERGES.join(", ")
        ));
    }
    for (i, c) in draft.comments.iter().enumerate() {
        if c.path.is_empty() || c.line == 0 || c.body.trim().is_empty() {
            return bad(format!(
                "comment {}: needs `path`, `line` and `body`",
                i + 1
            ));
        }
        if !SEVERITIES.contains(&c.severity.as_str()) {
            return bad(format!("comment {}: `severity` is blocking or nit", i + 1));
        }
    }
    let mut wrong = change::shape(&draft.changes);
    if draft.changes.is_empty() {
        wrong.push(format!("\n{}", format(slots)));
    } else {
        wrong.extend(card::shape(&draft.facts, slots));
    }
    if !wrong.is_empty() {
        return bad(wrong.join("\n"));
    }
    for c in &mut draft.comments {
        c.dropped = false;
        c.declines = None;
    }
    for c in &mut draft.changes {
        c.answer = None;
    }
    draft.ask = draft
        .ask
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());
    draft.redraft = None;
    draft.submitted = None;
    draft.at = time::to_rfc3339(time::now_ms());
    Ok(draft)
}

/// Refuses a draft that points at lines `diff` does not have, or leaves
/// changed lines unsaid.
pub fn check(draft: &Draft, diff: &Diff) -> Result<()> {
    let comments = draft.comments.iter().enumerate();
    let lost = comments.filter(|(_, c)| !c.old && !diff.takes_comment(&c.path, c.line));
    let mut bad: Vec<String> = lost
        .map(|(i, c)| {
            let (n, path, line) = (i + 1, &c.path, c.line);
            format!("comment {n}: GitHub takes no comment on {path}:{line}, which the diff does not show")
        })
        .collect();
    bad.extend(change::check(
        &draft.changes,
        &draft.rest,
        &draft.comments,
        diff,
    ));
    bad.extend(card::check(&draft.facts, diff));
    match bad.is_empty() {
        true => Ok(()),
        false => Err(Error::BadDraft(bad.join("\n"))),
    }
}

impl Review {
    pub fn pr(&self, key: &str) -> Option<&PrReview> {
        self.prs.iter().find(|p| p.key == key)
    }

    pub fn pr_mut(&mut self, key: &str) -> Option<&mut PrReview> {
        self.prs.iter_mut().find(|p| p.key == key)
    }
}

impl PrReview {
    /// Why its draft waits for you: the agent's ask, or an auto review's last
    /// round.
    pub fn raised(&self, auto: bool, max_rounds: u32) -> Option<&str> {
        match self.draft.as_ref()?.ask.as_deref() {
            Some(ask) => Some(ask),
            None if auto && self.round >= max_rounds => Some(LAST_ROUND),
            None => None,
        }
    }

    /// What an auto review posts its draft as, or nothing when it is raised:
    /// `APPROVE` only when `approve` and nothing blocks.
    pub fn auto_event(&self, approve: bool, max_rounds: u32) -> Option<&'static str> {
        let draft = self.draft.as_ref()?;
        if self.raised(true, max_rounds).is_some() {
            return None;
        }
        Some(if draft.blocking() {
            "REQUEST_CHANGES"
        } else if approve {
            "APPROVE"
        } else {
            "COMMENT"
        })
    }
}

impl Draft {
    /// What publishing posts.
    pub fn kept(&self) -> impl Iterator<Item = &Comment> {
        self.comments.iter().filter(|c| !c.dropped)
    }

    pub fn blocking(&self) -> bool {
        self.fails || self.kept().any(Comment::blocks)
    }

    /// Takes your answer to change `ix`, or takes it back. Approving drops the
    /// agent's blocking comments there; declining keeps them, the first with
    /// `why` as its words, or makes `why` a comment of yours when there is
    /// none.
    pub fn answer(&mut self, ix: usize, answer: Option<Answer>, why: &str, diff: &Diff) {
        let Some(change) = self.changes.get(ix) else {
            return;
        };
        let spot = change.spot(diff);
        let title = change.title.clone();
        self.comments.retain(|c| c.declines != Some(ix));
        let changes = &self.changes;
        let mut notes: Vec<&mut Comment> = self
            .comments
            .iter_mut()
            .filter(|c| c.blocks() && change::owner(changes, c, diff) == Some(ix))
            .collect();
        let approved = answer == Some(Answer::Approved);
        for c in &mut notes {
            c.dropped = approved;
        }
        if approved && !notes.is_empty() {
            self.summary = OVERRULED.into();
        }
        if answer == Some(Answer::Declined) {
            match (notes.first_mut(), spot) {
                (Some(c), _) => c.body = why.into(),
                (None, Some(Spot { path, line, old })) => self.comments.push(Comment {
                    path,
                    line,
                    old,
                    severity: "blocking".into(),
                    body: why.into(),
                    declines: Some(ix),
                    ..Comment::default()
                }),
                (None, None) => self.summary += &format!("\n\n**{title}:** {why}"),
            }
        }
        self.changes[ix].answer = answer;
    }

    /// What your answers send: nothing until every change has one, unless you
    /// declined one or the PR fails. A draft with no changes sends the agent's
    /// verdict.
    pub fn verdict(&self) -> Option<&'static str> {
        let every = |a| self.changes.iter().all(|c| c.answer == Some(a));
        let declined = |c: &Change| c.answer == Some(Answer::Declined);
        if self.changes.is_empty() {
            return Some(match self.blocking() {
                true => "REQUEST_CHANGES",
                false => "COMMENT",
            });
        }
        if every(Answer::Approved) && !self.kept().any(Comment::blocks) {
            return Some("APPROVE");
        }
        let back = self.fails || self.changes.iter().any(declined) || every(Answer::Approved);
        back.then_some("REQUEST_CHANGES")
    }
}

impl Comment {
    pub fn blocks(&self) -> bool {
        self.severity == "blocking"
    }
}

// ===== private =====

/// The part of a draft you decide on, as the agent is told to write it.
fn format(slots: &[Slot]) -> String {
    format!("{}\n{}", change::FORMAT, card::brief(slots))
}

fn has_raise(rules: &str) -> bool {
    rules.lines().any(|l| {
        let h = l.trim_start_matches('#');
        h.len() < l.len() && h.trim_start().to_lowercase().starts_with("raise")
    })
}

fn path(internal: &Path, id: &str) -> PathBuf {
    internal.join(DIR).join(format!("{id}.json"))
}

/// The session's first input: what to review and how to hand it back.
fn opening(review: &Review) -> String {
    let prs: Vec<String> = review.prs.iter().map(|p| format!("- {}", p.key)).collect();
    let note = match review.note.trim() {
        "" => String::new(),
        n => format!("\n\nFrom the person:\n{n}"),
    };
    format!(
        "Review {}. Its PRs, in the order given:\n{}{note}\n\nHand over each PR's draft with `uplink review draft {} <owner/repo#n> < draft.json`.",
        review.id,
        prs.join("\n"),
        review.id
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::change::tests::change;
    use crate::diff::tests::sample;
    use crate::github::Mine;

    const MAX_ROUNDS: u32 = 4;
    const REVIEWED: i64 = 1_800_000_000_000;
    const SOON: i64 = REVIEWED + 60_000;

    fn due(r: &PrReview, pr: &Pr) -> bool {
        next(r, pr, MAX_ROUNDS, SOON) == Next::Due
    }

    fn pr(head: &str, mine: Option<(&str, &str)>, unresolved: u32) -> Pr {
        Pr {
            state: "open".into(),
            title: String::new(),
            review: None,
            url: String::new(),
            author: String::new(),
            head: head.into(),
            checks: None,
            cursor: String::new(),
            failed_head: None,
            merged: None,
            additions: 0,
            deletions: 0,
            unresolved,
            resolved: 0,
            waiting: 0,
            answered: None,
            mine: mine.map(|(state, commit)| Mine {
                state: state.into(),
                commit: commit.into(),
                at: time::to_rfc3339(REVIEWED),
            }),
        }
    }

    fn drafted(round: u32, head: Option<&str>) -> PrReview {
        PrReview {
            key: "acme/feed#1".into(),
            round,
            draft: head.map(|h| Draft {
                head: h.into(),
                ..Draft::default()
            }),
            asked: None,
            resolved: Some(0),
        }
    }

    #[test]
    fn a_re_review_waits_for_a_draft_your_review_a_push_and_resolved_threads() {
        let pushed = pr("b", Some(("COMMENTED", "a")), 0);
        assert!(!due(&drafted(1, None), &pushed), "no draft");
        let r = drafted(1, Some("a"));
        assert!(!due(&r, &pr("a", None, 0)), "not submitted");
        assert!(!due(&r, &pr("a", Some(("COMMENTED", "a")), 0)), "no push");
        assert!(
            !due(&r, &pr("b", Some(("COMMENTED", "a")), 1)),
            "a thread is open"
        );
        assert!(due(&r, &pr("b", Some(("CHANGES_REQUESTED", "a")), 0)));
        assert!(
            !due(&r, &pr("b", Some(("APPROVED", "a")), 0)),
            "you approved"
        );
    }

    #[test]
    fn an_auto_draft_is_raised_unless_review_md_says_when() {
        let draft = Draft::default();
        let raised = |rules: &str, auto| take(draft.clone(), auto, rules).ask;
        assert_eq!(
            raised("# Review\n\nRaise me often.", true).as_deref(),
            Some(NO_RAISE)
        );
        assert_eq!(raised("## Raise me only when\n- x", true), None);
        assert_eq!(raised("", false), None, "yours to submit anyway");
        let asked = Draft {
            ask: Some("x".into()),
            ..Draft::default()
        };
        assert_eq!(take(asked, true, "").ask.as_deref(), Some("x"));
    }

    #[test]
    fn resolving_threads_asks_a_round_without_a_push() {
        let mut resolved = pr("a", Some(("CHANGES_REQUESTED", "a")), 0);
        resolved.resolved = 2;
        let r = drafted(1, Some("a"));
        assert!(due(&r, &resolved));
        let mut one_open = resolved.clone();
        one_open.unresolved = 1;
        assert!(!due(&r, &one_open), "a thread is still open");
        let mut same = drafted(1, Some("a"));
        same.resolved = Some(2);
        assert!(!due(&same, &resolved), "none resolved since");
        let mut before = drafted(1, Some("a"));
        before.resolved = None;
        assert!(!due(&before, &resolved), "a submit that kept no count");
        let mut asked = drafted(1, Some("a"));
        asked.asked = Some(state(&resolved));
        assert!(!due(&asked, &resolved), "asked in this state");
        resolved.resolved = 3;
        assert!(due(&asked, &resolved), "a new state");
    }

    #[test]
    fn answering_every_thread_you_started_asks_a_round_without_a_push() {
        let r = drafted(1, Some("a"));
        let mut answered = pr("a", Some(("CHANGES_REQUESTED", "a")), 2);
        answered.answered = Some(time::to_rfc3339(SOON));
        assert!(due(&r, &answered));
        let mut one_waits = answered.clone();
        one_waits.waiting = 1;
        assert!(!due(&r, &one_waits), "a thread still waits on the author");
        let mut before = answered.clone();
        before.answered = Some(time::to_rfc3339(REVIEWED - 1_000));
        assert!(!due(&r, &before), "answered before your review");
        let mut asked = drafted(1, Some("a"));
        asked.asked = Some(state(&answered));
        assert!(!due(&asked, &answered), "asked in this state");
    }

    #[test]
    fn a_re_review_stops_at_the_cap_at_a_drafted_head_and_once_asked() {
        let pushed = pr("b", Some(("COMMENTED", "a")), 0);
        assert!(!due(&drafted(MAX_ROUNDS, Some("a")), &pushed));
        assert!(
            !due(&drafted(2, Some("b")), &pushed),
            "already drafted at this head"
        );
        let mut asked = drafted(1, Some("a"));
        asked.asked = Some(state(&pushed));
        assert!(!due(&asked, &pushed));
    }

    #[test]
    fn a_push_earns_a_re_review_with_threads_open_12_hours_after_your_review() {
        let open = pr("b", Some(("CHANGES_REQUESTED", "a")), 2);
        let r = drafted(1, Some("a"));
        let due_ms = REVIEWED + PUSH_WAIT_MS;
        assert_eq!(
            next(&r, &open, MAX_ROUNDS, SOON),
            Next::Open {
                due_ms: Some(due_ms)
            }
        );
        assert_eq!(next(&r, &open, MAX_ROUNDS, due_ms), Next::Due);
        let mut resolved = pr("a", Some(("CHANGES_REQUESTED", "a")), 1);
        resolved.resolved = 1;
        assert_eq!(
            next(&r, &resolved, MAX_ROUNDS, due_ms),
            Next::Open { due_ms: None },
            "no push: only resolving every thread earns one"
        );
        let mut asked = drafted(1, Some("a"));
        asked.asked = Some(state(&open));
        assert_eq!(next(&asked, &open, MAX_ROUNDS, due_ms), Next::Asked);
        assert_eq!(
            next(&drafted(MAX_ROUNDS, Some("a")), &open, MAX_ROUNDS, due_ms),
            Next::Capped
        );
    }

    #[test]
    fn a_draft_is_held_to_what_github_and_the_app_need() {
        let slots = [Slot {
            name: "Load".into(),
            asks: String::new(),
        }];
        let parse = |text: &str| parse(text, &slots);
        let ok = r#"{"head":"abc","kinds":["fix"],"overview":"o","summary":"s","fails":false,
            "changes":[{"title":"t","text":"x","at":["x.rs"]}],"facts":[{"name":"Load","value":"","risk":"none"}],
            "merge":"skim","merge_why":"w","comments":[{"path":"x.rs","line":3,"severity":"nit","body":"b","excerpt_from":1,"excerpt":["l"]}]}"#;
        let d = parse(ok).unwrap();
        assert_eq!(d.comments.len(), 1);
        assert!(!d.at.is_empty());
        assert!(parse(&ok.replace(r#""fix""#, r#""bug""#)).is_err());
        assert!(parse(&ok.replace(r#""nit""#, r#""minor""#)).is_err());
        assert!(parse(&ok.replace(r#""line":3"#, r#""line":0"#)).is_err());
        assert!(parse(&ok.replace(r#""head":"abc""#, r#""head":"""#)).is_err());
        assert!(parse(&ok.replace(r#""skim""#, r#""maybe""#)).is_err());
        assert!(parse(&ok.replace(r#""merge_why":"w""#, r#""merge_why":"""#)).is_err());
        assert!(parse(&ok.replace(r#""Load""#, r#""Cost""#)).is_err());
        let bare = parse(&ok.replace(r#""changes""#, r#""chunks""#)).unwrap_err();
        assert!(bare.to_string().contains(change::FORMAT), "it says how");
        let set = ok.replace(r#""at":["x.rs"]"#, r#""at":["x.rs"],"answer":"approved""#);
        assert!(
            parse(&set).unwrap().changes[0].answer.is_none(),
            "the agent cannot answer"
        );
        let set = ok.replace(r#""excerpt":["l"]"#, r#""excerpt":["l"],"dropped":true"#);
        assert!(
            !parse(&set).unwrap().comments[0].dropped,
            "the agent cannot drop"
        );
        let set = ok.replace(r#""head":"abc""#, r#""head":"abc","submitted":"x""#);
        assert!(parse(&set).unwrap().submitted.is_none(), "nor submit");
        let blank = ok.replace(r#""head":"abc""#, r#""head":"abc","ask":"  ""#);
        assert!(
            parse(&blank).unwrap().ask.is_none(),
            "a blank ask raises nothing"
        );
    }

    /// Its first change has the agent's blocking comment, on `a.go:2`.
    fn answerable() -> Draft {
        let comment = |line, severity: &str, body: &str| Comment {
            path: "a.go".into(),
            line,
            severity: severity.into(),
            body: body.into(),
            ..Comment::default()
        };
        Draft {
            summary: "the agent's".into(),
            changes: vec![change(&["a.go:2"]), change(&["a.go:5-6"])],
            comments: vec![comment(2, "blocking", "b"), comment(5, "nit", "n")],
            ..Draft::default()
        }
    }

    #[test]
    fn your_answers_keep_drop_and_make_comments_and_can_be_taken_back() {
        let (diff, mut d) = (sample(), answerable());
        let (yes, no) = (Some(Answer::Approved), Some(Answer::Declined));
        d.answer(0, no, "too slow", &diff);
        assert_eq!(d.comments[0].body, "too slow");
        assert_eq!(d.comments.len(), 2, "the agent's comment says it");
        d.answer(0, yes, "", &diff);
        assert!(d.comments[0].dropped);
        assert_eq!(d.summary, OVERRULED);
        d.answer(1, no, "why?", &diff);
        let yours = d.comments.last().unwrap();
        assert_eq!((yours.line, yours.body.as_str()), (5, "why?"));
        assert!(yours.blocks());
        d.answer(1, no, "why at all?", &diff);
        assert_eq!(d.comments.len(), 3, "said again, not twice");
        d.answer(1, None, "", &diff);
        d.answer(0, None, "", &diff);
        assert_eq!(d.comments.len(), 2);
        assert!(!d.comments[0].dropped);
    }

    #[test]
    fn nothing_is_sent_until_every_change_is_answered_or_one_is_declined() {
        let (diff, mut d) = (sample(), answerable());
        let (yes, no) = (Some(Answer::Approved), Some(Answer::Declined));
        assert_eq!(d.verdict(), None, "a comment blocks, but you said nothing");
        d.answer(1, yes, "", &diff);
        assert_eq!(d.verdict(), None);
        d.answer(0, yes, "", &diff);
        assert_eq!(d.verdict(), Some("APPROVE"));
        d.answer(1, no, "w", &diff);
        assert_eq!(d.verdict(), Some("REQUEST_CHANGES"));
        let mut fails = answerable();
        fails.fails = true;
        assert_eq!(fails.verdict(), Some("REQUEST_CHANGES"));
        assert_eq!(
            Draft::default().verdict(),
            Some("COMMENT"),
            "no changes to answer"
        );
    }

    #[test]
    fn only_kept_comments_block() {
        let comment = |dropped| Comment {
            severity: "blocking".into(),
            dropped,
            ..Comment::default()
        };
        let mut d = Draft {
            comments: vec![comment(true)],
            ..Draft::default()
        };
        assert!(!d.blocking());
        d.comments.push(comment(false));
        assert!(d.blocking());
    }

    #[test]
    fn an_auto_review_posts_only_what_nothing_raises_and_approves_only_what_nothing_blocks() {
        let comment = |severity: &str, dropped| Comment {
            severity: severity.into(),
            dropped,
            ..Comment::default()
        };
        let mut p = drafted(1, Some("a"));
        assert_eq!(p.auto_event(true, MAX_ROUNDS), Some("APPROVE"));
        assert_eq!(p.auto_event(false, MAX_ROUNDS), Some("COMMENT"));
        let d = p.draft.as_mut().unwrap();
        d.comments = vec![comment("nit", false), comment("blocking", true)];
        assert_eq!(
            p.auto_event(true, MAX_ROUNDS),
            Some("APPROVE"),
            "a dropped block"
        );
        p.draft.as_mut().unwrap().comments[1].dropped = false;
        assert_eq!(p.auto_event(true, MAX_ROUNDS), Some("REQUEST_CHANGES"));
        let mut fails = drafted(1, Some("a"));
        fails.draft.as_mut().unwrap().fails = true;
        assert_eq!(fails.auto_event(true, MAX_ROUNDS), Some("REQUEST_CHANGES"));
        let mut asks = drafted(1, Some("a"));
        asks.draft.as_mut().unwrap().ask = Some("new wire format".into());
        assert_eq!(asks.auto_event(true, MAX_ROUNDS), None);
        assert_eq!(asks.raised(false, MAX_ROUNDS), Some("new wire format"));
        let last = drafted(MAX_ROUNDS, Some("a"));
        assert_eq!(last.auto_event(true, MAX_ROUNDS), None, "the last round");
        assert_eq!(
            last.raised(false, MAX_ROUNDS),
            None,
            "yours to submit anyway"
        );
        assert_eq!(
            drafted(1, None).auto_event(true, MAX_ROUNDS),
            None,
            "no draft"
        );
    }
}
