//! uplink — the domain and the store.
//!
//! Two spaces live in a workspace: **units**, which are committed work, and
//! **notes**, which are thinking. Nothing here knows about a terminal or a
//! webview.
//!
//! ```text
//! <root>/
//!   units/<slug>/README.md    the unit — frontmatter is uplink's, the body is the agent's
//!   notes/**/*.md             durable prose; the agent organises it, you never do
//!   .uplink/                     gitignored, rebuildable: the queue's last-seen stamps
//! ```
//!
//! The invariant everything rests on: **uplink owns structure, agents own
//! prose.** Every mutation goes through [`Workspace`], and [`uplink_md`] makes
//! each one a splice, so an agent's paragraphs survive untouched.

pub mod agent;
pub mod ask;
pub mod auto;
pub mod checkout;
pub mod config;
pub mod control;
pub mod doctor;
pub mod feedback;
pub mod git;
pub mod github;
pub mod http;
pub mod note;
pub mod queue;
pub mod review;
pub mod schedule;
pub mod session;
pub mod skills;
pub mod spawn;
pub mod store;
pub mod theme;
pub mod time;
pub mod transcript;
pub mod unit;
pub mod watch;
pub mod when;
pub mod workspace;

pub use agent::Agent;
pub use config::Config;
pub use note::Note;
pub use queue::{Entry, Focus, Item, Lane, Queue};
pub use schedule::Spec;
pub use unit::{Phase, State, Turn, Unit};
pub use uplink_md::{Actor, Doc, Mark, PrEntry, Ref, Task};
pub use workspace::Workspace;

use std::path::PathBuf;

// ===== public types =====

/// The variants a caller might actually branch on — the CLI maps them to exit
/// codes, the app to what it shows.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no uplink workspace at {0}")]
    NoWorkspace(PathBuf),

    #[error("unit {0} does not exist")]
    NoSuchUnit(String),

    #[error("note {0} does not exist")]
    NoSuchNote(String),

    #[error("{0} has no draft")]
    NoDraft(String),

    #[error("{0} has a new draft: read that one first")]
    NewDraft(String),

    #[error("draft: {0}")]
    BadDraft(String),

    #[error("no review {0}")]
    NoSuchReview(String),

    #[error("{key} is already in review {id}")]
    InReview { key: String, id: String },

    #[error("{key} is not in review {id}")]
    NotInReview { key: String, id: String },

    #[error("unit {slug} has no task {index}")]
    NoSuchTask { slug: String, index: usize },

    #[error("{0} is already taken")]
    SlugTaken(String),

    #[error("{0} is pinned and stays open")]
    Pinned(String),

    #[error("{0} units are pinned this week already")]
    WeekFull(usize),

    #[error("a unit needs a title")]
    NoTitle,

    #[error("cannot read {what} from {value:?}")]
    Invalid { what: String, value: String },

    #[error("git: {0}")]
    Git(String),

    #[error("GitHub: {0}")]
    Github(String),

    #[error("{0} has no live session")]
    NoSession(String),

    #[error("session {slug}: {detail}")]
    Session { slug: String, detail: String },

    #[error("could not run tmux")]
    Tmux {
        #[source]
        source: std::io::Error,
    },

    #[error("could not read {path}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("could not write {path}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, Error>;
