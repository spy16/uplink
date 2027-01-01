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

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use crate::agent::{Agent, Hooks, SESSION_ENV};
use crate::control;
use crate::spawn::{self, Env};
use crate::unit::Unit;
use crate::{Error, Result, store};

// ===== constants =====

/// Every tmux session uplink owns starts with this.
pub const PREFIX: &str = "uplink-";
/// Uplink's own tmux server (`tmux -L uplink`), apart from the user's.
pub const SOCKET: &str = "uplink";
/// How long to let a fresh pane settle before typing into it anyway.
const READY_POLL: Duration = Duration::from_millis(250);
/// Between keys pressed one after another.
const KEY_GAP: Duration = Duration::from_millis(120);

// ===== public types =====

/// Which workspace a session belongs to: its tmux namespace, and the
/// environment — the agent's account, the GitHub login — everything it runs
/// with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Space {
    /// Empty for the default workspace.
    pub name: String,
    pub env: Env,
}

// ===== public API =====

/// The tmux session for a unit.
pub fn name(space: &Space, slug: &str) -> String {
    if slug == control::NAME {
        return control::session(space);
    }
    match space.name.as_str() {
        "" => format!("{PREFIX}{slug}"),
        s => format!("{PREFIX}{s}~{slug}"),
    }
}

/// The slug a session belongs to in `space`, or `None` for any other session.
/// `~` cannot appear in a slug, so another space's session never matches.
pub fn slug_of<'a>(space: &Space, session: &'a str) -> Option<&'a str> {
    if session == control::session(space) {
        return Some(control::NAME);
    }
    let rest = session.strip_prefix(&name(space, ""))?;
    (!rest.contains('~')).then_some(rest)
}

pub fn alive(space: &Space, slug: &str) -> bool {
    alive_at(&name(space, slug))
}

/// Whether a tmux session of this exact name is up — for a session that is
/// not a unit's, like a review's.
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
/// The hooks go with it: without them `working` never flips, and
/// [`Unit::turn`](crate::Unit::turn) cannot tell an agent mid-turn from a
/// dispatch you owe. Wiring them is part of starting a session, not a later
/// nicety.
///
/// `resume` says whether the unit's session id names a conversation that
/// already exists or one to create. `prompt` is the opening input, given on
/// the command line so the agent submits it as it starts: nothing waits for
/// its TUI or types into it.
pub fn spawn(
    root: &Path,
    space: &Space,
    unit: &Unit,
    agent: &dyn Agent,
    resume: bool,
    instructions: Option<&str>,
    prompt: Option<&str>,
) -> Result<bool> {
    let checkouts = crate::checkout::dir(&root.join(crate::workspace::INTERNAL), &unit.slug);
    // An agent may refuse a directory it is given that does not exist.
    store::mkdir(&checkouts)?;
    let launch = Launch {
        session: &name(space, &unit.slug),
        dir: unit.workdir(),
        extra: Some(&checkouts),
        env: &space.env,
        id: unit.session().filter(|s| !s.is_empty()),
        resume,
        hooks: Hooks::Unit(&unit.slug),
        instructions,
        prompt,
    };
    spawn_at(root, &launch, agent).map_err(|detail| Error::Session {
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
    pub hooks: Hooks<'a>,
    /// A directory outside `dir` the agent may work in.
    pub extra: Option<&'a Path>,
    /// Appended to the agent's system prompt.
    pub instructions: Option<&'a str>,
    pub prompt: Option<&'a str>,
}

/// Starts a session from a [`Launch`] in workspace `root`, or does nothing if
/// it is already up. Errors come back as text so each caller can say whose
/// session failed.
pub fn spawn_at(root: &Path, l: &Launch, agent: &dyn Agent) -> std::result::Result<bool, String> {
    if alive_at(l.session) {
        return Ok(false);
    }
    let argv = agent.argv(root, l).map_err(|e| e.to_string())?;

    let dir = l.dir.display().to_string();
    let mut args = vec!["new-session", "-d", "-s", l.session, "-c", &dir];
    // A pane inherits the tmux server's environment, not the caller's, so the
    // workspace's variables have to be handed to the session itself.
    let env: Vec<String> = l
        .env
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .chain([format!("{SESSION_ENV}={}", l.session)])
        .collect();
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
    // A fullscreen agent TUI scrolls on wheel events, which tmux passes to a
    // pane only with the mouse on.
    let _ = tmux(&["set-option", "-g", "mouse", "on"]);
    // tmux reports success for having *started* the pane, so a command that
    // exits on the spot — a bad flag, a missing binary — still looks fine
    // here. Check that the session outlived its own startup, or a dispatch
    // silently does nothing.
    std::thread::sleep(READY_POLL);
    if !alive_at(l.session) {
        return Err(format!("`{}` exited immediately", argv[0]));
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
    send_with(session, &[], text)
}

/// [`send_to`] with images first. A paste that is only an image's path is
/// what makes Claude Code attach the image, so each goes in on its own.
pub fn send_with(session: &str, images: &[PathBuf], text: &str) -> std::result::Result<(), String> {
    let pane = pane(session);
    leave_copy_mode(&pane)?;
    // Named per session so two sends to different sessions cannot trade text.
    let buffer = format!("{session}-send");
    for image in images {
        paste(&pane, &buffer, &image.display().to_string())?;
        std::thread::sleep(KEY_GAP);
    }
    if !text.is_empty() {
        let text = if images.is_empty() {
            text.to_string()
        } else {
            format!(" {text}")
        };
        paste(&pane, &buffer, &text)?;
    }
    let enter = tmux(&["send-keys", "-t", &pane, "Enter"]).map_err(|e| e.to_string())?;
    if !enter.status.success() {
        return Err(String::from_utf8_lossy(&enter.stderr).trim().to_string());
    }
    Ok(())
}

/// Presses `keys` (tmux key names) in a session, apart: a TUI reads keys
/// that arrive together as one input.
pub fn press(session: &str, keys: &[String]) -> std::result::Result<(), String> {
    let pane = pane(session);
    leave_copy_mode(&pane)?;
    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            std::thread::sleep(KEY_GAP);
        }
        let out = tmux(&["send-keys", "-t", &pane, key]).map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
    }
    Ok(())
}

/// What a session's pane shows now, as text.
pub fn screen(session: &str) -> Option<String> {
    let out = tmux(&["capture-pane", "-p", "-t", &pane(session)]).ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The dialog a session's pane is on, a permission prompt or a question, as
/// the pane has it.
pub fn dialog(session: &str) -> Option<String> {
    dialog_in(&screen(session)?)
}

/// One answer a dialog lists, and the keys that give it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub keys: Vec<String>,
}

/// The answers a [`dialog`] lists: the lines around the one marked `❯` whose
/// words start in the same column.
pub fn choices(dialog: &str) -> Vec<Choice> {
    let column = |l: &str| l.chars().take_while(|c| *c == ' ' || *c == '❯').count();
    let lines: Vec<&str> = dialog.lines().collect();
    let Some(marked) = lines.iter().position(|l| l.trim_start().starts_with("❯ ")) else {
        return Vec::new();
    };
    let at = column(lines[marked]);
    let within = |l: &&&str| column(l) >= at;
    let above = lines[..marked].iter().rev().take_while(within).count();
    let below = lines[marked..].iter().take_while(within).count();
    let listed: Vec<usize> = (marked - above..marked + below)
        .filter(|i| column(lines[*i]) == at)
        .collect();
    let from = listed.iter().position(|i| *i == marked).unwrap_or(0);
    let choice = |(n, i): (usize, &usize)| {
        let text = lines[*i].trim_start_matches([' ', '❯']).trim_end();
        let number = text
            .split_once(". ")
            .filter(|(d, _)| d.parse::<u8>().is_ok());
        let (label, keys) = match number {
            Some((d, label)) => (label, vec![d.to_string()]),
            None => {
                let step = if n < from { "Up" } else { "Down" };
                let mut keys = vec![step.to_string(); n.abs_diff(from)];
                keys.push("Enter".into());
                (text, keys)
            }
        };
        Choice {
            label: label.to_string(),
            keys,
        }
    };
    listed.iter().enumerate().map(choice).collect()
}

/// Whether a session's agent is mid-turn, by the key that would stop it.
pub fn busy(session: &str) -> bool {
    screen(session).is_some_and(|s| s.to_lowercase().contains("esc to interrupt"))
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

/// Quotes an argv into one `sh -c` string.
pub fn shell_join(argv: &[String]) -> String {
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

// ===== private =====

/// A bare `-t name` falls back to a prefix match, so `uplink-x` would find
/// `uplink-x-y` once `uplink-x` is gone.
fn exact(session: &str) -> String {
    format!("={session}")
}

fn pane(session: &str) -> String {
    format!("={session}:")
}

/// `text` into the pane as one bracketed paste, the way a real paste arrives.
fn paste(pane: &str, buffer: &str, text: &str) -> std::result::Result<(), String> {
    use std::io::Write;

    let mut load = spawn::command("tmux", &Env::new())
        .args(["-L", SOCKET, "load-buffer", "-b", buffer, "-"])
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
    let out =
        tmux(&["paste-buffer", "-p", "-d", "-b", buffer, "-t", pane]).map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

/// An agent draws a dialog last, under a rule, with a numbered choice marked
/// or the key that cancels it at the end.
fn dialog_in(screen: &str) -> Option<String> {
    let rule = |l: &&str| l.trim_start().starts_with("───");
    let mut lines: Vec<&str> = screen
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with("╌╌╌"))
        .collect();
    while lines.last().is_some_and(rule) {
        lines.pop();
    }
    let body = &lines[lines.iter().rposition(rule).map_or(0, |i| i + 1)..];
    // The hint wraps in a narrow pane.
    let end = body[body.len().saturating_sub(2)..]
        .join(" ")
        .to_lowercase();
    let cancels = end
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .contains("esc to cancel");
    let choice = body.iter().any(|l| {
        l.trim_start()
            .strip_prefix("❯ ")
            .is_some_and(|l| l.starts_with(|c: char| c.is_ascii_digit()))
    });
    (cancels || choice).then(|| body.join("\n"))
}

/// A pane scrolled back reads send-keys as copy-mode commands.
fn leave_copy_mode(pane: &str) -> std::result::Result<(), String> {
    let mode = tmux(&["display-message", "-p", "-t", pane, "#{pane_in_mode}"])
        .map_err(|e| e.to_string())?;
    if String::from_utf8_lossy(&mode.stdout).trim() == "1" {
        let _ = tmux(&["send-keys", "-t", pane, "-X", "cancel"]);
    }
    Ok(())
}

fn tmux(args: &[&str]) -> Result<std::process::Output> {
    spawn::command("tmux", &Env::new())
        .args(["-L", SOCKET])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|source| Error::Tmux { source })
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
        assert_eq!(name(&main, "login-loop"), "uplink-login-loop");
        assert_eq!(name(&home, "login-loop"), "uplink-home~login-loop");
        assert_eq!(slug_of(&main, "uplink-login-loop"), Some("login-loop"));
        assert_eq!(slug_of(&home, "uplink-home~login-loop"), Some("login-loop"));
        assert_eq!(slug_of(&main, "uplink-home~login-loop"), None);
        assert_eq!(slug_of(&home, "uplink-login-loop"), None);
        assert_eq!(slug_of(&main, "someone-elses-session"), None);
        assert_eq!(
            attach_argv(&main, "x").join(" "),
            "tmux -L uplink attach-session -t =uplink-x"
        );
    }

    #[test]
    fn a_dialog_is_told_from_a_prompt() {
        let ask = "⏺ Same diff. Syncing.\n\
                   ──────────────────────\n \
                   Bash command\n\
                   ╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌\n \
                   ~/bin/sync api\n \
                   Do you want to proceed?\n \
                   ❯ 1. Yes\n   2. No\n\n \
                   tab to amend · esc to\n cancel\n\
                   ───────── task~api ─\n\n";
        let got = dialog_in(ask).unwrap();
        assert!(got.starts_with(" Bash command\n ~/bin/sync api"), "{got}");
        assert!(got.ends_with("cancel"), "{got}");
        let newer = ask.replace("esc to", "press q").replace("❯ 1.", "❯ 2.");
        assert!(dialog_in(&newer).is_some());

        let prompt = "❯ 1. Yes\n⏺ Running\n\
                      ───────── task~api ─\n\
                      ❯ 1. first do this\n\
                      ──────────────────────\n  \
                      ⏵⏵ auto mode on · esc to interrupt\n";
        assert_eq!(dialog_in(prompt), None);
        assert_eq!(dialog_in(""), None);
    }

    #[test]
    fn a_dialog_gives_its_choices_and_their_keys() {
        let trust = " Trust this folder?\n /w/units/x\n Files here can run code. Learn more\n \
                     ❯ No, exit\n   Yes, I trust this folder\n enter to confirm · esc to cancel";
        let got = |d: &str| -> Vec<(String, String)> {
            let each = choices(d).into_iter();
            each.map(|c| (c.label, c.keys.join(" "))).collect()
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            got(trust),
            [
                pair("No, exit", "Enter"),
                pair("Yes, I trust this folder", "Down Enter")
            ]
        );
        let resume = " This session is old.\n   1. Resume from summary\n      Faster\n \
                      ❯ 2. Resume it whole\n   3. Don't ask again\n enter to confirm";
        assert_eq!(
            got(resume),
            [
                pair("Resume from summary", "1"),
                pair("Resume it whole", "2"),
                pair("Don't ask again", "3")
            ]
        );
        assert!(got("Nothing to pick").is_empty());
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
