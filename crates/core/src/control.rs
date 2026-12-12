//! The workspace's standing agent: one session with no unit behind it, that
//! anything can hand text to.
//!
//! A unit's agent owns one piece of work. Control owns none — it is where you
//! say something without deciding first where it belongs, and where other
//! inputs arrive: ⌘K today, the CLI, a Slack message later. Every one of them
//! goes through [`tell`], so a new source is a new caller, never a change here.
//!
//! It runs in the workspace root, so it sees every unit and note, and it is
//! kept up: the app starts it at launch and the tick restarts it if it dies.
//! Its instructions are `<root>/control.md`, the person's to edit.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::agent::{Agent, Hooks};
use crate::session::{self, Launch, Space};
use crate::{Error, Result, store};

// ===== constants =====

/// Machine-local: which conversation control is, so a restart resumes it.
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
struct State {
    session: String,
    /// What the conversation was started with. The agent keeps a
    /// conversation's first system prompt across resumes, so new instructions
    /// need a new conversation.
    instructions: String,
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

/// The tmux session. `~` cannot appear in a slug, so no unit can take it, and
/// it sits outside the `uplink-` prefix that lists units' sessions.
pub fn session(space: &Space) -> String {
    match space.name.as_str() {
        "" => "uplink~control".into(),
        s => format!("uplink~{s}~control"),
    }
}

/// Starts control if it is not running. Idempotent; true when it started it.
pub fn up(root: &Path, space: &Space, agent: &dyn Agent) -> Result<bool> {
    start(root, space, agent, None)
}

/// Hands `body` to control: pasted in if it is running, its opening input if
/// this starts it. The one way in, whatever the source.
pub fn tell(
    root: &Path,
    space: &Space,
    agent: &dyn Agent,
    body: &str,
    source: &Source,
) -> Result<()> {
    let text = compose(body, source);
    let name = session(space);
    if session::alive_at(&name) {
        return session::send_to(&name, &text).map_err(fail);
    }
    start(root, space, agent, Some(&text)).map(|_| ())
}

/// Records the conversation control is on now, from its SessionStart hook.
pub fn keep(root: &Path, id: &str) -> Result<()> {
    let mut state = read(root);
    if state.session == id {
        return Ok(());
    }
    state.session = id.to_string();
    write(root, &state)
}

pub fn live(space: &Space) -> bool {
    session::alive_at(&session(space))
}

/// What control last did, from its transcript.
pub fn activity(root: &Path, space: &Space, agent: &dyn Agent) -> Option<String> {
    let id = read(root).session;
    (!id.is_empty())
        .then(|| agent.step(space, root, &id))
        .flatten()
}

/// Where control's conversation is written.
pub fn transcript(root: &Path, space: &Space, agent: &dyn Agent) -> Option<PathBuf> {
    let id = read(root).session;
    (!id.is_empty())
        .then(|| agent.transcript(space, root, &id))
        .flatten()
}

pub fn attach_argv(space: &Space) -> Vec<String> {
    session::attach_argv_at(&session(space))
}

// ===== private =====

fn start(root: &Path, space: &Space, agent: &dyn Agent, prompt: Option<&str>) -> Result<bool> {
    let name = session(space);
    if session::alive_at(&name) {
        return Ok(false);
    }
    let instructions = instructions(root)?;
    let mut state = read(root);
    let resume = !state.session.is_empty()
        && state.instructions == instructions
        && agent.exists(space, root, &state.session);
    if !resume {
        // An agent that names its own conversation reports it from its
        // SessionStart hook.
        state.session = if agent.picks_id() {
            session::new_id()
        } else {
            String::new()
        };
        state.instructions = instructions.clone();
        write(root, &state)?;
    }
    let launch = Launch {
        session: &name,
        dir: root,
        env: &space.env,
        id: (!state.session.is_empty()).then_some(state.session.as_str()),
        resume,
        hooks: Hooks::Control,
        extra: None,
        instructions: Some(&instructions),
        prompt,
    };
    session::spawn_at(root, &launch, agent).map_err(fail)
}

/// `control.md`, written from the starter if missing.
fn instructions(root: &Path) -> Result<String> {
    let path = root.join(INSTRUCTIONS);
    if !path.exists() {
        store::write(&path, INSTRUCTIONS_BODY)?;
    }
    store::read(&path)
}

/// The text as control receives it: bare from you, otherwise headed with where
/// it came from and how to answer.
fn compose(body: &str, source: &Source) -> String {
    let Some(from) = &source.from else {
        return body.to_string();
    };
    match &source.reply {
        Some(reply) => format!("[{from}] {body}\n\nReply with: {reply}"),
        None => format!("[{from}] {body}"),
    }
}

fn state_path(root: &Path) -> PathBuf {
    root.join(crate::workspace::INTERNAL).join(STATE)
}

fn read(root: &Path) -> State {
    store::read(&state_path(root))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write(root: &Path, state: &State) -> Result<()> {
    let body = serde_json::to_string(state).map_err(|e| Error::Invalid {
        what: "control state".into(),
        value: e.to_string(),
    })?;
    store::write(&state_path(root), &body)
}

fn fail(detail: String) -> Error {
    Error::Session {
        slug: "control".into(),
        detail,
    }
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
