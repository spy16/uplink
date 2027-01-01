//! The coding-agent CLI a session runs: how it is launched, how its hooks
//! report back, where it keeps transcripts, and what it reads for
//! instructions. Everything else about a session — tmux, sending, capture —
//! is the same whichever agent it is, and lives in [`crate::session`].

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::Result;
use crate::session::{Launch, Space};

mod claude;
mod codex;

pub use claude::Claude;
pub use codex::Codex;

// ===== constants =====

/// Set in every pane uplink starts: the tmux session's name, so a hook whose
/// command is the same for every session can tell which one it is.
pub const SESSION_ENV: &str = "UPLINK_SESSION";
/// Enough to hold the last several entries, however large one tool result is.
const TAIL_BYTES: u64 = 64 * 1024;
const MAX_CHARS: usize = 90;

// ===== public types =====

/// Whose hooks a session carries, so they report to the right place.
#[derive(Debug, Clone, Copy)]
pub enum Hooks<'a> {
    /// A unit's: every phase, to the unit's file.
    Unit(&'a str),
    /// A review's, by id: only which conversation it is on.
    Review(&'a str),
}

pub trait Agent: Send + Sync {
    /// The argv a fresh pane runs for `l`, writing whatever hook wiring this
    /// agent reads.
    fn argv(&self, root: &Path, l: &Launch) -> Result<Vec<String>>;
    /// Whether a new conversation takes the id uplink gives it. When not, the
    /// id arrives through the SessionStart hook.
    fn picks_id(&self) -> bool;
    /// Where conversation `id`, run in `dir`, is written.
    fn transcript(&self, space: &Space, dir: &Path, id: &str) -> Option<PathBuf>;
    /// The latest step in a transcript: `Tool · argument`, or the first line
    /// of what the agent last said.
    fn activity(&self, transcript: &Path) -> Option<String>;
    /// The folder every transcript for this space is written under.
    fn transcripts(&self, space: &Space) -> Option<PathBuf>;
    /// The unit under `units` a changed file in [`Self::transcripts`]
    /// belongs to.
    fn unit_of(&self, path: &Path, units: &Path) -> Option<String>;
    /// The instructions file it reads walking up from where it starts.
    fn instructions(&self) -> &'static str;
    /// Where it finds a workspace's skills, relative to the root.
    fn skills_dir(&self) -> &'static str;

    /// Whether its transcript reads as [`crate::transcript`] does.
    fn streams(&self) -> bool {
        false
    }

    /// Whether conversation `id` has been written at all: a session started
    /// and stopped before anyone typed leaves nothing to resume.
    fn exists(&self, space: &Space, dir: &Path, id: &str) -> bool {
        self.transcript(space, dir, id).is_some_and(|p| p.is_file())
    }

    /// Whether a transcript ends in a turn that was stopped.
    fn interrupted(&self, _transcript: &Path) -> bool {
        false
    }

    /// What a transcript published as claude.ai artifacts: `(title, url)`,
    /// first publish first, each url once.
    fn artifacts(&self, _transcript: &Path) -> Vec<(String, String)> {
        Vec::new()
    }

    /// [`Self::activity`] of conversation `id`.
    fn step(&self, space: &Space, dir: &Path, id: &str) -> Option<String> {
        self.activity(&self.transcript(space, dir, id)?)
    }
}

// ===== public API =====

/// The agent `kind` names — `claude` or `codex` — run as `command` when one
/// is given. Anything else is Claude.
pub fn from_config(
    kind: &str,
    command: Option<&str>,
    args: &[String],
    remote_control: bool,
) -> Arc<dyn Agent> {
    match kind {
        "codex" => Arc::new(Codex::new(command.unwrap_or("codex"), args)),
        _ => Arc::new(Claude::new(
            command.unwrap_or("claude"),
            args,
            remote_control,
        )),
    }
}

// ===== private =====

/// The `uplink` a hook should run.
///
/// Not `current_exe`: the app writes these too, and pointing a hook at the
/// bundle's binary launches a window with arguments it ignores. A sibling of
/// whatever is running comes first so a local build uses its own cli, then
/// the name, resolved on PATH by the shell that runs the hook. Symlinks are
/// resolved, so the app and a linked cli write the same command — Codex
/// trusts a hook by its text.
fn cli_path() -> String {
    const NAME: &str = "uplink";
    let exe = std::env::current_exe()
        .ok()
        .map(|e| std::fs::canonicalize(&e).unwrap_or(e));
    if let Some(exe) = &exe {
        if exe.file_name().is_some_and(|n| n == NAME) {
            return exe.display().to_string();
        }
        let sibling = exe.with_file_name(NAME);
        if sibling.is_file() {
            return sibling.display().to_string();
        }
    }
    NAME.to_string()
}

/// Only the tail is read — a transcript runs to megabytes, and the answer is
/// its last few lines. The first line of it is usually cut.
fn tail(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn first_line(s: &str) -> &str {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
}

fn clip(s: &str) -> String {
    if s.chars().count() <= MAX_CHARS {
        return s.to_string();
    }
    let cut: String = s.chars().take(MAX_CHARS - 1).collect();
    format!("{cut}…")
}
