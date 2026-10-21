//! A unit — one folder, one `README.md`, one agent session.
//!
//! There is no parallel copy of the file's contents here. The [`uplink_md::Doc`]
//! *is* the unit; everything else on this type is derived, so nothing can
//! drift out of step with what is on disk.

use std::path::{Path, PathBuf};

use uplink_md::{Actor, Doc, PrEntry, Task};

use crate::time;

// ===== constants =====

pub const STATE: &str = "state";
pub const OPENED: &str = "opened";
pub const WORKING: &str = "working";
/// Set while the agent waits on a dialog — a permission prompt, a question.
/// Typing into it then would answer the dialog, so nothing is delivered.
pub const ASKING: &str = "asking";
/// Set from a session's spawn until its first hook: its prompt may not be up.
pub const STARTING: &str = "starting";
pub const SESSION: &str = "session";
/// Set when a deferral stopped a running agent, so surfacing brings it back.
pub const RESUME: &str = "resume";
pub const UNTIL: &str = "until";
pub const BECAUSE: &str = "because";
pub const DEFERS: &str = "defers";
pub const DEFERRED_MS: &str = "deferred_ms";
pub const DEFERRED_AT: &str = "deferred_at";
pub const CONCLUSION: &str = "conclusion";
/// A standing unit: always on the board, never closed, on you only when it
/// asks for you.
pub const PINNED: &str = "pinned";
/// The PR a review unit reviews, as `owner/repo#n`.
pub const REVIEW: &str = "review";
/// A review unit's round: 1 for the first review, one more per re-review.
pub const ROUND: &str = "round";
/// The head your review of this round was submitted at.
pub const SUBMITTED: &str = "submitted";

// ===== public types =====

/// Where a unit is. Why it is deferred and how it ended are data hanging off
/// the state, never states of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Deferred,
    Closed,
}

/// Who needs to act. Derived on read; never written anywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    /// A session is mid-turn on it.
    Agent,
    /// Yours, now.
    You,
    /// Someone else owes you the next task. Blocked is not a state anyone
    /// sets — it falls out of whose task is next.
    Waiting(String),
    Clock,
    Done,
}

/// Where an agent's turn is, as its session's hooks report it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Mid-turn.
    Agent,
    /// Back at its prompt, waiting for input.
    You,
    /// Showing a dialog that needs an answer.
    Asking,
}

pub struct Unit {
    pub slug: String,
    pub path: PathBuf,
    pub doc: Doc,
}

// ===== public API =====

impl Phase {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "agent" => Phase::Agent,
            "asking" => Phase::Asking,
            _ => Phase::You,
        }
    }
}

impl State {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "deferred" => State::Deferred,
            "closed" => State::Closed,
            _ => State::Open,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            State::Open => "open",
            State::Deferred => "deferred",
            State::Closed => "closed",
        }
    }
}

impl Unit {
    pub fn new(slug: impl Into<String>, path: impl Into<PathBuf>, doc: Doc) -> Self {
        Self {
            slug: slug.into(),
            path: path.into(),
            doc,
        }
    }

    /// The file itself, which is the unit.
    pub fn file(&self) -> PathBuf {
        self.path.join(crate::workspace::README)
    }

    pub fn state(&self) -> State {
        self.doc
            .front()
            .get(STATE)
            .map_or(State::Open, State::parse)
    }

    pub fn session(&self) -> Option<&str> {
        self.doc.front().get(SESSION)
    }

    /// The claim a hook writes when a turn starts. Never trusted alone — see
    /// [`Unit::turn`].
    pub fn claims_working(&self) -> bool {
        self.doc.front().flag(WORKING)
    }

    /// At its prompt, so typed input is a new message rather than an answer
    /// to a dialog or an interruption. Whether a session exists is the
    /// caller's to know.
    pub fn idle(&self) -> bool {
        !self.claims_working() && !self.asking() && !self.doc.front().flag(STARTING)
    }

    /// Its agent is on a dialog — a permission prompt, a question — waiting
    /// for an answer.
    pub fn asking(&self) -> bool {
        self.doc.front().flag(ASKING)
    }

    pub fn pinned(&self) -> bool {
        self.doc.front().flag(PINNED)
    }

    /// The PR this unit reviews, when it is a review unit.
    pub fn review(&self) -> Option<&str> {
        self.doc.front().get(REVIEW).filter(|k| !k.is_empty())
    }

    pub fn round(&self) -> u32 {
        self.doc
            .front()
            .get(ROUND)
            .and_then(|r| r.parse().ok())
            .unwrap_or(1)
    }

    pub fn submitted(&self) -> Option<&str> {
        self.doc.front().get(SUBMITTED).filter(|h| !h.is_empty())
    }

    /// Whether it wants you, rather than merely sitting at its prompt: on a
    /// dialog, or with a `@you` task next.
    pub fn calls_you(&self) -> bool {
        self.asking() || matches!(self.next_task(), Some((_, t)) if t.actor == Actor::You)
    }

    pub fn title(&self) -> &str {
        self.doc.title().unwrap_or(&self.slug)
    }

    pub fn brief(&self) -> &str {
        self.doc.brief()
    }

    /// The markdown a reader sees: everything below the frontmatter.
    pub fn body(&self) -> &str {
        let src = self.doc.source();
        match uplink_md::front::split(src) {
            Some((_, end)) => src[end..].trim_start_matches('\n'),
            None => src,
        }
    }

    pub fn tasks(&self) -> &[Task] {
        self.doc.tasks()
    }

    pub fn prs(&self) -> &[PrEntry] {
        self.doc.prs()
    }

    pub fn tags(&self) -> &[String] {
        self.doc.tags()
    }

    pub fn progress(&self) -> (usize, usize) {
        self.doc.progress()
    }

    pub fn next_task(&self) -> Option<(usize, &Task)> {
        self.doc.next_task()
    }

    /// When a deferral is over. `None` while open, closed, or deferred with no
    /// return date.
    pub fn until(&self) -> Option<i64> {
        if self.state() != State::Deferred {
            return None;
        }
        self.doc.front().get(UNTIL).and_then(time::from_rfc3339)
    }

    pub fn because(&self) -> Option<&str> {
        self.doc.front().get(BECAUSE)
    }

    /// Whether a timed deferral has come due.
    pub fn due(&self, now: i64) -> bool {
        self.until().is_some_and(|t| t <= now)
    }

    /// How many times this has been put down, and for how long in total — the
    /// model's only commentary on a unit you keep pushing.
    pub fn defers(&self) -> (u32, i64) {
        (self.num(DEFERS) as u32, self.num(DEFERRED_MS))
    }

    /// Who needs to act, first match wins.
    ///
    /// `live` is whether the session named by this unit is actually running.
    /// A `working` claim with nothing behind it reads as yours, so a crashed
    /// session can never wedge a unit.
    pub fn turn(&self, live: bool) -> Turn {
        match self.state() {
            State::Closed => return Turn::Done,
            // A deferral past its time is back, whether or not anything has
            // rewritten the file yet — so the board is right with nothing
            // running, and the tick only tidies the frontmatter.
            State::Deferred if !self.due(time::now_ms()) => return Turn::Clock,
            State::Deferred | State::Open => {}
        }
        if self.claims_working() && live {
            return Turn::Agent;
        }
        match self.next_task() {
            None => Turn::You,
            Some((_, t)) => match &t.actor {
                Actor::Person(name) => Turn::Waiting(name.clone()),
                // An agent task with no session behind it is a dispatch you
                // owe, not work in progress.
                Actor::Agent | Actor::You => Turn::You,
            },
        }
    }

    fn num(&self, key: &str) -> i64 {
        self.doc
            .front()
            .get(key)
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    }
}

/// A filesystem-safe slug. Lowercase, `[a-z0-9-]`, runs collapsed, cut to 40
/// at a word boundary where one is near — it becomes the folder name, the
/// session name and anything else outside the file that points at this unit.
pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    if out.len() <= 40 {
        return out.to_string();
    }
    let cut = out[..40].rfind('-').filter(|i| *i >= 24).unwrap_or(40);
    out[..cut].trim_matches('-').to_string()
}

/// Whether `dir` looks like a unit folder.
pub fn is_unit(dir: &Path) -> bool {
    dir.join(crate::workspace::README).is_file()
}
