//! Two layers, merged per leaf key.
//!
//! ```text
//! ~/.uplink/config.toml        machine-local, never committed — secrets, paths,
//!                           and the pointer to your workspace
//! <root>/.uplink/config.toml   committed — behaviour worth versioning
//! ```
//!
//! The workspace layer wins, because the two barely overlap: one holds
//! secrets and machine paths, the other holds behaviour. Some keys can only
//! ever come from the base layer, and a committed file that tries is ignored
//! with a warning rather than obeyed:
//!
//! - **secrets**, so the first person to edit the tracked file cannot commit a
//!   token,
//! - **`workspace`**, because it is the thing that *locates* the tracked file,
//! - **`paths`** and **`workspaces`**, because a location is true of a
//!   machine, not of a repository,
//! - **`appearance`**, because a look is one person's taste.
//!
//! A toggle flipped in the UI writes to the base layer too. Flipping a switch
//! should not produce a commit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::agent;
use crate::auto::Auto;
use crate::session::Space;
use crate::{Result, Workspace, time};

// ===== constants =====

/// Under the user's home.
pub const BASE_DIR: &str = ".uplink";
pub const FILE: &str = "config.toml";
/// Points `uplink` at a workspace from anywhere.
pub const ENV_ROOT: &str = "UPLINK_WORKSPACE";
const DEFAULT_TICK_MS: i64 = 30_000;
const MIN_TICK_MS: i64 = 5_000;
/// Keys the committed layer may not set.
const BASE_ONLY: &[&str] = &[
    "workspace",
    "workspaces",
    "slack",
    "paths",
    "appearance",
    "hotkey",
];

// ===== public types =====

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The default workspace: a name under `[workspaces]`, or a path. The app
    /// opens on it, and `uplink` uses it when you are not standing inside one.
    pub workspace: Option<PathBuf>,
    /// Every workspace the app can switch to, by name.
    pub workspaces: BTreeMap<String, Entry>,
    pub agent: AgentConfig,
    pub github: Github,
    pub reviews: Reviews,
    pub slack: Option<Slack>,
    pub paths: BTreeMap<String, String>,
    /// The heading vocabulary this workspace's files are read with.
    pub headings: Headings,
    pub sched: Sched,
    pub git: Git,
    pub releases: Releases,
    /// Plugins switched on or off by id; one left out keeps its own default.
    pub plugins: BTreeMap<String, bool>,
    /// How the app looks; the app reads it, so its shape lives there.
    pub appearance: toml::Table,
    /// A chord, `cmd-shift-u`, that shows or hides the app from any app.
    pub hotkey: Option<String>,
    /// Anything a committed layer tried to set that it may not. Reported, not
    /// obeyed.
    #[serde(skip)]
    pub refused: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    /// `claude` or `codex`.
    pub kind: String,
    /// The binary, when it is not the kind's own name on PATH.
    pub command: Option<String>,
    /// Passed before anything uplink adds.
    pub args: Vec<String>,
    /// Whether the app shows a session as a stream, besides its terminal.
    pub stream: bool,
    /// Start Claude sessions with Remote Control, reachable from claude.ai.
    pub remote_control: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub root: PathBuf,
    /// Set on everything this workspace runs: `CLAUDE_CONFIG_DIR` or
    /// `CODEX_HOME` picks the agent's account, `GH_CONFIG_DIR` the GitHub
    /// login. A leading `~/` is expanded.
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Github {
    pub org: Option<String>,
    pub poll_secs: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Reviews {
    /// The first review and its re-reviews: no round starts past it.
    pub max_rounds: u32,
    /// The review loop; off while absent.
    pub auto: Option<Auto>,
    /// Hand review comments, failing checks and merges on a unit's PRs to its
    /// agent. A comment is untrusted text the agent then reads.
    pub feedback: bool,
    /// DM a card for each draft raised to you, with `[plugins] slack`.
    pub slack: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Slack {
    pub bot_token: Option<String>,
    pub app_token: Option<String>,
    pub user_id: Option<String>,
    /// The unit that hears tags and DMs in threads no unit watches; control
    /// when absent, and then only the person's.
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Git {
    /// How often the app commits the workspace, rebases it on its upstream
    /// and pushes it (`15m`). Off while absent.
    pub sync: Option<String>,
}

/// What a release goes through.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Releases {
    /// Where it stops between its merge and its monitoring, in order.
    pub steps: Vec<String>,
    /// The step that puts it live, when monitoring begins: `prod`, else the
    /// last one.
    pub live: Option<String>,
    /// When nothing is to go live. Shown, not enforced.
    pub shut: Option<Shut>,
}

/// The same hours on some days of the week, in local time.
#[derive(Debug, Clone, Deserialize)]
pub struct Shut {
    #[serde(deserialize_with = "minutes")]
    pub from: i64,
    #[serde(deserialize_with = "minutes")]
    pub until: i64,
    /// `mon`; Monday to Friday without.
    #[serde(default = "workdays")]
    pub days: Vec<String>,
    /// Days it does not hold on, as `2027-01-26`.
    #[serde(default)]
    pub except: Vec<String>,
    /// `Market open`.
    #[serde(default)]
    pub why: String,
}

/// How the app drives what is timed.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Sched {
    /// How often the app runs a pass (`30s`,
    /// `1m`). Shorter means less lateness, not finer cron: cron still resolves
    /// to the minute.
    pub tick: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Headings {
    pub tasks: Vec<String>,
    pub prs: Vec<String>,
    pub notes: Vec<String>,
}

// ===== public API =====

impl Default for Releases {
    fn default() -> Self {
        let steps = ["merged", "tagged", "image", "staging", "prod", "ticket"];
        Self {
            steps: steps.map(str::to_string).to_vec(),
            live: None,
            shut: None,
        }
    }
}

impl Releases {
    pub fn live(&self) -> &str {
        let prod = || self.steps.iter().find(|s| *s == "prod");
        let live = self.live.as_ref().or_else(prod).or(self.steps.last());
        live.map_or("", String::as_str)
    }
}

impl Shut {
    /// When it opens again, if it is shut at `now`.
    pub fn until(&self, now: i64) -> Option<i64> {
        const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
        let day = DAYS[time::weekday_local(now) as usize];
        let (y, m, d, ..) = time::civil_local(now);
        let start = time::day_start_local(now);
        let held = self.days.iter().any(|d| d.eq_ignore_ascii_case(day))
            && !self.except.contains(&format!("{y}-{m:02}-{d:02}"))
            && (self.from..self.until).contains(&((now - start) / 60_000));
        held.then_some(start + self.until * 60_000)
    }
}

impl Default for Sched {
    fn default() -> Self {
        Self { tick: "30s".into() }
    }
}

impl Default for Reviews {
    fn default() -> Self {
        Self {
            max_rounds: 4,
            auto: None,
            feedback: false,
            slack: true,
        }
    }
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            kind: "claude".into(),
            command: None,
            args: Vec::new(),
            stream: true,
            remote_control: false,
        }
    }
}

impl Config {
    /// Both layers, merged. A missing or unparsable file is an empty layer,
    /// and a value of the wrong type empties both; either is reported on
    /// stderr.
    pub fn load(root: Option<&Path>) -> Self {
        let base = read(&base_path());
        let mut refused = Vec::new();
        let ws = root
            .map(|r| {
                let mut v = read(&r.join(crate::workspace::INTERNAL).join(FILE));
                for key in BASE_ONLY {
                    if v.remove(*key).is_some() {
                        refused.push((*key).to_string());
                    }
                }
                v
            })
            .unwrap_or_default();

        let mut merged = base;
        merge(&mut merged, ws);
        let mut cfg: Config = toml::Value::Table(merged).try_into().unwrap_or_else(|e| {
            eprintln!("uplink: config ignored: {e}");
            Config::default()
        });
        cfg.refused = refused;
        cfg
    }

    /// The workspace at `root`, opened with this config.
    pub fn open(&self, root: &Path) -> Result<Workspace> {
        Ok(Workspace::open(root)?
            .with_config(self.md())
            .with_agent(agent::from_config(
                &self.agent.kind,
                self.agent.command.as_deref(),
                &self.agent.args,
                self.agent.remote_control,
            ))
            .with_github(self.github.clone())
            .with_reviews(self.reviews.clone())
            .with_git(self.git.clone())
            .with_releases(self.releases.clone())
            .with_space(self.space(root))
            .with_clones(
                self.paths
                    .iter()
                    .map(|(repo, p)| (repo.clone(), expand(Path::new(p))))
                    .collect(),
            )
            .with_plugins(self.plugins.clone()))
    }

    /// Named after the workspace, whichever is the default, so a session's
    /// name never changes with the config.
    pub fn space(&self, root: &Path) -> Space {
        let entry = self.workspaces.iter().find(|(_, e)| same(&e.root, root));
        let name = entry.map_or_else(|| basename(root), |(name, _)| name.clone());
        Space {
            name: name.replace(['.', ':', '~'], "_"),
            env: entry
                .map(|(_, e)| {
                    e.env
                        .iter()
                        .map(|(k, v)| (k.clone(), expand(Path::new(v)).display().to_string()))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// Every workspace by display name, the default first.
    pub fn workspaces(&self) -> Vec<(String, PathBuf)> {
        let mut all: Vec<(String, PathBuf)> = self
            .workspaces
            .iter()
            .map(|(name, e)| (name.clone(), expand(&e.root)))
            .collect();
        if let Some(w) = self.default_root() {
            match all.iter().position(|(_, r)| same(r, &w)) {
                Some(i) => all[..=i].rotate_right(1),
                None => all.insert(0, (basename(&w), w)),
            }
        }
        all
    }

    /// Where `workspace` points: the root of the workspace it names, else the
    /// path it is.
    pub fn default_root(&self) -> Option<PathBuf> {
        let w = self.workspace.as_deref()?;
        let named = w.to_str().and_then(|n| self.workspaces.get(n));
        Some(named.map_or_else(|| expand(w), |e| expand(&e.root)))
    }

    /// How long the app waits between passes. An unreadable value keeps the
    /// default rather than stopping the schedule, and anything under
    /// `MIN_TICK` is raised to it — a tick that never sleeps is a busy loop.
    pub fn tick_every(&self) -> std::time::Duration {
        let ms = crate::schedule::duration(self.sched.tick.trim())
            .unwrap_or(DEFAULT_TICK_MS)
            .max(MIN_TICK_MS);
        std::time::Duration::from_millis(ms as u64)
    }

    /// The uplink-md vocabulary, falling back to its defaults for any list left
    /// unset.
    pub fn md(&self) -> uplink_md::Config {
        let mut c = uplink_md::Config::default();
        if !self.headings.tasks.is_empty() {
            c = c.with_tasks(self.headings.tasks.clone());
        }
        if !self.headings.prs.is_empty() {
            c = c.with_prs(self.headings.prs.clone());
        }
        if !self.headings.notes.is_empty() {
            c = c.with_notes(self.headings.notes.clone());
        }
        c
    }

    /// Where a unit's PR links point.
    pub fn pr_url(&self, repo: &str, number: u32) -> Option<String> {
        let org = self.github.org.as_deref()?;
        let path = if repo.contains('/') {
            repo.to_string()
        } else {
            format!("{org}/{repo}")
        };
        Some(format!("https://github.com/{path}/pull/{number}"))
    }
}

/// `~/.uplink/config.toml`.
pub fn base_path() -> PathBuf {
    home().join(BASE_DIR).join(FILE)
}

/// Which workspace to act on: an explicit flag, then the environment, then
/// the one you are standing in, then the one configured. Standing inside a
/// workspace always beats the configured default.
pub fn resolve_root(flag: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = flag {
        return Some(expand(p));
    }
    if let Ok(p) = std::env::var(ENV_ROOT)
        && !p.is_empty()
    {
        return Some(expand(Path::new(&p)));
    }
    let cwd = std::env::current_dir().ok()?;
    let mut at = cwd.as_path();
    loop {
        if crate::workspace::is_workspace(at) {
            return Some(at.to_path_buf());
        }
        match at.parent() {
            Some(p) => at = p,
            None => break,
        }
    }
    // Only once nothing was found by walking up: the configured workspace is
    // a fallback, never an override of the one you are standing in.
    Config::load(None).default_root()
}

/// Why the file at `path` cannot be read as a config, if it cannot.
pub fn fault(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let why = toml::from_str::<Config>(&raw).err()?;
    let line = why
        .span()
        .map(|s| raw[..s.start.min(raw.len())].lines().count().max(1));
    let at = line.map_or(String::new(), |n| format!("line {n}: "));
    Some(format!("{at}{}", why.message()))
}

/// Whether two configured paths name the same directory.
pub fn same(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| {
        let p = expand(p);
        std::fs::canonicalize(&p).unwrap_or(p)
    };
    canon(a) == canon(b)
}

/// `~` at the front of a configured path.
pub fn expand(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => p.to_path_buf(),
    }
}

// ===== private =====

fn workdays() -> Vec<String> {
    ["mon", "tue", "wed", "thu", "fri"]
        .map(str::to_string)
        .to_vec()
}

/// `09:00` as minutes into the day.
fn minutes<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<i64, D::Error> {
    let raw = String::deserialize(d)?;
    let parse = || {
        let (h, m) = raw.split_once(':')?;
        let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
        ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
    };
    parse().ok_or_else(|| serde::de::Error::custom(format!("not a time of day: {raw}")))
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn basename(p: &Path) -> String {
    expand(p)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn read(path: &Path) -> toml::Table {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return toml::Table::new();
    };
    raw.parse().unwrap_or_else(|e| {
        eprintln!("uplink: {} ignored: {e}", path.display());
        toml::Table::new()
    })
}

/// Deep merge, `over` winning. Tables recurse so setting one key in a table
/// does not wipe the rest of it; anything else replaces wholesale.
fn merge(base: &mut toml::Table, over: toml::Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn it_is_shut_in_its_hours_on_its_days() {
        let shut: Shut =
            toml::from_str("from = \"9:00\"\nuntil = \"15:30\"\nexcept = [\"2027-01-05\"]")
                .unwrap();
        let noon = |d: i64| {
            let day = time::day_start_local(time::from_rfc3339("2027-01-04T12:00:00Z").unwrap());
            day + d * 86_400_000 + 12 * 3_600_000
        };
        // 4 January 2027 is a Monday.
        assert_eq!(shut.until(noon(0)), Some(noon(0) + 210 * 60_000));
        assert_eq!(shut.until(noon(0) + 210 * 60_000), None);
        assert_eq!(shut.until(noon(0) - 181 * 60_000), None);
        assert_eq!(shut.until(noon(1)), None, "an excepted day");
        assert_eq!(shut.until(noon(5)), None, "a Saturday");
        assert!(toml::from_str::<Shut>("from = \"9\"\nuntil = \"25:00\"").is_err());
    }

    #[test]
    fn every_space_is_named_after_its_workspace_whichever_is_the_default() {
        let cfg: Config = toml::from_str(
            r#"
            workspace = "main"
            [workspaces.main]
            root = "/w/main"
            [workspaces.home]
            root = "/w/home"
            env = { CLAUDE_CONFIG_DIR = "/c/home" }
            "#,
        )
        .unwrap();
        assert_eq!(cfg.space(Path::new("/w/main")).name, "main");
        assert_eq!(cfg.space(Path::new("/w/other")).name, "other");
        assert_eq!(cfg.default_root(), Some(PathBuf::from("/w/main")));
        assert_eq!(
            cfg.space(Path::new("/w/home")),
            Space {
                name: "home".into(),
                env: [("CLAUDE_CONFIG_DIR".to_string(), "/c/home".to_string())].into(),
            }
        );
        let names: Vec<_> = cfg.workspaces().into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["main", "home"]);
    }

    #[test]
    fn tick_reads_the_schedule_spelling_and_keeps_a_floor() {
        let mut cfg = Config::default();
        assert_eq!(cfg.tick_every(), Duration::from_secs(30));
        cfg.sched.tick = "2m".into();
        assert_eq!(cfg.tick_every(), Duration::from_secs(120));
        cfg.sched.tick = "soon".into();
        assert_eq!(
            cfg.tick_every(),
            Duration::from_secs(30),
            "a typo keeps the default"
        );
        cfg.sched.tick = "1s".into();
        assert_eq!(
            cfg.tick_every(),
            Duration::from_secs(5),
            "never a busy loop"
        );
    }
}
