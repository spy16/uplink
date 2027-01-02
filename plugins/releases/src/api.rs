//! Releases and how they are stored, without any UI.

use std::collections::BTreeSet;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use uplink_api::core::unit::State as UnitState;
use uplink_api::core::workspace::INTERNAL;
use uplink_api::core::{Workspace, control, github, schedule, store, time};
use uplink_api::{Host, Lane, Plugin, Row, Target};

pub const ID: &str = "releases";
/// Of the workspace: the releases on their way, and the finished ones, a file
/// for each month.
const DIR: &str = ".uplink/releases";
const TRAIN: &str = "train.toml";
const LOCK: &str = "releases.lock";
const SKILLS: &[(&str, &str)] = &[(
    "uplink-release",
    include_str!("../assets/uplink-release/SKILL.md"),
)];

pub(crate) const MINUTE: i64 = 60_000;
pub(crate) const DAY: i64 = 24 * 60 * MINUTE;
/// When the first check is due, and how many times longer each next one waits.
const FIRST_CHECK: i64 = 10 * MINUTE;
const SPREAD: i64 = 4;
/// How long a PR that merged and is on no release is listed.
const LOOSE: i64 = 7 * DAY;

/// The backend half, for the host.
pub struct Releases;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub id: u32,
    /// What is released: the service, the app.
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// What changes, in one line.
    pub what: String,
    /// Whose agent tracks it; none for control's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The PRs in it, as `owner/repo#n`.
    #[serde(default)]
    pub prs: Vec<github::Key>,
    pub added: i64,
    /// When it left the train.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<i64>,
    /// Why it left before its monitoring was over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped: Option<String>,
    #[serde(default)]
    pub steps: Vec<Step>,
    pub watch: Watch,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    #[serde(default)]
    pub state: State,
    /// When it came to that state; none when a later step was reported first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// Its PR, tag, run or ticket.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Ahead,
    Running,
    /// On a person.
    Waiting,
    Done,
    Failed,
    Skipped,
}

/// The monitoring after it is live.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Watch {
    /// For how long, in ms.
    pub length: i64,
    /// What to look at.
    pub look: String,
    /// When it went live; monitoring has not begun without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    /// When the agent was last asked for a check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<i64>,
    /// How many asks in a row had no answer.
    #[serde(default)]
    pub unanswered: u32,
    #[serde(default)]
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub at: i64,
    pub ok: bool,
    pub note: String,
}

/// Where a release stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// At this step, by its place.
    Step(usize),
    Monitoring,
    /// The last check was bad, or nobody answers.
    Bad,
}

/// A PR of an open unit that no release has.
#[derive(Debug, Clone, PartialEq)]
pub struct Loose {
    pub pr: github::Key,
    pub title: String,
    pub url: String,
    pub unit: String,
    /// When it merged; none while it is open.
    pub merged: Option<i64>,
}

// ===== public API =====

impl State {
    pub fn parse(raw: &str) -> Option<Self> {
        let all = [
            State::Running,
            State::Waiting,
            State::Done,
            State::Failed,
            State::Skipped,
        ];
        all.into_iter().find(|s| s.name() == raw)
    }

    pub fn name(self) -> &'static str {
        match self {
            State::Ahead => "ahead",
            State::Running => "running",
            State::Waiting => "waiting",
            State::Done => "done",
            State::Failed => "failed",
            State::Skipped => "skipped",
        }
    }

    pub fn over(self) -> bool {
        matches!(self, State::Done | State::Skipped)
    }
}

impl Release {
    /// `feed 2.14.0`.
    pub fn label(&self) -> String {
        format!("{} {}", self.name, self.version).trim().to_string()
    }

    pub fn stage(&self) -> Stage {
        if self.watch.bad() {
            return Stage::Bad;
        }
        match self.steps.iter().position(|s| !s.state.over()) {
            Some(i) => Stage::Step(i),
            None => Stage::Monitoring,
        }
    }

    /// Whether it waits for a person.
    pub fn waits(&self) -> bool {
        matches!(self.stage(), Stage::Step(i) if self.steps[i].state == State::Waiting)
    }

    pub fn step(&self, name: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.name == name)
    }

    /// Moves a step on. The steps before it that nobody reported are over
    /// once it is done; monitoring begins when it is the one that makes the
    /// release live.
    pub fn report(&mut self, name: &str, state: State, live: &str, now: i64) -> Result<&mut Step> {
        let Some(i) = self.steps.iter().position(|s| s.name == name) else {
            let all: Vec<&str> = self.steps.iter().map(|s| s.name.as_str()).collect();
            bail!("no step {name}; it has {}", all.join(", "));
        };
        if state == State::Done {
            for before in self.steps[..i].iter_mut().filter(|s| !s.state.over()) {
                (before.state, before.at) = (State::Done, None);
            }
        }
        if self.steps[i].state != state {
            (self.steps[i].state, self.steps[i].at) = (state, Some(now));
        }
        self.go_live(live, now);
        Ok(&mut self.steps[i])
    }

    fn go_live(&mut self, live: &str, now: i64) {
        let at = self.steps.iter().position(|s| s.name == live);
        let upto = at.map_or(self.steps.len(), |i| i + 1);
        if self.watch.since.is_none() && self.steps[..upto].iter().all(|s| s.state.over()) {
            self.watch.since = Some(now);
        }
    }

    /// Whether nothing is left: every step over, and a good check after the
    /// end of the monitoring.
    pub fn arrived(&self) -> bool {
        let good = |end| {
            self.watch
                .checks
                .last()
                .is_some_and(|c| c.ok && c.at >= end)
        };
        self.steps.iter().all(|s| s.state.over()) && self.watch.until().is_some_and(good)
    }
}

impl Watch {
    pub fn until(&self) -> Option<i64> {
        self.since.map(|at| at + self.length)
    }

    pub fn bad(&self) -> bool {
        self.checks.last().is_some_and(|c| !c.ok)
    }

    /// When the checks are, in ms after it went live: soon, then further and
    /// further apart, and at the end.
    pub fn times(&self) -> Vec<i64> {
        let first = FIRST_CHECK.min(self.length);
        let mut times: Vec<i64> = std::iter::successors(Some(first), |t| Some(t * SPREAD))
            .take_while(|t| t * 10 < self.length * 7)
            .collect();
        times.push(self.length);
        times
    }

    /// The check due at `now` that was not asked for: its place, from 1.
    pub fn due(&self, now: i64) -> Option<usize> {
        let since = self.since?;
        let n = self.times().iter().filter(|t| since + **t <= now).count();
        let at = since + self.times().get(n.checked_sub(1)?)?;
        let had = self.checks.last().is_some_and(|c| c.at >= at);
        (!had && self.asked.is_none_or(|a| a < at)).then_some(n)
    }

    /// When the next check is.
    pub fn next(&self, now: i64) -> Option<i64> {
        let since = self.since?;
        self.times().iter().map(|t| since + t).find(|at| *at > now)
    }
}

/// The releases on their way: the bad ones, those that wait for the person,
/// then the newest first.
pub fn list(host: &Host, ws: &str) -> Result<Vec<Release>> {
    let mut all = read(host.core(ws)?)?;
    let rank = |r: &Release| (r.stage() != Stage::Bad, !r.waits());
    all.sort_by_key(|r| (rank(r), std::cmp::Reverse(r.added)));
    Ok(all)
}

pub fn get(host: &Host, ws: &str, id: u32) -> Result<Release> {
    let all = read(host.core(ws)?)?;
    Ok(all[find(&all, id)?].clone())
}

/// Those that left the train this month and the last, the latest first.
pub fn history(host: &Host, ws: &str) -> Result<Vec<Release>> {
    let w = host.core(ws)?;
    let now = time::now_ms();
    let (y, m, ..) = time::civil_local(now);
    let before = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let mut all = read_file(&month(w, before.0, before.1))?;
    all.extend(read_file(&month(w, y, m))?);
    all.sort_by_key(|r| std::cmp::Reverse(r.ended));
    Ok(all)
}

/// The steps of this workspace's releases, and the one that makes it live.
pub fn track(host: &Host, ws: &str) -> Result<(Vec<String>, String)> {
    let w = host.core(ws)?;
    Ok((w.releases().steps.clone(), w.releases().live().to_string()))
}

/// Why and until when the way to the live step is shut now, if it is.
pub fn shut(host: &Host, ws: &str) -> Result<Option<(String, i64)>> {
    let shut = host.core(ws)?.releases().shut.as_ref();
    Ok(shut.and_then(|s| Some((s.why.clone(), s.until(time::now_ms())?))))
}

/// The PRs of open units that no release has: open ones, and those that
/// merged in the last week.
pub fn loose(host: &Host, ws: &str) -> Result<Vec<Loose>> {
    let w = host.core(ws)?;
    let mut had: BTreeSet<github::Key> = BTreeSet::new();
    had.extend(read(w)?.into_iter().flat_map(|r| r.prs));
    had.extend(history(host, ws)?.into_iter().flat_map(|r| r.prs));
    let cache = w.prs();
    let since = time::now_ms() - LOOSE;
    let mut out = Vec::new();
    for unit in w.units() {
        if unit.state() == UnitState::Closed {
            continue;
        }
        for key in unit.prs().iter().filter_map(|e| w.pr_key(&e.pr)) {
            let Some(pr) = cache.prs.get(&key) else {
                continue;
            };
            let merged = pr.merged.as_deref().and_then(time::from_rfc3339);
            let on = match pr.state.as_str() {
                "open" | "draft" => true,
                _ => merged.is_some_and(|at| at > since),
            };
            if on && had.insert(key.clone()) {
                out.push(Loose {
                    pr: key,
                    title: pr.title.clone(),
                    url: pr.url.clone(),
                    unit: unit.slug.clone(),
                    merged,
                });
            }
        }
    }
    out.sort_by_key(|l| std::cmp::Reverse(l.merged));
    Ok(out)
}

/// Puts `release` on the train, its steps those of the workspace without
/// `skip`, and returns its id.
pub fn add(host: &Host, ws: &str, mut release: Release, skip: &[String]) -> Result<u32> {
    let w = host.core(ws)?;
    let steps = &w.releases().steps;
    if let Some(no) = skip.iter().find(|s| !steps.contains(s)) {
        bail!("no step {no}; there are {}", steps.join(", "));
    }
    if let Some(slug) = release.unit.as_deref().filter(|s| *s != control::NAME) {
        let unit = w.unit(slug)?;
        if release.what.is_empty() {
            release.what = unit.title().to_string();
        }
    }
    release.steps = steps.iter().map(|name| Step::new(name, skip)).collect();
    release.added = time::now_ms();
    let _lock = lock(w)?;
    let mut all = read(w)?;
    if let Some(same) = all
        .iter()
        .find(|r| r.name == release.name && r.prs.iter().any(|pr| release.prs.contains(pr)))
    {
        bail!("{} is on the train as {}", same.label(), same.id);
    }
    let ended = history(host, ws)?;
    let ids = all.iter().chain(&ended).map(|r| r.id);
    release.id = ids.max().unwrap_or(0) + 1;
    let id = release.id;
    all.push(release);
    settle(w, &mut all);
    write(w, &all)?;
    Ok(id)
}

/// Changes a release; one that has arrived moves to the history. Returns it
/// as it then is.
pub fn change(
    host: &Host,
    ws: &str,
    id: u32,
    f: impl FnOnce(&mut Release, &str) -> Result<()>,
) -> Result<Release> {
    let w = host.core(ws)?;
    let _lock = lock(w)?;
    let mut all = read(w)?;
    let i = find(&all, id)?;
    f(&mut all[i], w.releases().live())?;
    settle(w, &mut all);
    let now = time::now_ms();
    if all[i].arrived() || all[i].dropped.is_some() {
        let mut release = all.remove(i);
        release.ended = Some(now);
        let (y, m, ..) = time::civil_local(now);
        let file = month(w, y, m);
        let mut ended = read_file(&file)?;
        // Written first: a fault between the two leaves it in both, not in
        // neither.
        ended.retain(|r| r.id != id);
        ended.push(release.clone());
        write_file(&file, &ended)?;
        write(w, &all)?;
        return Ok(release);
    }
    write(w, &all)?;
    Ok(all.swap_remove(i))
}

/// The answer to a check.
pub fn check(host: &Host, ws: &str, id: u32, ok: bool, note: &str) -> Result<Release> {
    let release = change(host, ws, id, |r, _| {
        if r.watch.since.is_none() {
            bail!("{} is not live yet", r.label());
        }
        r.watch.unanswered = 0;
        r.watch.checks.push(Check {
            at: time::now_ms(),
            ok,
            note: note.trim().to_string(),
        });
        Ok(())
    })?;
    if !ok {
        crate::run::tell_person(host.core(ws)?, &release)?;
    }
    Ok(release)
}

/// Asks GitHub now about the PRs, and takes what they say.
pub fn look(host: &Host, ws: &str) -> Result<()> {
    let w = host.core(ws)?;
    w.refresh_prs(true)?;
    let _lock = lock(w)?;
    let mut all = read(w)?;
    if settle(w, &mut all) {
        write(w, &all)?;
    }
    Ok(())
}

/// Where `release` is best seen: what its latest step links to, else its
/// first PR.
pub fn url(release: &Release) -> Option<String> {
    let of = |link: &str| match link.starts_with("https://") {
        true => Some(link.to_string()),
        false => {
            let key = github::parse(link, None)?;
            let (repo, n) = key.split_once('#')?;
            Some(format!("https://github.com/{repo}/pull/{n}"))
        }
    };
    let steps = release.steps.iter().rev().filter_map(|s| s.link.as_deref());
    let prs = release.prs.iter().map(String::as_str);
    steps.chain(prs).find_map(of)
}

/// A PR, as `owner/repo#n`.
pub fn pr_key(host: &Host, ws: &str, raw: &str) -> Result<github::Key> {
    let w = host.core(ws)?;
    w.parse_pr(raw)
        .with_context(|| format!("{raw} is no PR: owner/repo#n, or its link"))
}

/// A length of monitoring: `1h`, `3d`.
pub fn length(raw: &str) -> Result<i64> {
    let ms = schedule::duration(raw.trim()).filter(|ms| *ms >= FIRST_CHECK);
    ms.with_context(|| format!("{raw}: not a length of 10m or more, as 1h or 3d"))
}

/// `3d`, `4h`, `1h 30m`.
pub fn span(ms: i64) -> String {
    let m = (ms.max(0) + MINUTE - 1) / MINUTE;
    match (m / 1440, m % 1440 / 60, m % 60) {
        (0, 0, m) => format!("{m}m"),
        (0, h, 0) => format!("{h}h"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, 0, _) => format!("{d}d"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

// ===== trait impls =====

impl Plugin for Releases {
    fn id(&self) -> &'static str {
        ID
    }

    fn tick(&self, ws: &Workspace) -> bool {
        crate::run::pass(ws).unwrap_or_else(|e| {
            eprintln!("uplink: releases: {e:#}");
            false
        })
    }

    /// What is wrong is on the person: as a task of its unit, or here when no
    /// open unit has it.
    fn rows(&self, ws: &Workspace) -> Vec<Row> {
        let all = match read(ws) {
            Ok(all) => all,
            Err(e) => {
                return vec![row(
                    "file",
                    "The releases cannot be read",
                    &format!("{e:#}"),
                    None,
                )];
            }
        };
        let bad = all
            .iter()
            .filter(|r| r.stage() == Stage::Bad && open_unit(ws, r).is_none());
        bad.map(|r| {
            let last = r.watch.checks.last();
            let why = last.map_or("", |c| c.note.as_str());
            let title = format!("Look at {}", r.label());
            row(&r.id.to_string(), &title, why, last.map(|c| c.at))
        })
        .collect()
    }

    fn watches(&self) -> &[&'static str] {
        &[DIR]
    }

    fn skills(&self) -> &[(&'static str, &'static str)] {
        SKILLS
    }
}

// ===== private =====

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    release: Vec<Release>,
}

impl Step {
    fn new(name: &str, skip: &[String]) -> Self {
        Self {
            name: name.to_string(),
            state: match skip.iter().any(|s| s == name) {
                true => State::Skipped,
                false => State::Ahead,
            },
            ..Self::default()
        }
    }
}

/// Takes from GitHub what it says by itself: the first step is over once
/// every PR of the release merged, and a later one runs once its own did.
/// Returns whether that changed any.
pub(crate) fn settle(ws: &Workspace, all: &mut [Release]) -> bool {
    let cache = ws.prs();
    let merged = |key: &github::Key| -> Option<i64> {
        time::from_rfc3339(cache.prs.get(key)?.merged.as_deref()?)
    };
    let live = ws.releases().live();
    let mut changed = false;
    for r in all {
        let times: Option<Vec<i64>> = r.prs.iter().map(merged).collect();
        let at = times.and_then(|t| t.into_iter().max());
        if let (Some(at), Some(first)) = (at, r.steps.first_mut())
            && !first.state.over()
        {
            (first.state, first.at) = (State::Done, Some(at));
            r.go_live(live, time::now_ms());
            changed = true;
        }
        for step in r.steps.iter_mut().skip(1) {
            if step.state != State::Waiting {
                continue;
            }
            let key = step.link.as_deref().and_then(|l| ws.parse_pr(l));
            if let Some(at) = key.as_ref().and_then(merged) {
                (step.state, step.at) = (State::Running, Some(at));
                step.note = None;
                changed = true;
            }
        }
    }
    changed
}

/// The unit that has `release`, if it is there and not closed.
pub(crate) fn open_unit<'a>(ws: &Workspace, release: &'a Release) -> Option<&'a str> {
    let slug = release.unit.as_deref().filter(|s| *s != control::NAME)?;
    let unit = ws.unit(slug).ok()?;
    (unit.state() != UnitState::Closed).then_some(slug)
}

pub(crate) fn lock(ws: &Workspace) -> Result<std::fs::File> {
    Ok(store::lock(&ws.root().join(INTERNAL).join(LOCK))?)
}

pub(crate) fn read(ws: &Workspace) -> Result<Vec<Release>> {
    read_file(&ws.root().join(DIR).join(TRAIN))
}

pub(crate) fn write(ws: &Workspace, all: &[Release]) -> Result<()> {
    write_file(&ws.root().join(DIR).join(TRAIN), all)
}

fn month(ws: &Workspace, y: i64, m: i64) -> PathBuf {
    ws.root().join(DIR).join(format!("{y}-{m:02}.toml"))
}

fn read_file(path: &std::path::Path) -> Result<Vec<Release>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file: File =
        toml::from_str(&store::read(path)?).with_context(|| path.display().to_string())?;
    Ok(file.release)
}

fn write_file(path: &std::path::Path, all: &[Release]) -> Result<()> {
    let release = all.to_vec();
    Ok(store::write(path, &toml::to_string(&File { release })?)?)
}

fn find(all: &[Release], id: u32) -> Result<usize> {
    all.iter()
        .position(|r| r.id == id)
        .with_context(|| format!("no release {id}; `uplink release ls` lists them"))
}

fn row(key: &str, title: &str, why: &str, since: Option<i64>) -> Row {
    Row {
        id: format!("{ID}:{key}"),
        lane: Lane::YourTurn,
        title: title.into(),
        context: why.into(),
        detail: None,
        who: "you".into(),
        progress: None,
        since,
        asking: false,
        fresh: false,
        mark: None,
        live: false,
        working: false,
        week: false,
        pinned: false,
        kind: uplink_api::Kind::Failed,
        target: Target::Plugin {
            plugin: ID,
            key: "train".into(),
        },
    }
}
