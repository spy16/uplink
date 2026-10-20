//! What an agent is doing right now, read from its own transcript.
//!
//! Claude Code writes every session to `<config>/projects/<dir>/<id>.jsonl`,
//! the TUI included, so uplink reads it rather than drives the agent: the
//! terminal stays the terminal, and the board can say "Bash · cargo test"
//! instead of the task the agent was given. Only the tail is read — a
//! transcript runs to megabytes, and the answer is its last few lines.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::session::Space;

/// Where Claude keeps an account's settings and transcripts.
pub const CLAUDE_CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

// ===== constants =====

/// Enough to hold the last several entries, however large one tool result is.
const TAIL_BYTES: u64 = 64 * 1024;
/// A tool's most telling argument, first match wins.
const ARG_KEYS: [&str; 7] = [
    "command",
    "file_path",
    "pattern",
    "description",
    "prompt",
    "url",
    "query",
];
const MAX_CHARS: usize = 90;

// ===== public API =====

/// The agent's latest step: a tool call as `Tool · argument`, or the first
/// line of what it last said. Nothing when there is no transcript yet.
pub fn activity(space: &Space, unit_dir: &Path, session: &str) -> Option<String> {
    let raw = tail(&path(space, unit_dir, session)?).ok()?;
    // The first line of a mid-file read is usually cut, and the tail is padded
    // with bookkeeping entries — so walk back to the last one that says
    // something.
    raw.lines().rev().find_map(|line| {
        let v: Value = serde_json::from_str(line).ok()?;
        if v.get("type")?.as_str()? != "assistant" {
            return None;
        }
        // The latest entry decides: if the agent is thinking, that is what it
        // is doing, not whatever it said before.
        step(v["message"]["content"].as_array()?.last()?)
    })
}

/// Whether the conversation `session` has been written at all. Claude creates
/// it on the first message, so a session started and stopped before anyone
/// typed leaves nothing to resume.
pub fn exists(space: &Space, dir: &Path, session: &str) -> bool {
    path(space, dir, session).is_some_and(|p| p.is_file())
}

/// Where Claude keeps every project's transcripts for this space's account.
pub fn projects(space: &Space) -> Option<PathBuf> {
    let own = space.env.get(CLAUDE_CONFIG_DIR).map(PathBuf::from);
    let config = match (own, std::env::var_os(CLAUDE_CONFIG_DIR)) {
        (Some(dir), _) => dir,
        (None, Some(dir)) => PathBuf::from(dir),
        (None, None) => PathBuf::from(std::env::var_os("HOME")?).join(".claude"),
    };
    Some(config.join("projects"))
}

/// Claude's folder name for a working directory: every character that is not
/// a letter or digit becomes `-`.
pub fn folder(dir: &Path) -> String {
    // Claude names it after the real path, symlinks resolved.
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    dir.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

// ===== private =====

fn path(space: &Space, unit_dir: &Path, session: &str) -> Option<PathBuf> {
    Some(
        projects(space)?
            .join(folder(unit_dir))
            .join(format!("{session}.jsonl")),
    )
}

fn tail(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// One content item as a status line.
fn step(item: &Value) -> Option<String> {
    match item.get("type")?.as_str()? {
        "thinking" | "redacted_thinking" => Some("Thinking…".to_string()),
        "tool_use" => {
            let name = item.get("name")?.as_str()?;
            let arg = ARG_KEYS
                .iter()
                .find_map(|k| item["input"].get(*k)?.as_str())
                .unwrap_or_default();
            Some(clip(&format!("{name} · {}", first_line(arg))))
        }
        "text" => {
            let text = first_line(item.get("text")?.as_str()?);
            (!text.is_empty()).then(|| clip(text))
        }
        _ => None,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_reads_as_what_the_agent_is_doing() {
        let tool = serde_json::json!({"type": "tool_use", "name": "Bash",
            "input": {"command": "cargo test -p uplink-core\nand more"}});
        assert_eq!(step(&tool).unwrap(), "Bash · cargo test -p uplink-core");
        let said = serde_json::json!({"type": "text", "text": "\nAll green.\nDetails…"});
        assert_eq!(step(&said).unwrap(), "All green.");
        assert_eq!(
            step(&serde_json::json!({"type": "thinking", "thinking": "hm"})).unwrap(),
            "Thinking…"
        );
    }

    #[test]
    fn claude_names_a_folder_by_its_path() {
        let p = path(
            &Space::default(),
            Path::new("/Users/a/uplink/units/x.y"),
            "id",
        )
        .unwrap();
        assert!(p.ends_with("projects/-Users-a-uplink-units-x-y/id.jsonl"));
        let home = Space {
            name: "home".into(),
            env: [(
                CLAUDE_CONFIG_DIR.to_string(),
                "/Users/a/.claude-home".to_string(),
            )]
            .into(),
        };
        assert_eq!(
            path(&home, Path::new("/x"), "id").unwrap(),
            Path::new("/Users/a/.claude-home/projects/-x/id.jsonl")
        );
    }
}
