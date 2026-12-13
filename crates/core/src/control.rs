//! The workspace's standing agent: the pinned unit `control`, that anything
//! can hand text to.
//!
//! A unit's agent owns one piece of work. Control owns none — it is where you
//! say something without deciding first where it belongs, and where other
//! inputs arrive: ⌘K, the CLI, Slack. Each is headed with where it came from
//! by [`compose`].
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

/// Who a message is from, and how to answer them — carried with the text so
/// the agent knows. `Source::you()` is you, at this machine: nothing to say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Source {
    /// Where it came from, as the agent should read it: `slack · #ops · @alex`.
    pub from: Option<String>,
    /// The command that replies to it there, if a reply goes anywhere but here.
    pub reply: Option<String>,
}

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

impl Source {
    pub fn you() -> Self {
        Self::default()
    }

    pub fn from(from: impl Into<String>, reply: Option<String>) -> Self {
        Self {
            from: Some(from.into()),
            reply,
        }
    }
}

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

/// The text as control receives it: bare from you, otherwise headed with where
/// it came from and how to answer.
pub fn compose(body: &str, source: &Source) -> String {
    let Some(from) = &source.from else {
        return body.to_string();
    };
    match &source.reply {
        Some(reply) => format!("[{from}] {body}\n\nReply with: {reply}"),
        None => format!("[{from}] {body}"),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn you_are_not_announced_and_anyone_else_is() {
        assert_eq!(compose("ship it", &Source::you()), "ship it");
        assert_eq!(
            compose("ship it", &Source::from("slack · #ops · @alex", None)),
            "[slack · #ops · @alex] ship it"
        );
        let with_reply = Source::from(
            "slack · #ops",
            Some("uplink slack reply --ts 1.2 \"…\"".into()),
        );
        assert!(
            compose("ship it", &with_reply)
                .ends_with("Reply with: uplink slack reply --ts 1.2 \"…\"")
        );
    }
}
