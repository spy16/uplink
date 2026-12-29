//! The workspace's standing agent: the pinned unit `control`, that anything
//! can hand text to.
//!
//! A unit's agent owns one piece of work. Control owns none — it is where you
//! say something without deciding first where it belongs: from ⌘K, the CLI, or
//! Slack when no other unit takes it.
//!
//! It runs in the workspace root, so it sees every unit and note, and it is
//! kept up: the app starts it at launch and the tick restarts it if it dies.
//! Its instructions are `<root>/control.md`, the person's to edit.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::session::Space;
use crate::{Error, Result, store};

// ===== constants =====

/// Machine-local: the instructions control's conversation started with.
const STATE: &str = "control.state.json";
pub const INSTRUCTIONS: &str = "control.md";
/// What `uplink send` takes in place of a slug to reach control.
pub const NAME: &str = "control";
const INSTRUCTIONS_BODY: &str = include_str!("../assets/workspace/control.md");

// ===== public types =====

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The conversation, from before control was a unit; read once to move it
    /// into the unit.
    pub session: String,
    /// What the conversation was started with. The agent keeps a
    /// conversation's first system prompt across resumes, so new instructions
    /// need a new conversation.
    pub instructions: String,
}

// ===== public API =====

/// The tmux session. `~` cannot appear in a slug, so no other unit can take
/// it, and it sits outside the `uplink-` prefix that lists units' sessions.
pub fn session(space: &Space) -> String {
    match space.name.as_str() {
        "" => "uplink~control".into(),
        s => format!("uplink~{s}~control"),
    }
}

/// `control.md`, written from the starter if missing.
pub fn instructions(root: &Path) -> Result<String> {
    let path = root.join(INSTRUCTIONS);
    if !path.exists() {
        store::write(&path, INSTRUCTIONS_BODY)?;
    }
    store::read(&path)
}

impl State {
    pub fn read(root: &Path) -> Self {
        store::read(&path(root))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, root: &Path) -> Result<()> {
        let body = serde_json::to_string(self).map_err(|e| Error::Invalid {
            what: "control state".into(),
            value: e.to_string(),
        })?;
        store::write(&path(root), &body)
    }
}

// ===== private =====

fn path(root: &Path) -> std::path::PathBuf {
    root.join(crate::workspace::INTERNAL).join(STATE)
}
