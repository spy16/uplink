//! What uplink needs on this machine: what of it is there, and how to get the
//! rest. It says no token and no account, so its output can go into an issue.

use std::path::Path;

use crate::config::{self, Config};
use crate::spawn::{self, Env};

// ===== public types =====

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Ok,
    /// Uplink does not work without it.
    Missing,
    /// Only a part of uplink needs it.
    Optional,
}

#[derive(Debug, Clone)]
pub struct Need {
    pub name: &'static str,
    pub standing: Standing,
    /// Which one is there, or how to get it.
    pub say: String,
}

// ===== public API =====

/// Everything, looked at now, all at once: `gh` asks GitHub.
pub fn look() -> Vec<Need> {
    let config = Config::load(None);
    let root = config.default_root();
    let env = root.as_deref().map(|r| config.space(r).env);
    let env = &env.unwrap_or_default();
    let (agent, get_agent) = match config.agent.kind.as_str() {
        "codex" => (
            "codex",
            "npm install -g @openai/codex, then codex to sign in",
        ),
        _ => (
            "claude",
            "npm install -g @anthropic-ai/claude-code, then claude to sign in",
        ),
    };
    let agent = config.agent.command.as_deref().unwrap_or(agent);
    use Standing::{Missing, Optional};
    type Ask<'a> = (&'static str, &'a str, &'a [&'a str], Standing, &'a str);
    let asks: [Ask; 8] = [
        ("tmux", "tmux", &["-V"], Missing, "brew install tmux"),
        (
            "git",
            "git",
            &["--version"],
            Missing,
            "xcode-select --install",
        ),
        (
            "git's name",
            "git",
            &["config", "user.name"],
            Missing,
            "git config --global user.name \"<name>\"",
        ),
        (
            "git's email",
            "git",
            &["config", "user.email"],
            Missing,
            "git config --global user.email <address>",
        ),
        ("gh", "gh", &["--version"], Missing, "brew install gh"),
        (
            "GitHub login",
            "gh",
            &["auth", "token"],
            Missing,
            "gh auth login",
        ),
        ("agent", agent, &["--version"], Missing, get_agent),
        (
            "uplink on PATH",
            "uplink",
            &["--version"],
            Missing,
            "ln -sf /Applications/Uplink.app/Contents/MacOS/uplink ~/.local/bin/uplink",
        ),
    ];
    let mut out: Vec<Need> = std::thread::scope(|s| {
        let asked: Vec<_> = asks
            .iter()
            .map(|ask| (ask, s.spawn(|| said(ask.1, ask.2, env))))
            .collect();
        let need = |(ask, said): (&Ask, std::thread::ScopedJoinHandle<Option<String>>)| {
            // What it says is only shown when it is a version.
            let shown = match ask.2 {
                [_] => said.join().ok().flatten().map(|s| version(&s)),
                _ => said.join().ok().flatten().map(|_| "set".to_string()),
            };
            need(ask.0, shown, ask.3, ask.4)
        };
        asked.into_iter().map(need).collect()
    });
    let base = config::base_path();
    let settings = match config::fault(&base) {
        Some(why) => Err(why),
        None if base.exists() => Ok(short(&base)),
        None => Ok("all as they come".into()),
    };
    out.push(match settings {
        Ok(say) => need("config", Some(say), Missing, ""),
        Err(why) => need("config", None, Missing, &why),
    });
    let made = root.filter(|r| crate::workspace::is_workspace(r));
    out.push(need(
        "workspace",
        made.map(|r| short(&r)),
        Missing,
        "uplink init <folder>",
    ));
    if config.plugins.get("slack") == Some(&true) {
        let s = config.slack.unwrap_or_default();
        let full = [s.bot_token, s.app_token, s.user_id]
            .iter()
            .all(Option::is_some);
        out.push(need(
            "Slack",
            full.then(|| "set up".into()),
            Optional,
            "bot_token, app_token and user_id under [slack]: docs/slack.md",
        ));
    }
    out
}

// ===== private =====

fn need(name: &'static str, got: Option<String>, lacking: Standing, get: &str) -> Need {
    let standing = if got.is_some() { Standing::Ok } else { lacking };
    Need {
        name,
        standing,
        say: got.unwrap_or_else(|| get.to_string()),
    }
}

/// The first line `program` prints, when it goes well and prints one.
fn said(program: &str, args: &[&str], env: &Env) -> Option<String> {
    let out = spawn::command(program, env).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next().unwrap_or_default().trim().to_string();
    (out.status.success() && !line.is_empty()).then_some(line)
}

/// `3.5a` of `tmux 3.5a`, `2.62.0` of `gh version 2.62.0 (2026-11-14)`.
fn version(line: &str) -> String {
    let word = line
        .split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()));
    word.unwrap_or(line).to_string()
}

/// `path` without the person's name, which their home folder carries.
fn short(path: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home) {
        Ok(rest) if !home.is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}
