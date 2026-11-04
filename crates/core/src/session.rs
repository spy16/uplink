//! Agent sessions — tmux, owned by uplink.
//!
//! **One unit, one session.** The tmux session is named
//! `uplink-<space>~<slug>`, the [`Space`] being its workspace: derived, never
//! stored, so nothing can disagree about which pane belongs to which unit. The `session:` field in a unit's frontmatter is a
//! different thing — the *agent's own* id, kept so a respawn can resume the
//! same conversation and so the transcript can be linked to.
//!
//! tmux rather than a child process on purpose: the session outlives the app,
//! and `uplink attach` from any terminal is the same session the app is showing.
//! That is why [`attach_argv`] hands back a command instead of running one —
//! a library that `exec`s never returns to its caller.
//!
//! This is the one module in core that shells out. There is no trait behind
//! it, because there is one implementation and a fake would only ever test
//! the fake.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use crate::spawn::{self, Env};
use crate::unit::Unit;
use crate::{Error, Result, store};

// ===== constants =====

/// Every tmux session uplink owns starts with this.
pub const PREFIX: &str = "uplink-";
/// Uplink's own tmux server (`tmux -L uplink`), apart from the user's.
pub const SOCKET: &str = "uplink";
/// Hook wiring, written per session. Gitignored — it is machine state.
pub const SESSIONS: &str = "sessions";
const SETTINGS: &str = "settings.json";
/// Control's folder under [`SESSIONS`]: `~` keeps it apart from every slug.
const CONTROL_HOOKS: &str = "~control";
/// How long to let a fresh pane settle before typing into it anyway.
const READY_POLL: Duration = Duration::from_millis(250);

// ===== public types =====

/// What to run in a fresh pane. The agent is configuration, not something
/// uplink hardcodes, so a different CLI is a config change rather than a patch.
#[derive(Debug, Clone)]
pub struct Agent {
    pub command: String,
    pub args: Vec<String>,
    /// How this agent is told where to load hooks from. `None` means it has
    /// no such flag, and uplink then writes no hook file — there would be
    /// nothing to read it.
    pub settings_flag: Option<String>,
    /// How this agent is told to continue a previous conversation, used when
    /// the unit already carries a session id.
    pub resume_flag: Option<String>,
    /// How this agent is told which id to give a new conversation. uplink picks
    /// the id so it can resume it later; `None` means the agent cannot be
    /// told, and every start is then a fresh conversation.
    pub session_id_flag: Option<String>,
    /// How this agent is given access to a directory outside its own — the
    /// unit's checkouts. `None` means it cannot be, and is not told.
    pub add_dir_flag: Option<String>,
    /// How this agent is given instructions on top of its own system prompt.
    /// `None` means it cannot be, and control runs without them.
    pub append_prompt_flag: Option<String>,
    /// How this agent is told to take Remote Control, named after its session.
    pub remote_control_flag: Option<String>,
}

/// Which workspace a session belongs to: its tmux namespace, and the
/// environment — the Claude account, the GitHub login — everything it runs
/// with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Space {
    /// Empty for the default workspace.
    pub name: String,
    pub env: Env,
}

// ===== public API =====

impl Default for Agent {
    fn default() -> Self {
        Self {
            command: "claude".into(),
            args: Vec::new(),
            settings_flag: Some("--settings".into()),
            resume_flag: Some("--resume".into()),
            session_id_flag: Some("--session-id".into()),
            add_dir_flag: Some("--add-dir".into()),
            append_prompt_flag: Some("--append-system-prompt".into()),
            remote_control_flag: Some("--remote-control".into()),
        }
    }
}

/// The tmux session for a unit.
pub fn name(space: &Space, slug: &str) -> String {
    match space.name.as_str() {
        "" => format!("{PREFIX}{slug}"),
        s => format!("{PREFIX}{s}~{slug}"),
    }
}

/// The slug a session belongs to in `space`, or `None` for any other session.
/// `~` cannot appear in a slug, so another space's session never matches.
pub fn slug_of<'a>(space: &Space, session: &'a str) -> Option<&'a str> {
    let rest = session.strip_prefix(&name(space, ""))?;
    (!rest.contains('~')).then_some(rest)
}

pub fn alive(space: &Space, slug: &str) -> bool {
    alive_at(&name(space, slug))
}

/// Whether a tmux session of this exact name is up — for a session that is
/// not a unit's, like control's.
pub fn alive_at(session: &str) -> bool {
    tmux(&["has-session", "-t", &exact(session)])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Every live session in `space`, as slugs.
pub fn list(space: &Space) -> Vec<String> {
    let Ok(out) = tmux(&["list-sessions", "-F", "#{session_name}"]) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| slug_of(space, l.trim()))
        .map(str::to_string)
        .collect()
}

/// Starts the agent for a unit, or does nothing if it is already up.
///
/// The hook settings are written first: without them `working` never flips,
/// and [`Unit::turn`](crate::Unit::turn) cannot tell an agent mid-turn from a
/// dispatch you owe. Wiring them is part of starting a session, not a later
/// nicety.
///
/// `resume` says whether the unit's session id names a conversation that
/// already exists (`--resume`) or one to create (`--session-id`). `prompt` is
/// the opening input, given on the command line after `--` so the agent
/// submits it as it starts: nothing waits for its TUI or types into it, and a
/// prompt starting with a dash is still a prompt.
pub fn spawn(
    root: &Path,
    space: &Space,
    unit: &Unit,
    agent: &Agent,
    resume: bool,
    prompt: Option<&str>,
) -> Result<bool> {
    let settings = match agent.settings_flag {
        Some(_) => Some(write_hooks(root, &unit.slug)?),
        None => None,
    };
    let checkouts = crate::checkout::dir(&root.join(crate::workspace::INTERNAL), &unit.slug);
    // Claude Code refuses an --add-dir that does not exist.
    store::mkdir(&checkouts)?;
    let launch = Launch {
        session: &name(space, &unit.slug),
        dir: &unit.path,
        extra: Some(&checkouts),
        env: &space.env,
        id: unit.session().filter(|s| !s.is_empty()),
        resume,
        settings: settings.as_deref(),
        instructions: None,
        prompt,
    };
    spawn_at(&launch, agent).map_err(|detail| Error::Session {
        slug: unit.slug.clone(),
        detail,
    })
}

/// How to start one session, unit or not.
pub struct Launch<'a> {
    /// The tmux session's name.
    pub session: &'a str,
    pub dir: &'a Path,
    pub env: &'a Env,
    /// The conversation to create or resume, when the agent can be told one.
    pub id: Option<&'a str>,
    pub resume: bool,
    /// Hook settings to load, if any — a unit has them, control does not.
    pub settings: Option<&'a Path>,
    /// A directory outside `dir` the agent may work in.
    pub extra: Option<&'a Path>,
    /// Appended to the agent's system prompt.
    pub instructions: Option<&'a str>,
    pub prompt: Option<&'a str>,
}

/// Starts a session from a [`Launch`], or does nothing if it is already up.
/// Errors come back as text so each caller can say whose session failed.
pub fn spawn_at(l: &Launch, agent: &Agent) -> std::result::Result<bool, String> {
    if alive_at(l.session) {
        return Ok(false);
    }
    let mut argv = vec![agent.command.clone()];
    argv.extend(agent.args.iter().cloned());
    if let (Some(flag), Some(settings)) = (&agent.settings_flag, l.settings) {
        argv.push(flag.clone());
        argv.push(settings.display().to_string());
    }
    if let (Some(flag), Some(extra)) = (&agent.add_dir_flag, l.extra) {
        argv.push(flag.clone());
        argv.push(extra.display().to_string());
    }
    if let (Some(flag), Some(text)) = (&agent.append_prompt_flag, l.instructions) {
        argv.push(flag.clone());
        argv.push(text.to_string());
    }
    if let Some(flag) = &agent.remote_control_flag {
        argv.push(flag.clone());
        argv.push(
            l.session
                .trim_start_matches("uplink")
                .trim_start_matches(['-', '~'])
                .to_string(),
        );
    }
    let flag = if l.resume {
        &agent.resume_flag
    } else {
        &agent.session_id_flag
    };
    if let (Some(flag), Some(id)) = (flag, l.id) {
        argv.push(flag.clone());
        argv.push(id.to_string());
    }
    if let Some(prompt) = l.prompt {
        argv.push("--".into());
        argv.push(prompt.to_string());
    }

    let dir = l.dir.display().to_string();
    let mut args = vec!["new-session", "-d", "-s", l.session, "-c", &dir];
    // A pane inherits the tmux server's environment, not the caller's, so the
    // workspace's variables have to be handed to the session itself.
    let env: Vec<String> = l.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
    for kv in &env {
        args.extend(["-e", kv]);
    }
    // tmux refuses a command over about 16 KB, and instructions run longer:
    // the pane runs a script holding it, which removes itself.
    let script = std::env::temp_dir().join(format!("{}.sh", l.session));
    store::write(
        &script,
        &format!("rm -f -- \"$0\"\nexec {}\n", shell_join(&argv)),
    )
    .map_err(|e| e.to_string())?;
    let command = shell_join(&["sh".into(), script.display().to_string()]);
    args.push(&command);
    let out = tmux(&args).map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    // Claude's fullscreen TUI scrolls on wheel events, which tmux passes to a
    // pane only with the mouse on.
    let _ = tmux(&["set-option", "-g", "mouse", "on"]);
    // tmux reports success for having *started* the pane, so a command that
    // exits on the spot — a bad flag, a missing binary — still looks fine
    // here. Check that the session outlived its own startup, or a dispatch
    // silently does nothing.
    std::thread::sleep(READY_POLL);
    if !alive_at(l.session) {
        return Err(format!("`{}` exited immediately", agent.command));
    }
    Ok(true)
}

/// Types `text` into a live session as its next input.
///
/// A pane scrolled back is in tmux copy-mode, where send-keys is read as
/// copy-mode commands and the message is swallowed until a `q` or `y` in it
/// happens to leave the mode — so that is cancelled first. The text then goes
/// in as one bracketed paste from a buffer, the way a real paste arrives, and
/// Enter follows on its own.
pub fn send(space: &Space, slug: &str, text: &str) -> Result<()> {
    if !alive(space, slug) {
        return Err(Error::NoSession(slug.to_string()));
    }
    send_to(&name(space, slug), text).map_err(|detail| Error::Session {
        slug: slug.to_string(),
        detail,
    })
}

/// [`send`] to a session by its tmux name.
pub fn send_to(session: &str, text: &str) -> std::result::Result<(), String> {
    use std::io::Write;

    let pane = pane(session);
    let mode = tmux(&["display-message", "-p", "-t", &pane, "#{pane_in_mode}"])
        .map_err(|e| e.to_string())?;
    if String::from_utf8_lossy(&mode.stdout).trim() == "1" {
        let _ = tmux(&["send-keys", "-t", &pane, "-X", "cancel"]);
    }

    // Named per session so two sends to different sessions cannot trade text.
    let buffer = format!("{session}-send");
    let mut load = spawn::command("tmux", &Env::new())
        .args(["-L", SOCKET, "load-buffer", "-b", &buffer, "-"])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    load.stdin
        .take()
        .ok_or("tmux load-buffer has no stdin")?
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())?;
    if !load.wait().map_err(|e| e.to_string())?.success() {
        return Err("tmux load-buffer failed".into());
    }
    let paste = tmux(&["paste-buffer", "-p", "-d", "-b", &buffer, "-t", &pane])
        .map_err(|e| e.to_string())?;
    if !paste.status.success() {
        return Err(String::from_utf8_lossy(&paste.stderr).trim().to_string());
    }
    let enter = tmux(&["send-keys", "-t", &pane, "Enter"]).map_err(|e| e.to_string())?;
    if !enter.status.success() {
        return Err(String::from_utf8_lossy(&enter.stderr).trim().to_string());
    }
    Ok(())
}

/// A fresh conversation id: random v4, so uplink can name a session before the
/// agent starts and resume it by the same name later.
pub fn new_id() -> String {
    use std::io::Read;

    let mut b = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// The command that attaches a terminal to a unit's session.
///
/// Returned rather than run: attaching replaces the calling process, which a
/// library must never do to its caller. `uplink attach` execs this; the app
/// spawns a terminal around it.
pub fn attach_argv(space: &Space, slug: &str) -> Vec<String> {
    attach_argv_at(&name(space, slug))
}

pub fn attach_argv_at(session: &str) -> Vec<String> {
    vec![
        "tmux".into(),
        "-L".into(),
        SOCKET.into(),
        "attach-session".into(),
        "-t".into(),
        exact(session),
    ]
}

pub fn kill(space: &Space, slug: &str) -> Result<()> {
    kill_at(&name(space, slug));
    Ok(())
}

pub fn kill_at(session: &str) {
    let _ = tmux(&["kill-session", "-t", &exact(session)]);
}

/// The last `lines` of a session's pane — what the app shows without
/// attaching.
pub fn capture(space: &Space, slug: &str, lines: u32) -> Result<String> {
    if !alive(space, slug) {
        return Err(Error::NoSession(slug.to_string()));
    }
    // -J: a line the pane wrapped comes back as the one line it was, so a
    // search or a reader sees what was printed rather than where it broke.
    let out = tmux(&[
        "capture-pane",
        "-p",
        "-J",
        "-t",
        &pane(&name(space, slug)),
        "-S",
        &format!("-{lines}"),
    ])?;
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// The conversation a SessionStart hook's input names. `/clear` and `/resume`
/// move a session to a new conversation, and nothing else says so.
pub fn started(hook_input: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(hook_input).ok()?;
    if v["hook_event_name"] != "SessionStart" {
        return None;
    }
    v["session_id"].as_str().map(str::to_string)
}

/// Control's hooks: only SessionStart, so a restart resumes the conversation
/// it is on.
pub fn write_control_hooks(root: &Path) -> Result<std::path::PathBuf> {
    write_start_hook(root, CONTROL_HOOKS, "session")
}

/// A review session's hooks: control's, reporting to review `id`.
pub fn write_review_hooks(root: &Path, id: &str) -> Result<std::path::PathBuf> {
    write_start_hook(
        root,
        &format!("~review~{id}"),
        &format!("session --review {id}"),
    )
}

/// Where a unit's hook settings live. Gitignored: it names absolute paths on
/// this machine.
pub fn settings_path(root: &Path, slug: &str) -> std::path::PathBuf {
    root.join(crate::workspace::INTERNAL)
        .join(SESSIONS)
        .join(slug)
        .join(SETTINGS)
}

// ===== private =====

fn write_start_hook(root: &Path, folder: &str, args: &str) -> Result<std::path::PathBuf> {
    let body = serde_json::json!({"hooks": {"SessionStart": [{"hooks": [{
        "type": "command",
        "command": format!("{} --root {} {args}", cli_path(), root.display()),
    }]}]}});
    let path = settings_path(root, folder);
    store::write(&path, &format!("{body:#}\n"))?;
    Ok(path)
}

/// Hooks that keep the unit's phase honest: mid-turn, at its prompt, or on a
/// dialog. uplink never has to poll, and the file the app watches is the one
/// that changes. Tool hooks are what notice a dialog was answered — nothing
/// fires for the answer itself.
fn write_hooks(root: &Path, slug: &str) -> Result<std::path::PathBuf> {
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
    let body = serde_json::json!({"hooks": {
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
    }});
    let path = settings_path(root, slug);
    store::write(&path, &format!("{body:#}\n"))?;
    Ok(path)
}

/// The `uplink` a hook should run.
///
/// Not `current_exe`: the app writes these too, and pointing a hook at the
/// bundle's binary launches a window with arguments it ignores. A sibling of
/// whatever is running comes first so a local build uses its own cli, then
/// the name, resolved on PATH by the shell that runs the hook.
fn cli_path() -> String {
    const NAME: &str = "uplink";
    let exe = std::env::current_exe().ok();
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

/// A bare `-t name` falls back to a prefix match, so `uplink-x` would find
/// `uplink-x-y` once `uplink-x` is gone.
fn exact(session: &str) -> String {
    format!("={session}")
}

fn pane(session: &str) -> String {
    format!("={session}:")
}

fn tmux(args: &[&str]) -> Result<std::process::Output> {
    spawn::command("tmux", &Env::new())
        .args(["-L", SOCKET])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|source| Error::Tmux { source })
}

/// Quotes an argv into the single string `tmux new-session` takes as its
/// command.
fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            if a.is_empty()
                || a.chars()
                    .any(|c| c.is_whitespace() || "\"'$`\\!*?[]{}()<>|&;#~".contains(c))
            {
                format!("'{}'", a.replace('\'', r"'\''"))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        let main = Space::default();
        let home = Space {
            name: "home".into(),
            env: Env::new(),
        };
        assert_eq!(name(&main, "candle-gap"), "uplink-candle-gap");
        assert_eq!(name(&home, "candle-gap"), "uplink-home~candle-gap");
        assert_eq!(slug_of(&main, "uplink-candle-gap"), Some("candle-gap"));
        assert_eq!(slug_of(&home, "uplink-home~candle-gap"), Some("candle-gap"));
        assert_eq!(slug_of(&main, "uplink-home~candle-gap"), None);
        assert_eq!(slug_of(&home, "uplink-candle-gap"), None);
        assert_eq!(slug_of(&main, "someone-elses-session"), None);
        assert_eq!(
            attach_argv(&main, "x").join(" "),
            "tmux -L uplink attach-session -t =uplink-x"
        );
    }

    #[test]
    fn hooks_are_valid_json_and_report_every_phase() {
        let root = std::env::temp_dir().join(format!("uplink-hooks-{}", std::process::id()));
        let path = write_hooks(&root, "candle-gap").unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let cmd = |event: &str, i: usize| {
            v["hooks"][event][i]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert!(cmd("PermissionRequest", 0).ends_with("turn candle-gap asking"));
        assert!(cmd("Stop", 0).ends_with("turn candle-gap you"));
        assert_eq!(v["hooks"]["Notification"][2]["matcher"], "idle_prompt");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_agent_command_survives_the_shell() {
        let argv = vec![
            "claude".to_string(),
            "--append-system-prompt".to_string(),
            "you're on it; don't ask $USER".to_string(),
        ];
        assert_eq!(
            shell_join(&argv),
            r#"claude --append-system-prompt 'you'\''re on it; don'\''t ask $USER'"#
        );
    }
}
