//! GitHub's API over HTTPS, as whoever the workspace's token belongs to.
//!
//! The token is the `GH_TOKEN` or `GITHUB_TOKEN` that `gh` would see, else
//! what `gh auth token` prints, so `gh`'s login and its SSO grants apply.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::spawn::{self, Env};
use crate::{Error, Result};

// ===== constants =====

const API: &str = "https://api.github.com";
const CONNECT: Duration = Duration::from_secs(10);
const REQUEST: Duration = Duration::from_secs(30);
/// The wait before each retry of a read.
const BACKOFF: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];
const TOKEN_VARS: [&str; 2] = ["GH_TOKEN", "GITHUB_TOKEN"];

static TOKENS: Mutex<BTreeMap<Env, String>> = Mutex::new(BTreeMap::new());
static VIEWERS: Mutex<BTreeMap<Env, String>> = Mutex::new(BTreeMap::new());

// ===== public types =====

/// What GitHub answered.
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
}

// ===== public API =====

/// One request to `path` under the API: a POST of `body`, else a GET. `Err`
/// says why no answer arrived. A 401 gets a fresh token and one more try.
pub fn send(path: &str, body: Option<&Value>, env: &Env) -> std::result::Result<Reply, String> {
    let reply = once(path, body, &token(env)?)?;
    if reply.status != 401 {
        return Ok(reply);
    }
    TOKENS.lock().map_err(|e| e.to_string())?.remove(env);
    once(path, body, &token(env)?)
}

/// A request that changes nothing, so it is retried when no answer arrives or
/// GitHub's front end gives up (502, 503, 504). Any other status but 2xx is an
/// error.
pub fn read(path: &str, body: Option<&Value>, env: &Env) -> Result<Value> {
    let mut waits = BACKOFF.iter();
    loop {
        let lost = match send(path, body, env) {
            Ok(r) if r.ok() => return Ok(r.body),
            Ok(r) if !matches!(r.status, 502..=504) => return Err(r.error(path)),
            Ok(r) => r.reason(),
            Err(e) => e,
        };
        match waits.next() {
            Some(wait) => std::thread::sleep(*wait),
            None => return Err(Error::Github(format!("{path}: {lost}"))),
        }
    }
}

/// A GraphQL query. GitHub answers a query that half failed with `data` and
/// `errors` both, so the caller reads `errors`.
pub fn graphql(query: &str, env: &Env) -> Result<Value> {
    read(
        "/graphql",
        Some(&serde_json::json!({ "query": query })),
        env,
    )
}

/// The login the token belongs to, asked once per process.
pub fn viewer(env: &Env) -> Result<String> {
    if let Some(v) = VIEWERS.lock().ok().and_then(|m| m.get(env).cloned()) {
        return Ok(v);
    }
    let login = read("/user", None, env)?["login"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if login.is_empty() {
        return Err(Error::Github("/user names no login".into()));
    }
    if let Ok(mut m) = VIEWERS.lock() {
        m.insert(env.clone(), login.clone());
    }
    Ok(login)
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn error(&self, path: &str) -> Error {
        Error::Github(format!("{path}: {}", self.reason()))
    }

    /// GitHub's reason, from the body: its message and each error's.
    pub fn reason(&self) -> String {
        let reasons: Vec<&str> = self.body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e.as_str().or(e["message"].as_str()))
            .collect();
        match (self.body["message"].as_str(), reasons.is_empty()) {
            (Some(m), true) => m.to_string(),
            (Some(m), false) => format!("{m}: {}", reasons.join("; ")),
            (None, _) => format!("HTTP {}", self.status),
        }
    }
}

// ===== private =====

fn once(path: &str, body: Option<&Value>, token: &str) -> std::result::Result<Reply, String> {
    let url = format!("{API}{path}");
    let auth = format!("Bearer {token}");
    let sent = match body {
        Some(b) => agent()
            .post(&url)
            .header("Authorization", &auth)
            .header("Accept", "application/vnd.github+json")
            .header("Content-Type", "application/json")
            .send(b.to_string()),
        None => agent()
            .get(&url)
            .header("Authorization", &auth)
            .header("Accept", "application/vnd.github+json")
            .call(),
    };
    let mut resp = sent.map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let text = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    Ok(Reply {
        status,
        body: serde_json::from_str(&text).unwrap_or(Value::Null),
    })
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_connect(Some(CONNECT))
            .timeout_global(Some(REQUEST))
            .http_status_as_error(false)
            .user_agent("uplink")
            .build()
            .into()
    })
}

/// The variables first, as `gh` reads them: the workspace's, the login
/// shell's, then this process's.
fn token(env: &Env) -> std::result::Result<String, String> {
    let mut tokens = TOKENS.lock().map_err(|e| e.to_string())?;
    if let Some(t) = tokens.get(env) {
        return Ok(t.clone());
    }
    let all = spawn::environment(env);
    let from_env = TOKEN_VARS.iter().find_map(|k| {
        all.get(*k)
            .cloned()
            .or_else(|| std::env::var(k).ok())
            .filter(|t| !t.trim().is_empty())
    });
    let token = match from_env {
        Some(t) => t,
        None => {
            let out = spawn::command("gh", env)
                .args(["auth", "token"])
                .output()
                .map_err(|e| format!("gh auth token: {e}"))?;
            let t = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !out.status.success() || t.is_empty() {
                return Err(format!(
                    "no GH_TOKEN, and gh auth token: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            t
        }
    };
    tokens.insert(env.clone(), token.clone());
    Ok(token)
}
