//! What the host shows, as plain data.

use std::path::PathBuf;
use std::sync::Arc;

use crate::Host;

pub use uplink_core::Mark;
pub use uplink_core::ask::Ask;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceView {
    pub name: String,
    pub root: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lane {
    YourTurn,
    Owed,
    Deferred,
    Pinned,
}

/// One row on the board, from the core or from a plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Unique on the board: `unit:<slug>`, or `<plugin>:<key>`.
    pub id: String,
    pub lane: Lane,
    pub title: String,
    /// The line under the title: what the agent is doing, or what is next.
    /// On you, the next task without its `@who`, which `who` holds.
    pub context: String,
    /// One more line when it says something the context does not: what the
    /// agent last did while it is your turn, else the next task.
    pub detail: Option<String>,
    pub who: String,
    pub progress: Option<(usize, usize)>,
    /// Last change, in epoch ms.
    pub since: Option<i64>,
    pub asking: bool,
    /// On you, and changed since you last opened it.
    pub fresh: bool,
    /// The mark on the task it waits on.
    pub mark: Option<Mark>,
    /// Its agent's session is up.
    pub live: bool,
    /// Its agent is mid-turn.
    pub working: bool,
    /// Pinned for this week.
    pub week: bool,
    /// Stands: never closed.
    pub pinned: bool,
    pub kind: Kind,
    pub target: Target,
}

/// What a row is about, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Unit,
    Pr,
    /// Something checked and found good.
    Ready,
    Failed,
}

/// What opening a row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Unit(String),
    Plugin { plugin: &'static str, key: String },
}

#[derive(Debug, Clone, Default)]
pub struct Board {
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone)]
pub struct Section {
    pub lane: Lane,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    /// The agent is mid-turn.
    Agent,
    /// The agent is waiting on a question or a permission.
    Asking,
    You,
    Waiting(String),
    Deferred,
    Done,
}

#[derive(Debug, Clone)]
pub struct UnitView {
    pub slug: String,
    pub title: String,
    /// The unit's folder, where its agent runs.
    pub dir: PathBuf,
    pub turn: Turn,
    pub live: bool,
    /// Its agent is not at its prompt yet.
    pub starting: bool,
    /// Whether a conversation exists to resume.
    pub resumable: bool,
    /// Whether it ever had one.
    pub begun: bool,
    /// When the unit was opened, ms.
    pub opened: Option<i64>,
    pub progress: (usize, usize),
    pub next: Option<String>,
    pub tasks: Vec<TaskView>,
    pub prs: Vec<UnitPr>,
    /// The README's Markdown above its tasks, title left out.
    pub above_tasks: String,
    /// The README's Markdown below its tasks.
    pub below_tasks: String,
    pub activity: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TaskView {
    pub index: usize,
    pub who: String,
    pub mark: Option<Mark>,
    pub what: String,
    pub done: bool,
}

/// An open `@you` task of an open unit, and what its words ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskView {
    pub slug: String,
    /// The unit's title.
    pub unit: String,
    pub index: usize,
    pub what: String,
    pub mark: Option<Mark>,
    pub ask: Ask,
    /// The answers its words offer.
    pub ways: Vec<String>,
    /// Whether yes or no answers it.
    pub yes_no: bool,
    /// The agent's step that comes right after it.
    pub next: Option<String>,
    /// The first PR it names.
    pub url: Option<String>,
}

/// A PR the unit names, with what GitHub last said of it when uplink knows.
#[derive(Debug, Clone)]
pub struct UnitPr {
    /// `repo#n`, as the unit wrote it.
    pub label: String,
    pub url: Option<String>,
    pub title: Option<String>,
    /// `open` · `draft` · `merged` · `closed`.
    pub state: Option<String>,
}

/// Something a unit links to: a file opens in the pane, a URL in the browser.
#[derive(Debug, Clone)]
pub struct Resource {
    pub kind: ResourceKind,
    pub title: String,
    /// `https://…`, or `file://…` for a file on this machine.
    pub url: String,
    /// Said beside the title: a PR's state, a file's folder.
    pub aside: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    /// An HTML page the unit wrote, to show in the pane.
    Page,
    Artifact,
    Markdown,
    Pr,
}

#[derive(Debug, Clone)]
pub struct CheckoutView {
    pub repo: String,
    pub branch: String,
    pub path: PathBuf,
    pub dirty: bool,
}

/// How to attach a terminal to a session: run `argv` with `env` set.
#[derive(Clone)]
pub struct Attach {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The tmux session's name.
    pub session: String,
    /// Where its conversation is written, when the agent's transcript reads
    /// as a stream.
    pub transcript: Option<Locate>,
    /// The folders a path its agent names may start from, its own first.
    pub dirs: Dirs,
}

/// Asked again now and then: a checkout may be new.
pub type Dirs = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

/// Finds a session's transcript in a workspace, asked again as `/clear`
/// moves the session to a new conversation.
pub type Locate = Arc<dyn Fn(&Host, &str) -> Option<PathBuf> + Send + Sync>;

impl Lane {
    pub const ALL: [Lane; 4] = [Lane::YourTurn, Lane::Owed, Lane::Deferred, Lane::Pinned];

    pub fn title(self) -> &'static str {
        match self {
            Lane::YourTurn => "On deck",
            Lane::Owed => "Owed",
            Lane::Deferred => "Deferred",
            Lane::Pinned => "Pinned",
        }
    }
}

impl Board {
    pub fn count(&self, lane: Lane) -> usize {
        self.sections
            .iter()
            .find(|s| s.lane == lane)
            .map_or(0, |s| s.rows.len())
    }
}
