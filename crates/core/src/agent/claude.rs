//! Claude Code. It writes every session to
//! `<config>/projects/<dir>/<id>.jsonl`, the TUI included, and loads hooks
//! from a settings file named on the command line.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{Agent, Hooks, cli_path, clip, first_line, tail};
use crate::session::{Launch, Space};
use crate::{Result, store, transcript};

// ===== constants =====

/// Where Claude keeps an account's settings and transcripts.
pub const CLAUDE_CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";
/// Where a published artifact lives.
const ARTIFACT_URL: &str = "https://claude.ai/artifact/";
/// Hook wiring, written per session. Gitignored — it is machine state.
const SESSIONS: &str = "sessions";
const SETTINGS: &str = "settings.json";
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

// ===== public types =====

pub struct Claude {
    command: String,
    args: Vec<String>,
    remote_control: bool,
}

// ===== public API =====

impl Claude {
    pub fn new(command: &str, args: &[String], remote_control: bool) -> Self {
        Self {
            command: command.to_string(),
            args: args.to_vec(),
            remote_control,
        }
    }

    /// Where a unit's hook settings live. Gitignored: it names absolute paths
    /// on this machine.
    pub fn settings_path(root: &Path, slug: &str) -> PathBuf {
        root.join(crate::workspace::INTERNAL)
            .join(SESSIONS)
            .join(slug)
            .join(SETTINGS)
    }
}

impl Agent for Claude {
    fn argv(&self, root: &Path, l: &Launch) -> Result<Vec<String>> {
        let (folder, mut body) = match l.hooks {
            Hooks::Unit(slug) => (slug.to_string(), hooks(root, slug)),
            Hooks::Review(id) => (
                format!("~review~{id}"),
                start_hook(root, &format!("session --review {id}")),
            ),
        };
        if let Some(theme) = crate::theme::claude_tui(&crate::config::Config::load(None).appearance)
        {
            body["theme"] = theme.into();
        }
        let settings = Claude::settings_path(root, &folder);
        store::write(&settings, &format!("{body:#}\n"))?;
        let mut argv = vec![self.command.clone()];
        argv.extend(self.args.iter().cloned());
        argv.extend(["--settings".into(), settings.display().to_string()]);
        if let Some(extra) = l.extra {
            argv.extend(["--add-dir".into(), extra.display().to_string()]);
        }
        if let Some(text) = l.instructions {
            argv.extend(["--append-system-prompt".into(), text.to_string()]);
        }
        if self.remote_control && !matches!(l.hooks, Hooks::Review(_)) {
            argv.extend([
                "--remote-control".into(),
                l.session
                    .trim_start_matches("uplink")
                    .trim_start_matches(['-', '~'])
                    .to_string(),
            ]);
        }
        if let Some(id) = l.id {
            let flag = if l.resume { "--resume" } else { "--session-id" };
            argv.extend([flag.into(), id.to_string()]);
        }
        if let Some(prompt) = l.prompt {
            argv.extend(["--".into(), prompt.to_string()]);
        }
        Ok(argv)
    }

    fn picks_id(&self) -> bool {
        true
    }

    fn streams(&self) -> bool {
        true
    }

    fn transcript(&self, space: &Space, dir: &Path, id: &str) -> Option<PathBuf> {
        Some(
            self.transcripts(space)?
                .join(folder(dir))
                .join(format!("{id}.jsonl")),
        )
    }

    fn activity(&self, transcript: &Path) -> Option<String> {
        let raw = tail(transcript).ok()?;
        // The tail is padded with bookkeeping entries — walk back to the last
        // one that says something.
        raw.lines().rev().find_map(|line| {
            let v: Value = serde_json::from_str(line).ok()?;
            if v.get("type")?.as_str()? != "assistant" {
                return None;
            }
            // The latest entry decides: if the agent is thinking, that is what
            // it is doing, not whatever it said before.
            step(v["message"]["content"].as_array()?.last()?)
        })
    }

    fn interrupted(&self, transcript: &Path) -> bool {
        tail(transcript).is_ok_and(|raw| stopped(&raw))
    }

    fn artifacts(&self, transcript: &Path) -> Vec<(String, String)> {
        let Ok(raw) = std::fs::read_to_string(transcript) else {
            return Vec::new();
        };
        let mut out: Vec<(String, String)> = Vec::new();
        for line in raw.lines().filter(|l| l.contains(ARTIFACT_URL)) {
            let Some((title, url)) = artifact(line) else {
                continue;
            };
            match out.iter_mut().find(|(_, u)| *u == url) {
                Some(seen) => seen.0 = title,
                None => out.push((title, url)),
            }
        }
        out
    }

    fn transcripts(&self, space: &Space) -> Option<PathBuf> {
        let own = space.env.get(CLAUDE_CONFIG_DIR).map(PathBuf::from);
        let config = match (own, std::env::var_os(CLAUDE_CONFIG_DIR)) {
            (Some(dir), _) => dir,
            (None, Some(dir)) => PathBuf::from(dir),
            (None, None) => PathBuf::from(std::env::var_os("HOME")?).join(".claude"),
        };
        Some(config.join("projects"))
    }

    fn unit_of(&self, path: &Path, units: &Path) -> Option<String> {
        let prefix = format!("{}-", folder(units));
        let name = path.components().find_map(|c| {
            let c = c.as_os_str().to_str()?;
            c.strip_prefix(&prefix)
        })?;
        Some(name.to_string())
    }

    fn instructions(&self) -> &'static str {
        "CLAUDE.md"
    }

    fn skills_dir(&self) -> &'static str {
        ".claude/skills"
    }
}

// ===== private =====

/// Claude's folder name for a working directory: every character that is not
/// a letter or digit becomes `-`, after symlinks are resolved.
fn folder(dir: &Path) -> String {
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    dir.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn start_hook(root: &Path, args: &str) -> Value {
    serde_json::json!({"hooks": {"SessionStart": [{"hooks": [{
        "type": "command",
        "command": format!("{} --root {} {args}", cli_path(), root.display()),
    }]}]}})
}

/// Hooks that keep the unit's phase honest: mid-turn, at its prompt, or on a
/// dialog. Tool hooks are what notice a dialog was answered — nothing fires
/// for the answer itself.
fn hooks(root: &Path, slug: &str) -> Value {
    let exe = cli_path();
    let turn = |phase: &str, matcher: Option<&str>| {
        let mut entry = serde_json::json!({"hooks": [{
            "type": "command",
            "command": format!("{exe} --root {} turn {slug} {phase}", root.display()),
        }]});
        if let Some(m) = matcher {
            entry["matcher"] = m.into();
        }
        entry
    };
    serde_json::json!({"hooks": {
        "UserPromptSubmit": [turn("agent", None)],
        "PreToolUse": [turn("agent", None)],
        "PostToolUse": [turn("agent", None)],
        "PostToolUseFailure": [turn("agent", None)],
        "SessionStart": [turn("you", None)],
        "PermissionRequest": [turn("asking", None)],
        "Notification": [
            turn("asking", Some("permission_prompt")),
            turn("asking", Some("elicitation_dialog")),
            turn("you", Some("idle_prompt")),
        ],
        "Stop": [turn("you", None)],
        "StopFailure": [turn("you", None)],
    }})
}

/// Whether the last message in `raw` says that the person stopped the turn.
fn stopped(raw: &str) -> bool {
    raw.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| matches!(v["type"].as_str(), Some("user" | "assistant")) && v["isMeta"] != true)
        .is_some_and(|v| {
            let blocks = v["message"]["content"].as_array();
            v["type"] == "user"
                && blocks.into_iter().flatten().any(|b| {
                    b["text"]
                        .as_str()
                        .is_some_and(|t| t.starts_with(transcript::STOPPED))
                })
        })
}

/// The artifact an Artifact tool call published or read, from its
/// transcript entry.
fn artifact(line: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(line).ok()?;
    let result = v.get("toolUseResult")?;
    let url = result.get("url")?.as_str()?;
    let title = result.get("title")?.as_str()?;
    url.starts_with(ARTIFACT_URL)
        .then(|| (title.to_string(), url.to_string()))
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
    fn artifacts_come_from_artifact_results_once_each() {
        let dir = std::env::temp_dir().join(format!("uplink-artifacts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let entry = |title: &str, url: &str| {
            serde_json::json!({"type": "user", "toolUseResult": {"url": url, "title": title}})
                .to_string()
        };
        let lines = [
            entry("Plan", "https://claude.ai/artifact/A"),
            entry("Repo", "https://github.com/x/y"),
            r#"{"type":"assistant","message":{"content":"see https://claude.ai/artifact/B"}}"#
                .to_string(),
            entry("Plan v2", "https://claude.ai/artifact/A"),
            entry("Chart", "https://claude.ai/artifact/C"),
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let got = Claude::new("claude", &[], false).artifacts(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        let url = |id: &str| format!("{ARTIFACT_URL}{id}");
        assert_eq!(
            got,
            [
                ("Plan v2".to_string(), url("A")),
                ("Chart".to_string(), url("C"))
            ]
        );
    }

    #[test]
    fn a_stopped_turn_is_one_nothing_was_said_after() {
        let entry = |kind: &str, content: Value| {
            serde_json::json!({"type": kind, "message": {"content": content}}).to_string()
        };
        let text = |t: &str| serde_json::json!([{"type": "text", "text": t}]);
        let stop = entry("user", text("[Request interrupted by user for tool use]"));
        let end = r#"{"type":"system","subtype":"turn_duration"}"#.to_string();
        let asked = entry("user", "go on".into());
        let says = entry("assistant", text("[Request interrupted by user]"));
        assert!(stopped(&[asked.clone(), stop.clone(), end].join("\n")));
        assert!(!stopped(&[stop.clone(), asked].join("\n")));
        assert!(!stopped(&[stop, says].join("\n")));
    }

    #[test]
    fn claude_names_a_folder_by_its_path() {
        let claude = Claude::new("claude", &[], false);
        let p = claude
            .transcript(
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
            claude.transcript(&home, Path::new("/x"), "id").unwrap(),
            Path::new("/Users/a/.claude-home/projects/-x/id.jsonl")
        );
    }

    #[test]
    fn hooks_are_valid_json_and_report_every_phase() {
        let root = std::env::temp_dir().join(format!("uplink-hooks-{}", std::process::id()));
        let v = hooks(&root, "login-loop");
        let cmd = |event: &str, i: usize| {
            v["hooks"][event][i]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert!(cmd("PermissionRequest", 0).ends_with("turn login-loop asking"));
        assert!(cmd("Stop", 0).ends_with("turn login-loop you"));
        assert_eq!(v["hooks"]["Notification"][2]["matcher"], "idle_prompt");
        std::fs::remove_dir_all(&root).ok();
    }
}
