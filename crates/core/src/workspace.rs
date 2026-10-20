//! The workspace — an explicit context, never ambient.
//!
//! Every operation hangs off a `Workspace`, so there are no globals, nothing
//! read from the environment behind your back, and a test is a temp
//! directory.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use uplink_md::{Actor, Config, Doc};

use crate::checkout::{self, Checkout};
use crate::config::Github;
use crate::control::{self, Source};
use crate::feedback::{self, Outbox};
use crate::github::{self, Cache};
use crate::note::{self, Note};
use crate::queue::Queue;
use crate::schedule::{self, RunState, Schedule, States, Tick};
use crate::session::{self, Agent, Space};
use crate::skills;
use crate::store;
use crate::time;
use crate::transcript;
use crate::unit::{self, Phase, State, Unit};
use crate::{Error, Result};

// ===== constants =====

/// Committed work: one folder per unit.
pub const UNITS: &str = "units";
/// Durable prose. Subfolders are the agent's business, never the user's.
pub const NOTES: &str = "notes";
/// Rebuildable and gitignored.
pub const INTERNAL: &str = ".uplink";
/// The unit.
pub const README: &str = "README.md";
/// Written by `create` and checked by nothing else: it is what makes a
/// directory a workspace. A bare `.uplink/` cannot be the test, because the
/// machine-local config lives in `~/.uplink/` and that would make HOME a
/// workspace; a bare `units/` cannot be either, because other tools keep one.
const MARKER: &str = "workspace";
/// What `turn` writes, in the order its phase sets them: mid-turn, on a
/// dialog, and spawned but not yet heard from — which any hook ends.
const WORKING_KEYS: [&str; 3] = [unit::WORKING, unit::ASKING, unit::STARTING];
/// Per-machine queue ordering.
const SEEN: &str = "seen.json";
/// What GitHub last said about each PR. Fetched, machine-local, ignored.
const PRS: &str = "prs.state.json";
const GITIGNORE: &str = ".gitignore";
/// The pinned unit every PR asked of your review goes to.
pub const REVIEWER: &str = "reviews";
const REVIEWER_TITLE: &str = "Reviews";
const REVIEWER_BRIEF: &str = "Every PR someone asks you to review, triaged and pre-reviewed here — the trivial ones approved, the rest handed to you as tasks. Pick PRs on the Reviews page (⇧⌘P), run `uplink review`, or say \"review owner/repo#n\" in the terminal.\n\n## PRs\n";
const REVIEWER_SKILL: &str = "uplink-reviewer";
const FEEDBACK_SKILL: &str = "uplink-pr-feedback";
/// What in the workspace is rebuildable, machine-specific, or not ours: logs
/// are what an agent leaves in a unit's folder, and they carry whatever it
/// was debugging.
const IGNORED: &[&str] = &[
    "/.uplink/seen.json",
    "/.uplink/sessions/",
    "/.uplink/*.state.json",
    "/.uplink/checkouts/",
    "/.uplink/repos/",
    "/.claude/settings.local.json",
    "*.log",
];

// ===== public types =====

pub struct Workspace {
    root: PathBuf,
    config: Config,
    /// What a session is started with — deferral stops and resumes agents
    /// itself, so the workspace has to know how to run one.
    agent: Agent,
    /// Where bare `repo#n` refs live, and how often to ask GitHub about them.
    github: Github,
    space: Space,
    /// `[paths]`: where this machine keeps a repo's canonical clone.
    clones: BTreeMap<String, PathBuf>,
}

// ===== public API =====

impl Workspace {
    /// Fails rather than guessing when there isn't one.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        if !is_workspace(&root) {
            return Err(Error::NoWorkspace(root));
        }
        Ok(Self {
            root,
            config: Config::default(),
            agent: Agent::default(),
            github: Github::default(),
            space: Space::default(),
            clones: BTreeMap::new(),
        })
    }

    /// Walks up from `from` — what the CLI uses when invoked inside one.
    pub fn discover(from: impl AsRef<Path>) -> Result<Self> {
        let start = from.as_ref().to_path_buf();
        let mut at = start.as_path();
        loop {
            if is_workspace(at) {
                return Self::open(at);
            }
            match at.parent() {
                Some(p) => at = p,
                None => return Err(Error::NoWorkspace(start)),
            }
        }
    }

    /// Lays out an empty workspace.
    pub fn create(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        store::mkdir(&root.join(UNITS))?;
        store::mkdir(&root.join(NOTES))?;
        store::mkdir(&root.join(INTERNAL))?;
        store::write(
            &root.join(INTERNAL).join(MARKER),
            "# this directory is an uplink workspace\n",
        )?;
        let ws = Self::open(root)?;
        ws.ensure_ignored()?;
        skills::instruct(&ws.root)?;
        ws.ensure_skills()?;
        Ok(ws)
    }

    /// The heading vocabulary this workspace's files are read with.
    pub fn with_config(mut self, config: Config) -> Self {
        self.config = config;
        self
    }

    pub fn with_agent(mut self, agent: Agent) -> Self {
        self.agent = agent;
        self
    }

    pub fn with_github(mut self, github: Github) -> Self {
        self.github = github;
        self
    }

    pub fn with_space(mut self, space: Space) -> Self {
        self.space = space;
        self
    }

    pub fn with_clones(mut self, clones: BTreeMap<String, PathBuf>) -> Self {
        self.clones = clones;
        self
    }

    pub fn space(&self) -> &Space {
        &self.space
    }

    // ----- control -----

    /// Starts the workspace's control session if it is not running.
    pub fn control_up(&self) -> Result<bool> {
        control::up(&self.root, &self.space, &self.agent)
    }

    /// Hands `body` to control — from ⌘K, the CLI, or anything that pipes
    /// into it later. See [`control`].
    pub fn tell_control(&self, body: &str, source: &Source) -> Result<()> {
        control::tell(&self.root, &self.space, &self.agent, body, source)
    }

    pub fn control_activity(&self) -> Option<String> {
        control::activity(&self.root, &self.space)
    }

    // ----- PRs -----

    /// What GitHub last said about each PR, keyed `owner/repo#n`.
    pub fn prs(&self) -> Cache {
        Cache::read(&self.internal(PRS))
    }

    /// `owner/repo#n` for a ref as a unit wrote it, or nothing for a bare
    /// `repo#n` when no org is configured to say whose it is.
    pub fn pr_key(&self, r: &uplink_md::Ref) -> Option<github::Key> {
        github::key(
            &r.repo,
            r.number,
            r.url.as_deref(),
            self.github.org.as_deref(),
        )
    }

    /// Asks GitHub about every PR an open or deferred unit names — at most
    /// once per `poll_secs` unless `force`. Returns whether it asked.
    pub fn refresh_prs(&self, force: bool) -> Result<bool> {
        let poll = self.github.poll_secs.unwrap_or(github::DEFAULT_POLL_SECS);
        if !force && !self.prs().stale(poll) {
            return Ok(false);
        }
        let mut keys: Vec<github::Key> = self
            .units()
            .iter()
            .filter(|u| u.state() != State::Closed)
            .flat_map(|u| {
                u.prs()
                    .iter()
                    .flat_map(|p| std::iter::once(&p.pr).chain(&p.after))
                    .filter_map(|r| self.pr_key(r))
                    .collect::<Vec<_>>()
            })
            .collect();
        keys.sort();
        keys.dedup();
        let (cache, events) = github::fetch(&keys, &self.prs(), &self.space.env)?;
        cache.write(&self.internal(PRS))?;
        let mut outbox = Outbox::read(&self.internal(feedback::FILE));
        if self.github.feedback.unwrap_or(true) {
            for e in events {
                if let Some(slug) = self.owner_of(&e.key) {
                    outbox.push(&slug, e);
                }
            }
        }
        outbox.write(&self.internal(feedback::FILE))?;
        Ok(true)
    }

    /// The pinned unit that reviews what is asked of you, made the first time
    /// it is needed.
    pub fn reviewer(&self) -> Result<Unit> {
        if let Ok(u) = self.unit(REVIEWER) {
            return Ok(u);
        }
        let front = format!("{}: true\n", unit::PINNED);
        self.write_unit(REVIEWER, REVIEWER_TITLE, REVIEWER_BRIEF, &front)
    }

    /// Hands PRs to the reviewer, which takes them one by one at its prompt
    /// and starts if it is down. Named ones go even if it reviewed them
    /// before — asking again is asking for a fresh look; none named hands
    /// every waiting PR it has not had. One already waiting is not doubled.
    pub fn review(&self, prs: &[&str]) -> Result<Unit> {
        let u = self.reviewer()?;
        let path = self.internal(feedback::FILE);
        let mut outbox = Outbox::read(&path);
        let cache = self.prs();
        let events = if prs.is_empty() {
            self.unhanded(&cache, &outbox)
        } else {
            let mut out = Vec::new();
            for pr in prs {
                let key = github::parse(pr, self.github.org.as_deref()).ok_or_else(|| {
                    Error::Invalid {
                        what: "a PR".into(),
                        value: pr.to_string(),
                    }
                })?;
                if self.queued(&key, &outbox) {
                    continue;
                }
                let by = cache
                    .requested
                    .iter()
                    .find(|r| r.key == key)
                    .map(|r| r.author.clone());
                out.push(github::Event {
                    key,
                    kind: github::Kind::Requested,
                    by,
                });
            }
            out
        };
        for e in events {
            outbox.push(REVIEWER, e);
        }
        outbox.write(&path)?;
        self.deliver_feedback()?;
        Ok(u)
    }

    /// What the reviewer wrote against each PR in its ledger — the line after
    /// the PR, e.g. `approved — config only`.
    pub fn verdicts(&self) -> BTreeMap<github::Key, String> {
        let Ok(u) = self.unit(REVIEWER) else {
            return BTreeMap::new();
        };
        let src = u.doc.source();
        u.prs()
            .iter()
            .filter_map(|p| {
                let key = self.pr_key(&p.pr)?;
                let line = &src[p.line.start..p.line.end];
                let after = &line[(p.pr.span.end - p.line.start).min(line.len())..];
                let verdict = after.trim_start_matches([' ', '—', '-', ':']).trim();
                Some((key, verdict.to_string()))
            })
            .collect()
    }

    /// The PRs handed to the reviewer that it has not been given yet.
    pub fn review_queue(&self) -> Vec<github::Key> {
        Outbox::read(&self.internal(feedback::FILE))
            .0
            .get(REVIEWER)
            .map(|q| q.iter().map(|e| e.key.clone()).collect())
            .unwrap_or_default()
    }

    /// Hands each unit's waiting PR events to its agent, if it can take them
    /// now; the rest wait for a later pass. Returns the units it reached.
    pub fn deliver_feedback(&self) -> Result<Vec<String>> {
        let path = self.internal(feedback::FILE);
        let mut outbox = Outbox::read(&path);
        if outbox.0.is_empty() {
            return Ok(Vec::new());
        }
        let mut reached = Vec::new();
        outbox.0.retain(|slug, events| {
            let Ok(u) = self.unit(slug) else {
                return false;
            };
            match u.state() {
                State::Closed => return false,
                // Surfacing restarts its agent; delivery follows at its prompt.
                State::Deferred => return true,
                _ => {}
            }
            let alive = session::alive(&self.space, slug);
            let ready = if alive {
                u.idle()
            } else {
                events.iter().any(|e| e.kind.actionable())
            };
            if !ready {
                return true;
            }
            let skill = if slug == REVIEWER {
                REVIEWER_SKILL
            } else {
                FEEDBACK_SKILL
            };
            if let Err(e) = self.prompt(slug, &feedback::compose(events, skill)) {
                eprintln!("uplink: cannot hand {slug} its PR feedback: {e}");
                return true;
            }
            reached.push(slug.clone());
            false
        });
        outbox.write(&path)?;
        Ok(reached)
    }

    /// Adds any of uplink's ignore lines the workspace's `.gitignore` lacks, and
    /// leaves the rest of the file alone. Safe to run on every sync, which is
    /// how a workspace made before a line existed picks it up.
    ///
    /// Per entry, not the whole folder: `.uplink/` is half machine state and half
    /// things worth committing.
    pub fn ensure_ignored(&self) -> Result<()> {
        let ignore = self.root.join(GITIGNORE);
        let mut body = store::read(&ignore).unwrap_or_default();
        let before = body.len();
        for line in IGNORED {
            if !body.lines().any(|l| l.trim() == *line) {
                if !body.is_empty() && !body.ends_with('\n') {
                    body.push('\n');
                }
                body.push_str(line);
                body.push('\n');
            }
        }
        if body.len() != before {
            store::write(&ignore, &body)?;
        }
        Ok(())
    }

    pub fn ensure_skills(&self) -> Result<Vec<PathBuf>> {
        skills::ensure(&self.root)
    }

    /// The workspace's `CLAUDE.md`, written only if it has none.
    pub fn instruct(&self) -> Result<Option<PathBuf>> {
        skills::instruct(&self.root)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    // ----- units -----

    pub fn units(&self) -> Vec<Unit> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(self.root.join(UNITS)) else {
            return out;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| unit::is_unit(p))
            .collect();
        dirs.sort();
        for dir in dirs {
            if let Some(slug) = dir.file_name().map(|s| s.to_string_lossy().to_string()) {
                if let Ok(u) = self.read_unit(&slug, &dir) {
                    out.push(u);
                }
            }
        }
        out
    }

    pub fn unit(&self, slug: &str) -> Result<Unit> {
        let dir = self.root.join(UNITS).join(slug);
        if !unit::is_unit(&dir) {
            return Err(Error::NoSuchUnit(slug.to_string()));
        }
        self.read_unit(slug, &dir)
    }

    /// Creates a unit. The slug comes from the title and is made unique — the
    /// caller never picks one.
    pub fn new_unit(&self, title: &str) -> Result<Unit> {
        self.new_unit_with(title, "")
    }

    /// A unit whose body starts with `brief` under its title — for a unit uplink
    /// opens on its own, like a review, where it already knows the plan.
    pub fn new_unit_with(&self, title: &str, brief: &str) -> Result<Unit> {
        let title = title.trim();
        let base = unit::slugify(title);
        if base.is_empty() {
            return Err(Error::NoTitle);
        }
        let mut slug = base.clone();
        let mut n = 2;
        while self.root.join(UNITS).join(&slug).exists() {
            slug = format!("{base}-{n}");
            n += 1;
            if n > 99 {
                return Err(Error::SlugTaken(base));
            }
        }
        self.write_unit(&slug, title, brief, "")
    }

    /// The only mutation path. Re-reads before applying, so an agent's
    /// `uplink done` and a write from the app cannot clobber each other.
    pub fn update<F>(&self, slug: &str, edit: F) -> Result<Unit>
    where
        F: FnOnce(&mut Doc),
    {
        let mut u = self.unit(slug)?;
        edit(&mut u.doc);
        store::write(&u.file(), u.doc.source())?;
        self.unit(slug)
    }

    pub fn add_task(&self, slug: &str, who: Actor, does: &str) -> Result<Unit> {
        let does = does.trim().to_string();
        self.update(slug, |d| d.add_task(who, &does))
    }

    /// Ticks a task — what an agent calls as it finishes one. Nobody ticks by
    /// hand; a checklist you have to maintain is the chore being removed.
    pub fn tick_task(&self, slug: &str, index: usize) -> Result<Unit> {
        self.check_task(slug, index)?;
        self.update(slug, |d| {
            d.tick(index);
        })
    }

    /// Unticks one — for the tick that was wrong, not for undoing work.
    pub fn untick_task(&self, slug: &str, index: usize) -> Result<Unit> {
        self.check_task(slug, index)?;
        self.update(slug, |d| {
            d.untick(index);
        })
    }

    /// Puts a unit down. `until` is `None` for indefinitely; `because` is
    /// required, because a deferral with no reason is the one you will not
    /// understand in a week.
    pub fn defer(&self, slug: &str, until: Option<i64>, because: &str) -> Result<Unit> {
        let (defers, _) = self.unit(slug)?.defers();
        let because = because.trim().to_string();
        let now = time::now_ms();
        // A deferral means not now, and a running agent contradicts it — so it
        // stops, and its conversation id stays in the file to resume from.
        let running = session::alive(&self.space, slug);
        if running {
            session::kill(&self.space, slug)?;
        }
        self.update(slug, move |d| {
            if running {
                d.set_front(unit::RESUME, "true");
            }
            d.set_front(unit::STATE, State::Deferred.as_str());
            d.set_front(unit::BECAUSE, because);
            d.set_front(unit::DEFERS, (defers + 1).to_string());
            d.set_front(unit::DEFERRED_AT, now.to_string());
            match until {
                Some(t) => d.set_front(unit::UNTIL, time::to_rfc3339(t)),
                None => d.remove_front(unit::UNTIL),
            }
        })
    }

    /// Back onto the board, carrying the time it was away into the counter.
    pub fn surface(&self, slug: &str) -> Result<Unit> {
        let u = self.unit(slug)?;
        let (_, away) = u.defers();
        let since: i64 = u
            .doc
            .front()
            .get(unit::DEFERRED_AT)
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let total = away + (time::now_ms() - since).max(0) * i64::from(since > 0);
        let resume = u.doc.front().flag(unit::RESUME);
        let because = u.because().unwrap_or_default().to_string();
        let u = self.update(slug, move |d| {
            d.set_front(unit::STATE, State::Open.as_str());
            d.set_front(unit::DEFERRED_MS, total.to_string());
            d.remove_front(unit::UNTIL);
            d.remove_front(unit::BECAUSE);
            d.remove_front(unit::DEFERRED_AT);
            d.remove_front(unit::RESUME);
        })?;
        // An agent the deferral stopped comes back — resumed, and prompted, so
        // it is working again rather than idle at its prompt.
        if resume {
            self.start(slug, Some(&back_prompt(&because)))?;
        }
        Ok(u)
    }

    /// Closes a unit and **deletes its working files**, keeping only the
    /// README. Anything worth keeping should have become a note while the
    /// work was happening.
    pub fn close(&self, slug: &str, conclusion: &str) -> Result<Unit> {
        if self.unit(slug)?.pinned() {
            return Err(Error::Pinned(slug.to_string()));
        }
        let conclusion = conclusion.trim().to_string();
        let u = self.update(slug, move |d| {
            d.set_front(unit::STATE, State::Closed.as_str());
            d.set_front(unit::CONCLUSION, conclusion);
            for key in WORKING_KEYS {
                d.remove_front(key);
            }
        })?;
        checkout::release(&self.root.join(INTERNAL), slug, &self.space.env);
        if let Ok(entries) = std::fs::read_dir(&u.path) {
            for e in entries.flatten() {
                let p = e.path();
                if p.file_name().is_some_and(|n| n == README) {
                    continue;
                }
                let _ = if p.is_dir() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
            }
        }
        self.unit(slug)
    }

    /// What a session's hooks call. Writing the unit file is deliberate: the
    /// app's watcher fires on it, so the UI flips the moment a turn starts.
    ///
    /// Hooks fire on every tool call, so a phase the file already says is not
    /// written again — the watcher would reload the board for nothing.
    pub fn turn(&self, slug: &str, phase: Phase) -> Result<Unit> {
        let u = self.unit(slug)?;
        let front = u.doc.front();
        let now = WORKING_KEYS.map(|k| front.flag(k));
        let want = [phase == Phase::Agent, phase == Phase::Asking, false];
        if now == want {
            return Ok(u);
        }
        self.update(slug, |d| {
            for (key, on) in WORKING_KEYS.into_iter().zip(want) {
                if on {
                    d.set_front(key, "true");
                } else {
                    d.remove_front(key);
                }
            }
        })
    }

    // ----- checkouts -----

    /// The unit's working copy of `repo` — `name` or `owner/name` — made off a
    /// fresh fetch if it has none. The repo's clone is the one `[paths]`
    /// names, else one uplink makes under `.uplink/repos/`.
    pub fn checkout(&self, slug: &str, repo: &str, label: Option<&str>) -> Result<Checkout> {
        self.unit(slug)?;
        let (owner, name) = match repo.split_once('/') {
            Some((o, n)) => (Some(o), n),
            None => (self.github.org.as_deref(), repo),
        };
        let clone = match self.clones.get(name) {
            // The base is that clone's own `origin`, whoever owns it.
            Some(p) => p.clone(),
            None => {
                let dir = self.internal(checkout::REPOS).join(name);
                if !dir.exists() {
                    let owner = owner.ok_or_else(|| Error::Invalid {
                        what: "a repo (owner/name, or set [github] org)".into(),
                        value: repo.to_string(),
                    })?;
                    clone_repo(&format!("{owner}/{name}"), &dir, &self.space.env)?;
                }
                dir
            }
        };
        checkout::create(
            &self.root.join(INTERNAL),
            &clone,
            name,
            slug,
            label,
            &self.space.env,
        )
    }

    pub fn checkouts(&self, slug: &str) -> Vec<Checkout> {
        checkout::list(&self.root.join(INTERNAL), slug, &self.space.env)
    }

    // ----- the queue -----

    /// Stamps a unit as looked at, which is what sinks it in the ring.
    pub fn mark_seen(&self, slug: &str) -> Result<()> {
        let path = self.internal(SEEN);
        let mut map = store::read_map(&path);
        map.insert(slug.to_string(), time::now_ms());
        store::write_map(&path, &map)
    }

    pub fn seen(&self) -> BTreeMap<String, i64> {
        store::read_map(&self.internal(SEEN))
    }

    /// Every open unit in its lane. `live` answers whether a unit's session is
    /// actually running — core cannot know that, and pretending it can is how
    /// a crashed session wedges a unit.
    pub fn queue(&self, live: impl Fn(&Unit) -> bool) -> Queue {
        let seen = self.seen();
        Queue::build(self.units(), |slug| seen.get(slug).copied(), live)
    }

    /// Deferrals whose time has come, surfaced in one pass — the tick a
    /// scheduler runs.
    pub fn surface_due(&self) -> Vec<Unit> {
        let now = time::now_ms();
        let due: Vec<String> = self
            .units()
            .iter()
            .filter(|u| u.due(now))
            .map(|u| u.slug.clone())
            .collect();
        due.iter().filter_map(|s| self.surface(s).ok()).collect()
    }

    // ----- notes -----

    pub fn notes(&self) -> Vec<Note> {
        note::walk(&self.root.join(NOTES))
            .iter()
            .filter_map(|p| Note::read(p).ok())
            .collect()
    }

    /// By id, which is the filename stem wherever the file has been moved to.
    pub fn note(&self, id: &str) -> Result<Note> {
        note::walk(&self.root.join(NOTES))
            .iter()
            .find(|p| note::stem(p).is_some_and(|s| s == id))
            .map(|p| Note::read(p))
            .unwrap_or_else(|| Err(Error::NoSuchNote(id.to_string())))
    }

    /// uplink picks the path and the id; nobody is asked where a thought goes.
    pub fn new_note(&self, title: &str, body: &str) -> Result<Note> {
        let title = title.trim();
        let base = unit::slugify(title);
        if base.is_empty() {
            return Err(Error::NoTitle);
        }
        let mut id = base.clone();
        let mut n = 2;
        while self.note(&id).is_ok() {
            id = format!("{base}-{n}");
            n += 1;
        }
        let path = self.root.join(NOTES).join(format!("{id}.md"));
        let body = body.trim();
        let text = if body.is_empty() {
            format!("# {title}\n")
        } else {
            format!("# {title}\n\n{body}\n")
        };
        store::write(&path, &text)?;
        Note::read(&path)
    }

    /// Appends prose. Frontmatter and structure are untouchable from here,
    /// which is what keeps a workspace coherent over months.
    pub fn append_note(&self, id: &str, body: &str) -> Result<Note> {
        let n = self.note(id)?;
        let mut text = store::read(&n.path)?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
        text.push_str(body.trim());
        text.push('\n');
        store::write(&n.path, &text)?;
        Note::read(&n.path)
    }

    /// Repoints note links whose path has rotted. Only the directory part can
    /// rot — the stem is the id — so a moved note is found again by name and
    /// every unit that pointed at it keeps working.
    pub fn repair_links(&self) -> Result<usize> {
        let notes = self.notes();
        let mut fixed = 0;
        for u in self.units() {
            let mut edits: Vec<(uplink_md::Span, String)> = Vec::new();
            for link in u.doc.notes() {
                let (path, anchor) = split_anchor(&link.target);
                if u.path.join(path).exists() {
                    continue;
                }
                let Some(stem) = Path::new(path).file_stem().map(|s| s.to_string_lossy()) else {
                    continue;
                };
                let Some(found) = notes.iter().find(|n| n.id == stem) else {
                    continue;
                };
                let rel = relative(&u.path, &found.path);
                edits.push((link.span, format!("[{}]({rel}{anchor})", link.text)));
            }
            if edits.is_empty() {
                continue;
            }
            edits.sort_by_key(|(s, _)| std::cmp::Reverse(s.start));
            let mut src = u.doc.source().to_string();
            for (span, text) in edits {
                src.replace_range(span.start..span.end, &text);
                fixed += 1;
            }
            store::write(&u.file(), &src)?;
        }
        Ok(fixed)
    }

    // ----- sessions -----

    /// Makes sure the unit's agent is up, with `prompt` as its next input:
    /// the opening argument if this starts it, pasted in if it is running.
    /// Idempotent, so "make sure this is up" is the same call as "start it".
    ///
    /// The first start names the conversation, and every later one resumes
    /// that name — so a session killed and started again, by hand or by a
    /// deferral, carries on rather than beginning again.
    pub fn start(&self, slug: &str, prompt: Option<&str>) -> Result<bool> {
        let mut u = self.unit(slug)?;
        if session::alive(&self.space, slug) {
            if let Some(prompt) = prompt {
                session::send(&self.space, slug, prompt)?;
            }
            return Ok(false);
        }
        // Without a conversation to resume, start a new one under a new id:
        // reusing the old one fails if a transcript exists after all.
        let resume = u
            .session()
            .is_some_and(|s| !s.is_empty() && transcript::exists(&self.space, &u.path, s));
        let id = (!resume && self.agent.session_id_flag.is_some()).then(session::new_id);
        // Not idle until its SessionStart hook says the prompt is up — before
        // that, typing into the pane lands on whatever Claude is drawing.
        let hooked = self.agent.settings_flag.is_some();
        u = self.update(slug, move |d| {
            if let Some(id) = id {
                d.set_front(unit::SESSION, id);
            }
            if hooked {
                d.set_front(unit::STARTING, "true");
            }
        })?;
        session::spawn(&self.root, &self.space, &u, &self.agent, resume, prompt)
    }

    /// `text` as the unit's next input, starting its agent if it has to —
    /// the one verb a schedule or a routed message needs.
    pub fn prompt(&self, slug: &str, text: &str) -> Result<()> {
        self.start(slug, Some(text)).map(|_| ())
    }

    /// Whether this unit's agent is actually running — what
    /// [`Unit::turn`](crate::Unit::turn) needs, and what stops a crashed
    /// session holding a unit in `working` forever.
    pub fn live(&self, unit: &Unit) -> bool {
        session::alive(&self.space, &unit.slug)
    }

    /// The queue, asking tmux which sessions are real.
    pub fn board(&self) -> Queue {
        let live = session::list(&self.space);
        let seen = self.seen();
        Queue::build(
            self.units(),
            |slug| seen.get(slug).copied(),
            |u| live.iter().any(|s| s == &u.slug),
        )
    }

    // ----- schedules -----

    pub fn schedules(&self) -> Vec<Schedule> {
        store::read(&self.internal(schedule::FILE))
            .ok()
            .and_then(|raw| toml::from_str::<schedule::File>(&raw).ok())
            .map(|f| f.schedules)
            .unwrap_or_default()
    }

    pub fn save_schedules(&self, list: &[Schedule]) -> Result<()> {
        let body = toml::to_string_pretty(&schedule::File {
            schedules: list.to_vec(),
        })
        .map_err(|e| Error::Invalid {
            what: "schedules".into(),
            value: e.to_string(),
        })?;
        store::write(&self.internal(schedule::FILE), &body)
    }

    pub fn run_states(&self) -> States {
        store::read(&self.internal(schedule::STATE))
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    /// One pass. Surfaces deferrals that came due, then runs every schedule
    /// that is due.
    ///
    /// One pass that returns; the app calls it on a timer while open.
    pub fn tick(&self) -> Result<Tick> {
        // GitHub being unreachable, or gh missing, must not stop a deferral
        // coming back or a schedule firing; `uplink prs` reports it.
        let _ = self.refresh_prs(false);
        let _ = self.deliver_feedback();
        // Control is always on: a pass is also what brings it back if it died.
        let _ = self.control_up();
        let now = time::now_ms();
        let mut t = Tick {
            surfaced: self.surface_due().into_iter().map(|u| u.slug).collect(),
            fired: Vec::new(),
        };

        let mut list = self.schedules();
        let mut states = self.run_states();
        let mut changed = false;

        for entry in &mut list {
            let key = entry.key();
            let last = states.get(&key).and_then(|s| s.last_run);

            // First sight stamps without firing, so a cron that predates this
            // machine does not replay every occurrence it missed.
            if last.is_none() {
                states.entry(key).or_default().last_run = Some(now);
                continue;
            }
            if self.inert(entry) || !entry.due(last, now) {
                continue;
            }

            let scheduled = entry
                .spec()
                .and_then(|sp| match sp {
                    schedule::Spec::At(at) => Some(at),
                    schedule::Spec::Cron(c) => c.previous(now),
                    schedule::Spec::Every(_) => last,
                })
                .unwrap_or(now);

            let (ok, output) = self.run(entry, scheduled);
            states.insert(
                key,
                RunState {
                    last_run: Some(now),
                    ok: Some(ok),
                    output,
                },
            );
            // A one-shot records that it fired in the tracked file, so it
            // cannot fire again on another clone of the workspace.
            if matches!(entry.spec(), Some(schedule::Spec::At(_))) {
                entry.fired_at = Some(time::to_rfc3339(now));
                changed = true;
            }
            t.fired.push((entry.title.clone(), ok));
        }

        if changed {
            self.save_schedules(&list)?;
        }
        self.save_states(&states)?;
        Ok(t)
    }

    /// Turns an entry on or off. Its run state is untouched, so an entry
    /// switched back on carries on from its last run rather than replaying.
    pub fn set_enabled(&self, key: &str, on: bool) -> Result<()> {
        let mut list = self.schedules();
        let entry = list
            .iter_mut()
            .find(|s| s.key() == key)
            .ok_or_else(|| Error::NoSuchSchedule(key.to_string()))?;
        entry.enabled = on;
        self.save_schedules(&list)
    }

    /// Runs one entry now, whatever its schedule says — `uplink sched run`.
    pub fn run_now(&self, key: &str) -> Result<bool> {
        let entry = self
            .schedules()
            .into_iter()
            .find(|s| s.key() == key)
            .ok_or_else(|| Error::NoSuchSchedule(key.to_string()))?;
        let (ok, output) = self.run(&entry, time::now_ms());
        let mut states = self.run_states();
        states.insert(
            key.to_string(),
            RunState {
                last_run: Some(time::now_ms()),
                ok: Some(ok),
                output,
            },
        );
        self.save_states(&states)?;
        Ok(ok)
    }

    /// Why an entry will not fire even though it is enabled: its unit is
    /// closed, or gone.
    pub fn inert(&self, entry: &Schedule) -> bool {
        match &entry.unit {
            None => false,
            Some(slug) => match self.unit(slug) {
                Err(_) => true,
                Ok(u) => u.state() == State::Closed,
            },
        }
    }

    // ===== private =====

    /// Through a shell, so an entry can be a pipeline. A unit-scoped entry
    /// runs from that unit's folder.
    fn run(&self, entry: &Schedule, scheduled: i64) -> (bool, String) {
        let dir = entry
            .unit
            .as_ref()
            .map(|s| self.root.join(UNITS).join(s))
            .unwrap_or_else(|| self.root.clone());
        let out = crate::spawn::command("sh", &self.space.env)
            .arg("-c")
            .arg(&entry.command)
            .current_dir(&dir)
            .env(schedule::SCHEDULED_AT, time::to_rfc3339(scheduled))
            .env("UPLINK_WORKSPACE", &self.root)
            .output();
        match out {
            Err(e) => (false, e.to_string()),
            Ok(o) => {
                let mut text = String::from_utf8_lossy(&o.stdout).to_string();
                text.push_str(&String::from_utf8_lossy(&o.stderr));
                (o.status.success(), tail(&text))
            }
        }
    }

    fn save_states(&self, states: &States) -> Result<()> {
        let body = serde_json::to_string_pretty(states).map_err(|e| Error::Invalid {
            what: "run state".into(),
            value: e.to_string(),
        })?;
        store::write(&self.internal(schedule::STATE), &body)
    }

    /// The open or deferred unit whose agent owns a PR's feedback: the one
    /// whose next open task names it, else the first that lists it. One
    /// owner, so two agents never push to the same branch.
    fn owner_of(&self, key: &str) -> Option<String> {
        let names = |u: &Unit| {
            u.prs()
                .iter()
                .any(|p| self.pr_key(&p.pr).as_deref() == Some(key))
        };
        let mut candidates: Vec<Unit> = self
            .units()
            .into_iter()
            .filter(|u| u.state() != State::Closed && names(u))
            .collect();
        // The reviewer only watches; a unit working on the PR owns it.
        if candidates.iter().any(|u| u.slug != REVIEWER) {
            candidates.retain(|u| u.slug != REVIEWER);
        }
        candidates
            .iter()
            .find(|u| {
                u.tasks().iter().any(|t| {
                    !t.done
                        && t.refs
                            .iter()
                            .any(|r| self.pr_key(r).as_deref() == Some(key))
                })
            })
            .or(candidates.first())
            .map(|u| u.slug.clone())
    }

    /// A `Requested` event for each PR waiting on your review that the
    /// reviewer neither lists nor has waiting for it. Its list is the record of
    /// what it was handed, so a PR it never wrote down comes round again.
    fn unhanded(&self, cache: &Cache, outbox: &Outbox) -> Vec<github::Event> {
        cache
            .requested
            .iter()
            .filter(|r| !self.handed(&r.key, outbox))
            .map(|r| github::Event {
                key: r.key.clone(),
                kind: github::Kind::Requested,
                by: Some(r.author.clone()),
            })
            .collect()
    }

    /// Whether the reviewer lists `key`, or has it waiting.
    fn handed(&self, key: &str, outbox: &Outbox) -> bool {
        let listed = self.unit(REVIEWER).is_ok_and(|u| {
            u.prs()
                .iter()
                .any(|p| self.pr_key(&p.pr).as_deref() == Some(key))
        });
        listed || self.queued(key, outbox)
    }

    fn queued(&self, key: &str, outbox: &Outbox) -> bool {
        outbox
            .0
            .get(REVIEWER)
            .is_some_and(|q| q.iter().any(|e| e.key == key))
    }

    fn write_unit(&self, slug: &str, title: &str, brief: &str, front: &str) -> Result<Unit> {
        let dir = self.root.join(UNITS).join(slug);
        let opened = time::to_rfc3339(time::now_ms());
        let mut body = format!(
            "---\n{}: open\n{}: {opened}\n{front}---\n\n# {title}\n",
            unit::STATE,
            unit::OPENED
        );
        if !brief.trim().is_empty() {
            body.push('\n');
            body.push_str(brief.trim());
            body.push('\n');
        }
        store::write(&dir.join(README), &body)?;
        self.read_unit(slug, &dir)
    }

    fn check_task(&self, slug: &str, index: usize) -> Result<()> {
        if index >= self.unit(slug)?.tasks().len() {
            return Err(Error::NoSuchTask {
                slug: slug.to_string(),
                index,
            });
        }
        Ok(())
    }

    fn read_unit(&self, slug: &str, dir: &Path) -> Result<Unit> {
        let body = store::read(&dir.join(README))?;
        Ok(Unit::new(
            slug,
            dir,
            Doc::parse_with(body, self.config.clone()),
        ))
    }

    fn internal(&self, name: &str) -> PathBuf {
        self.root.join(INTERNAL).join(name)
    }
}

/// Whether this directory is an uplink workspace.
///
/// Neither `units/` nor `.uplink/` can answer that on its own: other tools keep
/// a `units/` folder — forge does — and `~/.uplink/` is where uplink's own
/// machine-local config lives, which would make HOME a workspace and quietly
/// fill it with units. So `create` leaves an explicit marker and this reads
/// it.
pub fn is_workspace(root: &Path) -> bool {
    root.join(INTERNAL).join(MARKER).is_file()
}

// ===== private =====

/// Enough of a command's output to see what happened, from the end.
/// What a resumed agent is told. It knows the unit already; it needs to know
/// time has passed, and why it was put down.
fn back_prompt(because: &str) -> String {
    match because.trim() {
        "" => "Back from a deferral. Pick up where you left off.".to_string(),
        why => format!(
            "Back from a deferral (it was put down because: {why}). Pick up where you left off."
        ),
    }
}

fn clone_repo(full: &str, into: &Path, env: &crate::spawn::Env) -> Result<()> {
    let out = crate::spawn::command("gh", env)
        .args(["repo", "clone", full])
        .arg(into)
        .args(["--", "--quiet"])
        .output()
        .map_err(|e| Error::Invalid {
            what: "gh".into(),
            value: e.to_string(),
        })?;
    if !out.status.success() {
        return Err(Error::Invalid {
            what: format!("gh repo clone {full}"),
            value: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(())
}

fn tail(text: &str) -> String {
    const MAX: usize = 2000;
    let t = text.trim();
    if t.len() <= MAX {
        return t.to_string();
    }
    let cut = t.len() - MAX;
    let cut = t
        .char_indices()
        .map(|(i, _)| i)
        .find(|i| *i >= cut)
        .unwrap_or(t.len());
    format!("…{}", &t[cut..])
}

fn split_anchor(target: &str) -> (&str, &str) {
    match target.find('#') {
        Some(i) => (&target[..i], &target[i..]),
        None => (target, ""),
    }
}

/// A `../`-style path from a unit folder to a note.
fn relative(from: &Path, to: &Path) -> String {
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = to.components().collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut out = String::new();
    for _ in shared..from.len() {
        out.push_str("../");
    }
    for (i, c) in to[shared..].iter().enumerate() {
        if i > 0 {
            out.push('/');
        }
        out.push_str(&c.as_os_str().to_string_lossy());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn requested(key: &str) -> github::Requested {
        github::Requested {
            key: key.into(),
            title: String::new(),
            url: String::new(),
            author: "alex".into(),
            updated: String::new(),
        }
    }

    #[test]
    fn the_reviewer_is_handed_what_its_ledger_lacks() {
        let root = std::env::temp_dir().join(format!("uplink-unhanded-{}", std::process::id()));
        let ws = Workspace::create(&root).unwrap();
        let u = ws.reviewer().unwrap();
        let src = format!(
            "{}- [acme/feed#3](https://github.com/acme/feed/pull/3) — approved\n",
            u.doc.source()
        );
        store::write(&u.file(), &src).unwrap();
        let cache = Cache {
            requested: vec![requested("acme/feed#3"), requested("acme/feed#4")],
            ..Cache::default()
        };

        let mut outbox = Outbox::default();
        let keys: Vec<String> = ws
            .unhanded(&cache, &outbox)
            .into_iter()
            .map(|e| e.key)
            .collect();
        assert_eq!(keys, ["acme/feed#4"]);

        outbox.push(REVIEWER, ws.unhanded(&cache, &outbox).remove(0));
        assert!(ws.unhanded(&cache, &outbox).is_empty(), "queued once");

        assert_eq!(ws.verdicts()["acme/feed#3"], "approved");
        std::fs::remove_dir_all(&root).ok();
    }
}
