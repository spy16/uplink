//! OpenAI's Codex CLI. Hooks are given per session as `-c` overrides, and
//! Codex asks the person to trust each hook before it runs, remembering the
//! answer by the command's text. So every session in a workspace carries the
//! same commands, and a hook finds its session from [`super::SESSION_ENV`].
//!
//! Codex names a new conversation itself (a UUIDv7) and reports it to the
//! SessionStart hook; it writes it to
//! `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-<local time>-<id>.jsonl`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

use super::{Agent, Hooks, cli_path, clip, first_line, tail};
use crate::Result;
use crate::session::{Launch, Space};

// ===== constants =====

/// Where Codex keeps an account's config and sessions.
pub const CODEX_HOME: &str = "CODEX_HOME";
/// Each Codex hook event, and the phase it reports.
const UNIT_HOOKS: [(&str, &str); 7] = [
    ("SessionStart", "you"),
    ("UserPromptSubmit", "agent"),
    ("PreToolUse", "agent"),
    ("PostToolUse", "agent"),
    ("PermissionRequest", "asking"),
    ("Stop", "you"),
    ("Interrupt", "you"),
];
/// A tool's most telling argument, first match wins.
const ARG_KEYS: [&str; 5] = ["cmd", "command", "path", "query", "url"];
const DAY_MS: i64 = 86_400_000;

// ===== public types =====

pub struct Codex {
    command: String,
    args: Vec<String>,
    /// Which unit each transcript seen belongs to, read once from its first
    /// line.
    owners: Mutex<HashMap<PathBuf, Option<String>>>,
}

// ===== public API =====

impl Codex {
    pub fn new(command: &str, args: &[String]) -> Self {
        Self {
            command: command.to_string(),
            args: args.to_vec(),
            owners: Mutex::default(),
        }
    }
}

impl Agent for Codex {
    fn argv(&self, root: &Path, l: &Launch) -> Result<Vec<String>> {
        let hooks: &[(&str, &str)] = match l.hooks {
            Hooks::Unit(_) => &UNIT_HOOKS,
            Hooks::Control | Hooks::Review(_) => &UNIT_HOOKS[..1],
        };
        let exe = cli_path();
        // Codex refuses `--add-dir` in a read-only sandbox, which is what an
        // untrusted folder gets. First, so the configured args override it.
        let mut argv = vec![
            self.command.clone(),
            "-c".into(),
            "sandbox_mode=\"workspace-write\"".into(),
        ];
        argv.extend(self.args.iter().cloned());
        for (event, phase) in hooks {
            let command = format!("{exe} --root {} hook {phase}", root.display());
            argv.extend([
                "-c".into(),
                format!(
                    "hooks.{event}=[{{hooks=[{{type=\"command\",command={}}}]}}]",
                    toml_str(&command)
                ),
            ]);
        }
        if let Some(extra) = l.extra {
            argv.extend(["--add-dir".into(), extra.display().to_string()]);
        }
        if let Some(text) = l.instructions {
            argv.extend([
                "-c".into(),
                format!("developer_instructions={}", toml_str(text)),
            ]);
        }
        if let (true, Some(id)) = (l.resume, l.id) {
            argv.extend(["resume".into(), id.to_string()]);
        }
        if let Some(prompt) = l.prompt {
            argv.extend(["--".into(), prompt.to_string()]);
        }
        Ok(argv)
    }

    fn picks_id(&self) -> bool {
        false
    }

    fn transcript(&self, space: &Space, _dir: &Path, id: &str) -> Option<PathBuf> {
        let sessions = self.transcripts(space)?;
        let ms = v7_ms(id)?;
        let suffix = format!("-{id}.jsonl");
        // The folder is the local date it was written, a moment after the id
        // was made.
        [ms, ms + DAY_MS].into_iter().find_map(|t| {
            let (y, m, d, _, _) = crate::time::civil_local(t);
            let day = sessions.join(format!("{y:04}/{m:02}/{d:02}"));
            std::fs::read_dir(day).ok()?.flatten().find_map(|e| {
                let name = e.file_name();
                name.to_str()?.ends_with(&suffix).then(|| e.path())
            })
        })
    }

    fn activity(&self, transcript: &Path) -> Option<String> {
        let raw = tail(transcript).ok()?;
        raw.lines().rev().find_map(|line| {
            let v: Value = serde_json::from_str(line).ok()?;
            if v.get("type")?.as_str()? != "response_item" {
                return None;
            }
            step(&v["payload"])
        })
    }

    fn transcripts(&self, space: &Space) -> Option<PathBuf> {
        let own = space.env.get(CODEX_HOME).map(PathBuf::from);
        let home = match (own, std::env::var_os(CODEX_HOME)) {
            (Some(dir), _) => dir,
            (None, Some(dir)) => PathBuf::from(dir),
            (None, None) => PathBuf::from(std::env::var_os("HOME")?).join(".codex"),
        };
        Some(home.join("sessions"))
    }

    fn unit_of(&self, path: &Path, units: &Path) -> Option<String> {
        if path.extension().is_none_or(|e| e != "jsonl") {
            return None;
        }
        let mut owners = self.owners.lock().ok()?;
        if let Some(owner) = owners.get(path) {
            return owner.clone();
        }
        let owner = cwd(path).and_then(|cwd| {
            let units = std::fs::canonicalize(units).unwrap_or_else(|_| units.to_path_buf());
            let rest = cwd.strip_prefix(units).ok()?;
            Some(rest.components().next()?.as_os_str().to_str()?.to_string())
        });
        // A file still being created has no first line yet: ask again next time.
        if owner.is_some() {
            owners.insert(path.to_path_buf(), owner.clone());
        }
        owner
    }

    fn instructions(&self) -> &'static str {
        "AGENTS.md"
    }

    fn skills_dir(&self) -> &'static str {
        ".agents/skills"
    }
}

// ===== private =====

/// A TOML basic string, so an override's value is never read as anything
/// else.
fn toml_str(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

/// The Unix time in ms a UUIDv7 carries in its first 48 bits.
fn v7_ms(id: &str) -> Option<i64> {
    let hex: String = id.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || hex.as_bytes()[12] != b'7' {
        return None;
    }
    i64::from_str_radix(&hex[..12], 16).ok()
}

/// The working directory a transcript's `session_meta` line names.
fn cwd(path: &Path) -> Option<PathBuf> {
    let mut line = String::new();
    BufReader::new(std::fs::File::open(path).ok()?)
        .read_line(&mut line)
        .ok()?;
    let v: Value = serde_json::from_str(&line).ok()?;
    let cwd = PathBuf::from(v["payload"]["cwd"].as_str()?);
    Some(std::fs::canonicalize(&cwd).unwrap_or(cwd))
}

/// One `response_item` as a status line. Tool output and the person's input
/// say nothing about what the agent is doing, so they pass.
fn step(item: &Value) -> Option<String> {
    match item.get("type")?.as_str()? {
        "reasoning" => Some("Thinking…".to_string()),
        "custom_tool_call" => Some(call(
            item.get("name")?.as_str()?,
            item.get("input")?.as_str()?,
        )),
        "function_call" => {
            let name = item.get("name")?.as_str()?;
            let args: Value =
                serde_json::from_str(item.get("arguments")?.as_str()?).unwrap_or_default();
            let arg = ARG_KEYS
                .iter()
                .find_map(|k| args.get(*k)?.as_str())
                .unwrap_or_default();
            Some(clip(&format!("{name} · {}", first_line(arg))))
        }
        "message" if item["role"] == "assistant" => {
            let text = item["content"].as_array()?.last()?.get("text")?.as_str()?;
            let text = first_line(text);
            (!text.is_empty()).then(|| clip(text))
        }
        _ => None,
    }
}

/// A custom tool's call. Codex's `exec` runs a script of
/// `tools.<name>({cmd: "…"})` calls, which reads as that tool and its command.
fn call(name: &str, input: &str) -> String {
    let tool = input
        .split_once("tools.")
        .and_then(|(_, rest)| rest.split_once('('))
        .map_or(name, |(tool, _)| tool);
    let arg = quoted(input, "cmd").unwrap_or_else(|| first_line(input).to_string());
    clip(&format!("{tool} · {}", first_line(&arg)))
}

/// The string after `key:` or `"key":` in a script, unescaped.
fn quoted(script: &str, key: &str) -> Option<String> {
    let at = [format!("{key}:"), format!("\"{key}\":")]
        .iter()
        .find_map(|k| script.find(k.as_str()).map(|i| i + k.len()))?;
    let rest = script[at..].trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_reads_as_what_the_agent_is_doing() {
        let exec = serde_json::json!({"type": "custom_tool_call", "name": "exec",
            "input": "const r = await tools.exec_command({\"cmd\":\"git diff --check && git status\",\"yield_time_ms\":1000});"});
        assert_eq!(
            step(&exec).unwrap(),
            "exec_command · git diff --check && git status"
        );
        let bare = serde_json::json!({"type": "custom_tool_call", "name": "exec",
            "input": "await tools.exec_command({cmd:\"touch \\\"a b\\\"\"})"});
        assert_eq!(step(&bare).unwrap(), "exec_command · touch \"a b\"");
        let said = serde_json::json!({"type": "message", "role": "assistant",
            "content": [{"type": "output_text", "text": "\nDONE\nmore"}]});
        assert_eq!(step(&said).unwrap(), "DONE");
        let theirs = serde_json::json!({"type": "message", "role": "user",
            "content": [{"type": "input_text", "text": "hi"}]});
        assert!(step(&theirs).is_none());
        assert_eq!(
            step(&serde_json::json!({"type": "reasoning"})).unwrap(),
            "Thinking…"
        );
    }

    #[test]
    fn a_v7_id_carries_its_time() {
        assert_eq!(
            v7_ms("019a1b0e-8a1c-7e20-89e4-50fbff67fdda"),
            Some(0x019a1b0e8a1c)
        );
        assert_eq!(v7_ms("6f1c2a3e-1111-4222-8333-444455556666"), None);
    }
}
