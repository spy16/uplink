//! The one place a child process is built. Everything a workspace runs —
//! tmux, git, gh, a timed command's shell — gets the login shell's environment
//! with that workspace's `env` over it, so its Claude account and GitHub
//! login are the ones that apply.

use std::collections::BTreeMap;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Variables a workspace sets on everything it runs.
pub type Env = BTreeMap<String, String>;

pub fn command(program: &str, env: &Env) -> Command {
    let mut cmd = Command::new(program);
    cmd.envs(login_env()).envs(env);
    cmd
}

/// What [`command`] sets, for a process something else spawns: the app's
/// terminals.
pub fn environment(env: &Env) -> Env {
    let mut all = login_env().clone();
    all.extend(env.clone());
    all
}

/// An app opened from Finder inherits launchd's bare environment: no
/// Homebrew on `PATH`, no shell profile. A terminal already has the login
/// environment, so it is read only when there is no `TERM`.
fn login_env() -> &'static Env {
    static ENV: OnceLock<Env> = OnceLock::new();
    ENV.get_or_init(|| {
        if std::env::var_os("TERM").is_some() {
            return Env::new();
        }
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let Ok(out) = Command::new(shell)
            .args(["-l", "-c", "env -0"])
            .stdin(Stdio::null())
            .output()
        else {
            return Env::new();
        };
        out.stdout
            .split(|b| *b == 0)
            .filter_map(|kv| {
                let kv = String::from_utf8_lossy(kv);
                let (k, v) = kv.split_once('=')?;
                Some((k.to_string(), v.to_string()))
            })
            .collect()
    })
}
