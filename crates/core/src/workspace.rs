//! The workspace — an explicit context, never ambient.
//!
//! Every operation hangs off a `Workspace`, so there are no globals, nothing
//! read from the environment behind your back, and a test is a temp
//! directory.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use uplink_md::{Actor, Config, Doc, Mark};

use crate::agent::{self, Agent};
use crate::auto::Auto;
use crate::checkout::{self, Checkout};
use crate::config::{Git, Github, Reviews};
use crate::control;
use crate::feedback::{self, News, Outbox};
use crate::github::{self, Cache};
use crate::http;
use crate::note::{self, Note};
use crate::queue::Queue;
use crate::review;
use crate::schedule::{self, RunState, Schedule, States};
use crate::session::{self, Space};
use crate::skills;
use crate::store;
use crate::time;
use crate::unit::{self, Phase, State, Unit};
use crate::watch::{self, Subject, Watches};
use crate::when;
use crate::{Error, Result};

// ===== constants =====

/// Committed work: one folder per unit.
pub const UNITS: &str = "units";
/// Closed units, moved here whole.
pub const CLOSED: &str = "closed";
/// Durable prose. Subfolders are the agent's business, never the user's.
pub const NOTES: &str = "notes";
/// Rebuildable and gitignored.
pub const INTERNAL: &str = ".uplink";
/// The unit.
pub const README: &str = "README.md";
/// How many units can be pinned for one week.
pub const WEEK_MAX: usize = 5;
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
/// The units pinned for this week, with when each was pinned.
const WEEK: &str = "week.json";
/// What GitHub last said about each PR. Fetched, machine-local, ignored.
const PRS: &str = "prs.state.json";
const PRS_LOCK: &str = "prs.lock";
const PRS_DUE: &str = "prs.due";
const GITIGNORE: &str = ".gitignore";
const FEEDBACK_SKILL: &str = "uplink-pr-feedback";
const SLACK_SKILL: &str = "uplink-slack";
const FEEDBACK_LOCK: &str = "feedback.lock";
/// When each unit's agent last ticked a task naming a PR, by `slug owner/repo#n`.
const TICKED: &str = "ticked.state.json";
/// What in the workspace is rebuildable, machine-specific, or not ours: logs
/// are what an agent leaves in a unit's folder, and they carry whatever it
/// was debugging.
const IGNORED: &[&str] = &[
    "/.cache/",
    "/.uplink/seen.json",
    "/.uplink/week.json",
    "/.uplink/sessions/",
    "/.uplink/*.state.json",
    "/.uplink/*.lock",
    "/.uplink/checkouts/",
    "/.uplink/repos/",
    "/.uplink/reviews/",
    "/.claude/settings.local.json",
    "*.log",
];

// ===== public types =====

pub struct Workspace {
    root: PathBuf,
    config: Config,
    /// What a session is started with — deferral stops and resumes agents
    /// itself, so the workspace has to know how to run one.
    agent: Arc<dyn Agent>,
    /// Where bare `repo#n` refs live, and how often to ask GitHub about them.
    github: Github,
    /// `[reviews]`: the round limit and the review loop.
    reviews: Reviews,
    git: Git,
    space: Space,
    /// `[paths]`: where this machine keeps a repo's canonical clone.
    clones: BTreeMap<String, PathBuf>,
    /// `[plugins]`, both layers merged.
    plugins: BTreeMap<String, bool>,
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
            agent: agent::from_config("claude", None, &[], false),
            github: Github::default(),
            reviews: Reviews::default(),
            git: Git::default(),
            space: Space::default(),
            clones: BTreeMap::new(),
            plugins: BTreeMap::new(),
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

    /// Lays out an empty workspace: folders and ignore lines. What its agent
    /// reads comes from [`Self::instruct`] and [`Self::ensure_skills`], once
    /// it is opened with that agent.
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
        Ok(ws)
    }

    /// The heading vocabulary this workspace's files are read with.
    pub fn with_config(mut self, config: Config) -> Self {
        self.config = config;
        self
    }

    pub fn with_agent(mut self, agent: Arc<dyn Agent>) -> Self {
        self.agent = agent;
        self
    }

    pub fn with_github(mut self, github: Github) -> Self {
        self.github = github;
        self
    }

    pub fn with_reviews(mut self, reviews: Reviews) -> Self {
        self.reviews = reviews;
        self
    }

    pub fn with_git(mut self, git: Git) -> Self {
        self.git = git;
        self
    }

    /// How often `[git] sync` asks for a pass, in ms; `None` while off.
    pub fn sync_every(&self) -> Option<i64> {
        schedule::duration(self.git.sync.as_deref()?.trim())
    }

    /// Commits what changed, rebases on the upstream and pushes; how many
    /// files it committed.
    pub fn sync(&self) -> Result<usize> {
        crate::git::sync(&self.root, &self.space.env)
    }

    pub fn auto(&self) -> Option<&Auto> {
        self.reviews.auto.as_ref()
    }

    pub fn max_rounds(&self) -> u32 {
        self.reviews.max_rounds
    }

    pub fn with_space(mut self, space: Space) -> Self {
        self.space = space;
        self
    }

    pub fn with_clones(mut self, clones: BTreeMap<String, PathBuf>) -> Self {
        self.clones = clones;
        self
    }

    pub fn with_plugins(mut self, plugins: BTreeMap<String, bool>) -> Self {
        self.plugins = plugins;
        self
    }

    /// Whether this workspace's config switches `plugin` off. A workspace can
    /// only switch off a plugin the base config runs.
    pub fn switched_off(&self, plugin: &str) -> bool {
        self.plugins.get(plugin) == Some(&false)
    }

    pub fn space(&self) -> &Space {
        &self.space
    }

    // ----- control -----

    /// The pinned unit control is, made on first use with the conversation
    /// control was on before it was a unit.
    pub fn ensure_control(&self) -> Result<Unit> {
        if let Ok(u) = self.unit(control::NAME) {
            return Ok(u);
        }
        let mut front = format!("{}: true\n", unit::PINNED);
        let old = control::State::read(&self.root).session;
        if !old.is_empty() {
            front.push_str(&format!("{}: {old}\n", unit::SESSION));
        }
        self.write_unit(
            control::NAME,
            "Control",
            "The standing agent: anything said before it is decided where it belongs.",
            &front,
        )
    }

    /// Starts control if it is down and not deferred; true when it started it.
    pub fn control_up(&self) -> Result<bool> {
        if self.ensure_control()?.state() == State::Deferred {
            return Ok(false);
        }
        self.start(control::NAME, None)
    }

    pub fn tell_control(&self, body: &str) -> Result<()> {
        self.ensure_control()?;
        self.prompt(control::NAME, body)
    }

    /// The unit `slug`; made, pinned, if there is none.
    pub fn ensure_pinned(&self, slug: &str, title: &str, brief: &str) -> Result<Unit> {
        if let Ok(u) = self.unit(slug) {
            return Ok(u);
        }
        if unit::slugify(slug) != slug {
            return Err(Error::Invalid {
                what: "unit slug".into(),
                value: slug.into(),
            });
        }
        self.write_unit(slug, title, brief, &format!("{}: true\n", unit::PINNED))
    }

    /// What a SessionStart hook reports: the conversation the agent is on
    /// now, kept so the next start resumes it. No slug: control.
    pub fn keep_session(&self, slug: Option<&str>, id: &str) -> Result<()> {
        let slug = slug.unwrap_or(control::NAME);
        if self.unit(slug)?.session() != Some(id) {
            self.update(slug, |d| {
                d.set_front(unit::SESSION, id);
            })?;
        }
        Ok(())
    }

    // ----- PRs -----

    /// `[github] org`: the owner of a bare `repo#n`.
    pub fn org(&self) -> Option<&str> {
        self.github.org.as_deref()
    }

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

    /// Asks GitHub about every PR an open or deferred unit names, and every
    /// PR under review, once the rate-limit budget allows or when `force`.
    /// One fetch at a time across processes. Returns whether GitHub's answer
    /// changed.
    pub fn refresh_prs(&self, force: bool) -> Result<bool> {
        self.refresh_github(force).map(|(changed, _)| changed)
    }

    /// Has the next GitHub poll run as if forced.
    pub fn refresh_prs_soon(&self) -> Result<()> {
        store::write(&self.internal(PRS_DUE), "")
    }

    /// Asks GitHub about the PRs units name, the PRs under review and what
    /// units watch, when the poll is due, and routes what happened since the
    /// last ask. Returns whether what the board shows changed, and the events.
    pub fn refresh_github(&self, force: bool) -> Result<(bool, Vec<github::Event>)> {
        let _lock = store::lock(&self.internal(PRS_LOCK))?;
        let poll = self.github.poll_secs.unwrap_or(github::DEFAULT_POLL_SECS);
        let previous = self.prs();
        let due = std::fs::remove_file(self.internal(PRS_DUE)).is_ok();
        if !force && !due && time::now_ms() < previous.next_ms(poll) {
            return Ok((false, Vec::new()));
        }
        let units = self.units();
        let open: BTreeSet<&str> = units
            .iter()
            .filter(|u| u.state() != State::Closed)
            .map(|u| u.slug.as_str())
            .collect();
        let watches = self.watches();
        let watched = |pick: fn(&Subject) -> Option<&github::Key>| {
            let mut keys: Vec<github::Key> = watches
                .0
                .iter()
                .filter(|w| open.contains(w.unit.as_str()))
                .filter_map(|w| pick(&w.subject))
                .cloned()
                .collect();
            keys.sort();
            keys.dedup();
            keys
        };
        let mut keys: Vec<github::Key> = units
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
        keys.extend(
            self.reviews()
                .into_iter()
                .flat_map(|r| r.prs.into_iter().map(|p| p.key)),
        );
        keys.extend(watched(|s| match s {
            Subject::Pr { key } => Some(key),
            _ => None,
        }));
        keys.sort();
        keys.dedup();
        let issues = watched(|s| match s {
            Subject::Issue { key } => Some(key),
            _ => None,
        });
        let runs = watched(|s| match s {
            Subject::Run { key } => Some(key),
            _ => None,
        });
        let (cache, events) = github::fetch(&keys, &issues, &runs, &previous, &self.space.env)?;
        let changed = cache.prs != previous.prs;
        cache.write(&self.internal(PRS))?;
        for e in &events {
            self.route(&News::Github(e.clone()), None)?;
        }
        Ok((changed, events))
    }

    /// Puts `news` in the outbox of each unit it is for: the units that watch
    /// what it is about, and, with `[reviews] feedback`, the unit that owns
    /// the PR. News none of them takes goes to `fallback`. News that something
    /// finished ends the watches on it. Returns the units.
    pub fn route(&self, news: &News, fallback: Option<&str>) -> Result<Vec<String>> {
        let _lock = store::lock(&self.internal(FEEDBACK_LOCK))?;
        let mut watches = self.watches();
        let mut units = match news {
            News::Github(e) => watches.units(|s| s.github() == Some(&e.key)),
            News::Slack(r) => self.thread_units(&r.channel, &r.thread),
        };
        if let News::Github(e) = news
            && self.reviews.feedback
            && let Some(owner) = self.owner_of(&e.key)
            && !units.contains(&owner)
        {
            units.push(owner);
        }
        if units.is_empty() {
            units.extend(fallback.map(str::to_string));
        }
        if !units.is_empty() {
            let path = self.internal(feedback::FILE);
            let mut outbox = Outbox::read(&path);
            for slug in &units {
                outbox.push(slug, news.clone());
            }
            outbox.write(&path)?;
        }
        if let News::Github(e) = news
            && e.kind.ends()
        {
            let before = watches.0.len();
            watches.0.retain(|w| w.subject.github() != Some(&e.key));
            if watches.0.len() != before {
                watches.write(&self.internal(watch::FILE))?;
            }
        }
        Ok(units)
    }

    /// What units watch, beyond the PRs they name.
    pub fn watches(&self) -> Watches {
        Watches::read(&self.internal(watch::FILE))
    }

    /// What `kind` and `args` name, as [`Subject::parse`] reads them under
    /// the workspace's org.
    pub fn subject(&self, kind: &str, args: &[String]) -> Result<Subject> {
        Subject::parse(kind, args, self.github.org.as_deref())
    }

    /// Watches `subject` for `slug`; false when it was already.
    pub fn watch(&self, slug: &str, subject: Subject) -> Result<bool> {
        self.unit(slug)?;
        let _lock = store::lock(&self.internal(FEEDBACK_LOCK))?;
        let mut w = self.watches();
        let added = w.add(subject, slug);
        w.write(&self.internal(watch::FILE))?;
        Ok(added)
    }

    /// Stops watching `subject` for `slug`; false when it was not.
    pub fn unwatch(&self, slug: &str, subject: &Subject) -> Result<bool> {
        let _lock = store::lock(&self.internal(FEEDBACK_LOCK))?;
        let mut w = self.watches();
        let removed = w.remove(subject, Some(slug));
        w.write(&self.internal(watch::FILE))?;
        Ok(removed)
    }

    /// The units not closed that watch the Slack thread `thread` in `channel`.
    pub fn thread_units(&self, channel: &str, thread: &str) -> Vec<String> {
        let mut units = self.watches().units(|s| {
            matches!(s, Subject::Slack { channel: c, thread: t } if c == channel && t == thread)
        });
        units.retain(|slug| self.unit(slug).is_ok());
        units
    }

    // ----- reviews -----

    /// Hands `prs` — links, `owner/repo#n`, or `repo#n` under the org — to one
    /// reviewer session with your `note`, and starts it; `auto` when the
    /// review loop picked them. PRs that are all in one review already find
    /// it. Returns the review and whether it is new.
    pub fn review(&self, prs: &[String], note: &str, auto: bool) -> Result<(review::Review, bool)> {
        let mut keys: Vec<github::Key> = Vec::new();
        for pr in prs {
            let key = self.review_key(pr)?;
            let stack = github::stack(&key, &self.space.env).unwrap_or_else(|e| {
                eprintln!("uplink: the stack of {key}: {e}");
                vec![key]
            });
            for key in stack {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        let Some(first) = keys.first() else {
            return Err(Error::Invalid {
                what: "a PR".into(),
                value: String::new(),
            });
        };
        if let Some(r) = keys.iter().find_map(|k| self.review_of(k)) {
            return self.join_review(r, &keys);
        }
        let internal = self.root.join(INTERNAL);
        let review = review::Review {
            id: review::new_id(&internal, first),
            note: note.trim().to_string(),
            session: session::new_id(),
            prs: keys
                .into_iter()
                .map(|key| review::PrReview {
                    key,
                    round: 1,
                    ..review::PrReview::default()
                })
                .collect(),
            auto,
            paused: false,
        };
        review::write(&internal, &review)?;
        self.refresh_prs_soon()?;
        review::start(&self.root, &self.space, &*self.agent, &review, None)?;
        Ok((review, true))
    }

    /// Picks up the open PRs the review loop's rules match and updated since
    /// `since`, each as an auto review, oldest-updated first, while fewer than `max_live` auto reviews
    /// wait on a draft. Returns the PRs it picked up.
    /// Whether drafts you have not sent reached `[reviews.auto] max_backlog`,
    /// so the review loop picks up no more PRs.
    pub fn backlog_full(&self) -> bool {
        let Some(max) = self.reviews.auto.as_ref().and_then(|a| a.max_backlog) else {
            return false;
        };
        let waiting = self
            .reviews()
            .iter()
            .flat_map(|r| &r.prs)
            .filter(|p| p.draft.as_ref().is_some_and(|d| d.submitted.is_none()))
            .count();
        waiting >= max
    }

    pub fn intake(&self) -> Result<Vec<github::Key>> {
        let Some(auto) = &self.reviews.auto else {
            return Ok(Vec::new());
        };
        if self.backlog_full() {
            return Ok(Vec::new());
        }
        let reviews = self.reviews();
        let live = reviews
            .iter()
            .filter(|r| r.auto)
            .flat_map(|r| &r.prs)
            .filter(|p| p.draft.as_ref().is_none_or(|d| d.redraft.is_some()))
            .count();
        let room = auto.max_live.saturating_sub(live);
        let org = self.github.org.as_deref();
        let scopes = auto.scopes(org);
        if room == 0 || scopes.is_empty() {
            return Ok(Vec::new());
        }
        let env = &self.space.env;
        let viewer = http::viewer(env)?;
        let reviewing: BTreeSet<&str> = reviews
            .iter()
            .flat_map(|r| r.prs.iter().map(|p| p.key.as_str()))
            .collect();
        let found: BTreeMap<github::Key, github::Found> =
            github::search(&scopes, &viewer, auto.since.as_deref(), env)?
                .into_iter()
                .filter(|f| (auto.bots || !f.bot) && !reviewing.contains(f.key.as_str()))
                .filter(|f| {
                    !f.mine
                        .as_ref()
                        .is_some_and(|m| m.state == "APPROVED" || m.commit == f.head)
                })
                .map(|f| (f.key.clone(), f))
                .collect();
        let want: Vec<github::Key> = found
            .values()
            .filter(|f| {
                auto.rule_for(&f.key, &f.author, f.requested, None, org)
                    .is_none()
            })
            .filter(|f| auto.wants_files(&f.key, &f.author, f.requested, org))
            .map(|f| f.key.clone())
            .collect();
        let files = if want.is_empty() {
            BTreeMap::new()
        } else {
            github::files(&want, env)?
        };
        let mut picked: Vec<(github::Found, usize)> = found
            .into_values()
            .filter_map(|f| {
                let files = files.get(&f.key).map(Vec::as_slice);
                let rule = auto.rule_for(&f.key, &f.author, f.requested, files, org)?;
                Some((f, rule))
            })
            .collect();
        picked.sort_by(|(a, _), (b, _)| a.updated.cmp(&b.updated));
        let mut keys = Vec::new();
        for (f, rule) in picked.into_iter().take(room) {
            let note = format!("Picked up by the review loop: rule {rule} in [reviews.auto].");
            self.review(std::slice::from_ref(&f.key), &note, true)?;
            keys.push(f.key);
        }
        Ok(keys)
    }

    /// Every review.
    pub fn reviews(&self) -> Vec<review::Review> {
        review::list(&self.root.join(INTERNAL))
    }

    /// The review `key` is in.
    pub fn review_of(&self, key: &str) -> Option<review::Review> {
        self.reviews().into_iter().find(|r| r.pr(key).is_some())
    }

    /// Stops watching `key`. A review left with no PR goes, and its session
    /// with it.
    pub fn forget_review(&self, key: &str) -> Result<()> {
        let Some(mut r) = self.review_of(key) else {
            return Ok(());
        };
        r.prs.retain(|p| p.key != key);
        self.keep_review(&r)
    }

    /// Pauses or resumes the re-reviews of the review `key` is in; returns
    /// its id and whether it is now paused.
    pub fn pause_review(&self, key: &str) -> Result<(String, bool)> {
        let mut r = self
            .review_of(key)
            .ok_or_else(|| Error::NoSuchReview(key.to_string()))?;
        r.paused = !r.paused;
        self.keep_review(&r)?;
        Ok((r.id, r.paused))
    }

    /// Takes the draft of `pr` that review `id`'s agent hands over; returns
    /// the PR's key.
    pub fn draft_review(&self, id: &str, pr: &str, text: &str) -> Result<github::Key> {
        let draft = review::parse(text)?;
        let key = self.review_key(pr)?;
        let internal = self.root.join(INTERNAL);
        let mut r =
            review::read(&internal, id).ok_or_else(|| Error::NoSuchReview(id.to_string()))?;
        let auto = r.auto;
        let p = r.pr_mut(&key).ok_or_else(|| Error::NotInReview {
            key: key.clone(),
            id: id.to_string(),
        })?;
        let rules = store::read(&self.root.join(review::RULES)).unwrap_or_default();
        p.draft = Some(review::take(draft, auto, &rules));
        review::write(&internal, &r)?;
        Ok(key)
    }

    /// Applies your edit to `key`'s draft.
    pub fn edit_draft(&self, key: &str, edit: impl FnOnce(&mut review::Draft)) -> Result<()> {
        self.edit_pr_review(key, |p| match p.draft.as_mut() {
            Some(d) => {
                edit(d);
                Ok(())
            }
            None => Err(Error::NoDraft(key.to_string())),
        })
    }

    /// Applies `edit` to `key` in its review, and writes it when `edit` is
    /// fine with it.
    pub fn edit_pr_review(
        &self,
        key: &str,
        edit: impl FnOnce(&mut review::PrReview) -> Result<()>,
    ) -> Result<()> {
        let mut r = self
            .review_of(key)
            .ok_or_else(|| Error::NoDraft(key.to_string()))?;
        edit(
            r.pr_mut(key)
                .ok_or_else(|| Error::NoDraft(key.to_string()))?,
        )?;
        review::write(&self.root.join(INTERNAL), &r)
    }

    /// Records review `id`'s conversation, which `/clear` replaces.
    pub fn keep_review_session(&self, id: &str, session: &str) -> Result<()> {
        let internal = self.root.join(INTERNAL);
        let mut r =
            review::read(&internal, id).ok_or_else(|| Error::NoSuchReview(id.to_string()))?;
        if r.session != session {
            r.session = session.to_string();
            review::write(&internal, &r)?;
        }
        Ok(())
    }

    /// Starts review `id`'s session if it is down; true if it did.
    pub fn review_up(&self, id: &str) -> Result<bool> {
        let r = review::read(&self.root.join(INTERNAL), id)
            .ok_or_else(|| Error::NoSuchReview(id.to_string()))?;
        review::start(&self.root, &self.space, &*self.agent, &r, None)
    }

    /// Types `text` at review `id`'s session, starting it if it is down.
    pub fn tell_review(&self, id: &str, text: &str) -> Result<()> {
        let r = review::read(&self.root.join(INTERNAL), id)
            .ok_or_else(|| Error::NoSuchReview(id.to_string()))?;
        review::tell(&self.root, &self.space, &*self.agent, &r, text)
    }

    /// Drops the PRs that merged or closed, and asks each session for the
    /// re-reviews that are due. Returns whether anything changed.
    pub fn review_rounds(&self) -> bool {
        let cache = self.prs();
        let now = time::now_ms();
        let mut changed = false;
        for mut r in self.reviews() {
            let before = r.prs.len();
            r.prs.retain(|p| {
                !cache
                    .prs
                    .get(&p.key)
                    .is_some_and(|pr| matches!(pr.state.as_str(), "merged" | "closed"))
            });
            let mut asks = Vec::new();
            for p in &mut r.prs {
                let Some(pr) = cache.prs.get(&p.key) else {
                    continue;
                };
                if !r.paused
                    && review::next(p, pr, self.reviews.max_rounds, now) == review::Next::Due
                {
                    let since = pr.mine.as_ref().map_or("", |m| m.commit.as_str());
                    asks.push(review::again(&p.key, since, &pr.head, pr.unresolved));
                    p.asked = Some(review::state(pr));
                    p.round += 1;
                    if let Some(d) = &mut p.draft {
                        d.redraft = Some(time::to_rfc3339(time::now_ms()));
                    }
                }
            }
            if r.prs.len() == before && asks.is_empty() {
                continue;
            }
            changed = true;
            if self.keep_review(&r).is_ok() && !asks.is_empty() {
                let _ = review::tell(&self.root, &self.space, &*self.agent, &r, &asks.join("\n"));
            }
        }
        changed
    }

    /// Hands each unit's waiting news to its agent, if it can take it now;
    /// the rest waits for a later pass. Returns the units it reached.
    pub fn deliver_feedback(&self) -> Result<Vec<String>> {
        let _lock = store::lock(&self.internal(FEEDBACK_LOCK))?;
        let path = self.internal(feedback::FILE);
        let mut outbox = Outbox::read(&path);
        if outbox.0.is_empty() {
            return Ok(Vec::new());
        }
        let prs = self.prs();
        let ticked = store::read_map(&self.internal(TICKED));
        let mut reached = Vec::new();
        outbox.0.retain(|slug, events| {
            let Ok(u) = self.unit(slug) else {
                return false;
            };
            events.retain(|n| {
                let News::Github(e) = n else { return true };
                !n.known(
                    ticked.get(&format!("{slug} {}", e.key)).copied(),
                    prs.prs.get(&e.key).and_then(|p| p.merged.as_deref()),
                )
            });
            if events.is_empty() {
                return false;
            }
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
                events.iter().any(News::actionable)
            };
            if !ready {
                return true;
            }
            let text = feedback::compose(events, FEEDBACK_SKILL, SLACK_SKILL);
            if let Err(e) = self.prompt(slug, &text) {
                eprintln!("uplink: cannot hand {slug} its news: {e}");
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

    /// `extra`: the skills the plugins switched on ship, as (name, SKILL.md).
    pub fn ensure_skills(&self, extra: &[(&str, &str)]) -> Result<Vec<PathBuf>> {
        skills::ensure(&self.root, self.agent.skills_dir(), extra)
    }

    /// The workspace's instructions file, written only if it has none.
    pub fn instruct(&self) -> Result<Option<PathBuf>> {
        skills::instruct(&self.root, self.agent.instructions())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The agent CLI its sessions run.
    pub fn agent(&self) -> &Arc<dyn Agent> {
        &self.agent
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
            if let Some(slug) = dir.file_name().map(|s| s.to_string_lossy().to_string())
                && let Ok(u) = self.read_unit(&slug, &dir)
            {
                out.push(u);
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

    pub fn add_task(&self, slug: &str, who: Actor, mark: Option<Mark>, does: &str) -> Result<Unit> {
        let does = does.trim().to_string();
        self.update(slug, |d| {
            d.add_task(who, &does);
            d.set_mark(d.tasks().len().saturating_sub(1), mark);
        })
    }

    /// Sets a task's mark, or clears it with `None`.
    pub fn mark_task(&self, slug: &str, index: usize, mark: Option<Mark>) -> Result<Unit> {
        self.check_task(slug, index)?;
        self.update(slug, |d| {
            d.set_mark(index, mark);
        })
    }

    /// Ticks a task — what an agent calls as it finishes one. Nobody ticks by
    /// hand; a checklist you have to maintain is the chore being removed.
    pub fn tick_task(&self, slug: &str, index: usize) -> Result<Unit> {
        self.check_task(slug, index)?;
        self.update(slug, |d| {
            d.tick(index);
        })
    }

    /// Notes that `session` ticked a task, when it is the unit's own agent, so
    /// a merge it has already dealt with is not news to it.
    pub fn note_tick(&self, slug: &str, index: usize, session: &str) -> Result<()> {
        if session::slug_of(&self.space, session) != Some(slug) {
            return Ok(());
        }
        let u = self.unit(slug)?;
        let keys: Vec<_> = u
            .tasks()
            .get(index)
            .into_iter()
            .flat_map(|t| &t.refs)
            .filter_map(|r| self.pr_key(r))
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        let _lock = store::lock(&self.internal(FEEDBACK_LOCK))?;
        let path = self.internal(TICKED);
        let mut ticked = store::read_map(&path);
        for key in keys {
            ticked.insert(format!("{slug} {key}"), time::now_ms());
        }
        store::write_map(&path, &ticked)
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
        if session::alive(&self.space, slug) {
            session::kill(&self.space, slug)?;
        }
        self.update(slug, move |d| {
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

    /// Back onto the board, on you: its agent stays stopped until you start
    /// it or talk to it.
    pub fn surface(&self, slug: &str) -> Result<Unit> {
        self.undefer(self.unit(slug)?)
    }

    /// Opens a deferred unit, carrying the time it was away into the counter.
    fn undefer(&self, u: Unit) -> Result<Unit> {
        let (_, away) = u.defers();
        let since: i64 = u
            .doc
            .front()
            .get(unit::DEFERRED_AT)
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let total = away + (time::now_ms() - since).max(0) * i64::from(since > 0);
        self.update(&u.slug, move |d| {
            d.set_front(unit::STATE, State::Open.as_str());
            d.set_front(unit::DEFERRED_MS, total.to_string());
            d.remove_front(unit::UNTIL);
            d.remove_front(unit::BECAUSE);
            d.remove_front(unit::DEFERRED_AT);
            d.remove_front(unit::RESUME);
        })
    }

    /// Pins a unit so it stands and is never closed, or unpins it.
    pub fn set_pinned(&self, slug: &str, on: bool) -> Result<Unit> {
        self.update(slug, |d| match on {
            true => d.set_front(unit::PINNED, "true"),
            false => d.remove_front(unit::PINNED),
        })
    }

    /// Closes a unit: stops its agent and moves its folder, whole, to
    /// `closed/`.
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
        let closed = self.root.join(CLOSED);
        store::mkdir(&closed)?;
        let mut to = closed.join(slug);
        let mut n = 2;
        while to.exists() {
            to = closed.join(format!("{slug}-{n}"));
            n += 1;
        }
        std::fs::rename(&u.path, &to).map_err(|source| Error::Write {
            path: to.clone(),
            source,
        })?;
        // Last: when the agent closes its own unit, this ends the command too.
        session::kill(&self.space, slug)?;
        self.read_unit(slug, &to)
    }

    /// Moves `closed/<slug>/` back to `units/<slug>/`, open. `slug` is the
    /// folder's name in `closed/`.
    pub fn reopen(&self, slug: &str) -> Result<Unit> {
        let from = self.root.join(CLOSED).join(slug);
        if !unit::is_unit(&from) {
            return Err(Error::NoSuchUnit(slug.to_string()));
        }
        let to = self.root.join(UNITS).join(slug);
        if to.exists() {
            return Err(Error::SlugTaken(slug.to_string()));
        }
        std::fs::rename(&from, &to).map_err(|source| Error::Write {
            path: to.clone(),
            source,
        })?;
        self.update(slug, |d| {
            d.set_front(unit::STATE, State::Open.as_str());
            d.remove_front(unit::CONCLUSION);
        })
    }

    /// What a session's hooks call. Writing the unit file is deliberate: the
    /// app's watcher fires on it, so the UI flips the moment a turn starts.
    ///
    /// Hooks fire on every tool call, so a phase the file already says is not
    /// written again — the watcher would reload the board for nothing.
    pub fn turn(&self, slug: &str, phase: Phase) -> Result<Unit> {
        let mut u = self.unit(slug)?;
        // Someone talking to a deferred unit's agent ends the deferral. An agent
        // that deferred its own unit is gone by its next hook.
        if phase == Phase::Agent
            && u.state() == State::Deferred
            && session::alive(&self.space, slug)
        {
            u = self.undefer(u)?;
        }
        // Another tool, or a subagent, reports in while the dialog is still up.
        if phase == Phase::Agent
            && u.asking()
            && session::dialog(&session::name(&self.space, slug)).is_some()
        {
            return Ok(u);
        }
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

    /// Moves on each unit marked as asking whose dialog is gone: no hook
    /// reports the answer, only the end of the tool it let run.
    pub fn settle_asking(&self) {
        for u in self.units().iter().filter(|u| u.asking()) {
            let name = session::name(&self.space, &u.slug);
            if !session::alive_at(&name) || session::dialog(&name).is_some() {
                continue;
            }
            let phase = match session::busy(&name) {
                true => Phase::Agent,
                false => Phase::You,
            };
            if let Err(e) = self.turn(&u.slug, phase) {
                eprintln!("uplink: {}: {e}", u.slug);
            }
        }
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

    /// The open units pinned this week, in the order they were pinned. Pins
    /// from before this Monday are over.
    pub fn week(&self) -> Vec<String> {
        let mut pins: Vec<(String, i64)> = self.pins().into_iter().collect();
        pins.sort_by_key(|(_, at)| *at);
        pins.into_iter().map(|(slug, _)| slug).collect()
    }

    /// Pins a unit for this week, at most [`WEEK_MAX`], or unpins it.
    pub fn set_week(&self, slug: &str, on: bool) -> Result<()> {
        self.unit(slug)?;
        let mut map = self.pins();
        match on {
            true if map.contains_key(slug) => return Ok(()),
            true if map.len() >= WEEK_MAX => {
                return Err(Error::WeekFull(WEEK_MAX));
            }
            true => {
                map.insert(slug.to_string(), time::now_ms());
            }
            false => {
                map.remove(slug);
            }
        }
        store::write_map(&self.internal(WEEK), &map)
    }

    /// Every open unit in its lane. `live` answers whether a unit's session is
    /// actually running — core cannot know that, and pretending it can is how
    /// a crashed session wedges a unit.
    pub fn queue(&self, live: impl Fn(&Unit) -> bool) -> Queue {
        let seen = self.seen();
        Queue::build(self.units(), |slug| seen.get(slug).copied(), changed, live)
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

    /// Replaces a note's whole text: the person editing it in the app.
    pub fn save_note(&self, id: &str, text: &str) -> Result<Note> {
        let n = self.note(id)?;
        store::write(&n.path, text)?;
        Note::read(&n.path)
    }

    pub fn delete_note(&self, id: &str) -> Result<()> {
        let n = self.note(id)?;
        std::fs::remove_file(&n.path).map_err(|source| Error::Write {
            path: n.path,
            source,
        })
    }

    /// The notes and units that link to note `id`.
    pub fn backlinks(&self, id: &str) -> (Vec<Note>, Vec<Unit>) {
        let links_here = |file: &Path| {
            std::fs::read_to_string(file).is_ok_and(|src| {
                uplink_md::links(&src)
                    .iter()
                    .any(|l| note_id(&l.target).is_some_and(|i| i == id))
            })
        };
        let notes = self
            .notes()
            .into_iter()
            .filter(|n| n.id != id && links_here(&n.path))
            .collect();
        let units = self
            .units()
            .into_iter()
            .filter(|u| links_here(&u.file()))
            .collect();
        (notes, units)
    }

    /// Repoints links to notes whose path has rotted, in unit files and in
    /// notes. Only the directory part can rot — the stem is the id — so a
    /// moved note is found again by name.
    pub fn repair_links(&self) -> Result<usize> {
        let notes = self.notes();
        let files: Vec<PathBuf> = notes
            .iter()
            .map(|n| n.path.clone())
            .chain(self.units().iter().map(Unit::file))
            .collect();
        let mut fixed = 0;
        for file in files {
            let Ok(mut src) = std::fs::read_to_string(&file) else {
                continue;
            };
            let dir = file.parent().unwrap_or(&self.root);
            let mut edits: Vec<(uplink_md::Span, String)> = Vec::new();
            for link in uplink_md::links(&src) {
                let (path, anchor) = split_anchor(&link.target);
                if dir.join(path).exists() {
                    continue;
                }
                let Some(found) = note_id(path).and_then(|id| notes.iter().find(|n| n.id == id))
                else {
                    continue;
                };
                let rel = relative(dir, &found.path);
                edits.push((link.span, format!("[{}]({rel}{anchor})", link.text)));
            }
            if edits.is_empty() {
                continue;
            }
            edits.sort_by_key(|(s, _)| std::cmp::Reverse(s.start));
            for (span, text) in edits {
                src.replace_range(span.start..span.end, &text);
                fixed += 1;
            }
            store::write(&file, &src)?;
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
        // An agent at work on a unit ends its deferral.
        if u.state() == State::Deferred {
            u = self.undefer(u)?;
        }
        if session::alive(&self.space, slug) {
            if let Some(prompt) = prompt {
                session::send(&self.space, slug, prompt)?;
            }
            return Ok(false);
        }
        // The agent keeps a conversation's first system prompt across
        // resumes, so control's new instructions need a new conversation.
        let instructions = match slug == control::NAME {
            true => Some(control::instructions(&self.root)?),
            false => None,
        };
        let renewed = instructions
            .as_ref()
            .is_some_and(|i| *i != control::State::read(&self.root).instructions);
        // Without a conversation to resume, start a new one under a new id:
        // reusing the old one fails if a transcript exists after all.
        let resume = !renewed
            && u.session()
                .is_some_and(|s| !s.is_empty() && self.agent.exists(&self.space, u.workdir(), s));
        if let Some(i) = instructions.as_ref().filter(|_| renewed) {
            control::State {
                session: String::new(),
                instructions: i.clone(),
            }
            .write(&self.root)?;
        }
        // An agent that names its own conversation reports it from its
        // SessionStart hook.
        let id = (!resume).then(|| self.agent.picks_id().then(session::new_id));
        u = self.update(slug, move |d| {
            match id {
                Some(Some(id)) => d.set_front(unit::SESSION, id),
                Some(None) => d.remove_front(unit::SESSION),
                None => {}
            }
            // Not idle until its SessionStart hook says the prompt is up —
            // before that, typing into the pane lands on whatever the agent
            // is drawing.
            d.set_front(unit::STARTING, "true");
        })?;
        session::spawn(
            &self.root,
            &self.space,
            &u,
            &*self.agent,
            resume,
            instructions.as_deref(),
            prompt,
        )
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
            changed,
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

    /// Runs every schedule entry that is due. One pass that returns; the
    /// schedules plugin calls it on the host's tick.
    pub fn run_schedules(&self) -> Result<Vec<(String, bool)>> {
        let now = time::now_ms();
        let mut fired = Vec::new();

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
            fired.push((entry.title.clone(), ok));
        }

        if changed {
            self.save_schedules(&list)?;
        }
        self.save_states(&states)?;
        Ok(fired)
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

    /// Adds an entry. Its `crontab` may also be a time a deferral takes
    /// (`tomorrow 9am`, `2h`), which makes it a one-shot.
    pub fn add_schedule(&self, mut entry: Schedule) -> Result<Schedule> {
        if entry.spec().is_none() {
            let at = when::parse(&entry.crontab, time::now_ms())
                .ok()
                .flatten()
                .ok_or_else(|| Error::Invalid {
                    what: "a when (cron, @every 1h, @ts <RFC3339>, or tomorrow 9am)".into(),
                    value: entry.crontab.clone(),
                })?;
            entry.crontab = format!("@ts {}", time::to_rfc3339(at));
        }
        if let Some(slug) = &entry.unit {
            self.unit(slug)?;
        }
        let mut list = self.schedules();
        let key = entry.key();
        if key.is_empty() || list.iter().any(|s| s.key() == key) {
            return Err(Error::Invalid {
                what: "a title no other schedule has".into(),
                value: entry.title,
            });
        }
        list.push(entry.clone());
        self.save_schedules(&list)?;
        Ok(entry)
    }

    pub fn remove_schedule(&self, key: &str) -> Result<()> {
        let mut list = self.schedules();
        let before = list.len();
        list.retain(|s| s.key() != key);
        if list.len() == before {
            return Err(Error::NoSuchSchedule(key.to_string()));
        }
        self.save_schedules(&list)?;
        let mut states = self.run_states();
        states.remove(key);
        self.save_states(&states)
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
        let candidates: Vec<Unit> = self
            .units()
            .into_iter()
            .filter(|u| u.state() != State::Closed && names(u))
            .collect();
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

    fn review_key(&self, pr: &str) -> Result<github::Key> {
        github::parse(pr, self.github.org.as_deref()).ok_or_else(|| Error::Invalid {
            what: "a PR".into(),
            value: pr.to_string(),
        })
    }

    /// Adds to `r` the `keys` it lacks, and tells its session; true when it
    /// added any.
    fn join_review(
        &self,
        mut r: review::Review,
        keys: &[github::Key],
    ) -> Result<(review::Review, bool)> {
        let new: Vec<github::Key> = keys.iter().filter(|k| r.pr(k).is_none()).cloned().collect();
        if new.is_empty() {
            return Ok((r, false));
        }
        if let Some((key, other)) = new
            .iter()
            .find_map(|k| self.review_of(k).map(|o| (k.clone(), o)))
        {
            return Err(Error::InReview { key, id: other.id });
        }
        r.prs.extend(new.iter().map(|key| review::PrReview {
            key: key.clone(),
            round: 1,
            ..review::PrReview::default()
        }));
        self.keep_review(&r)?;
        self.refresh_prs_soon()?;
        let text = format!(
            "{} joined this review: stacked with its PRs. Hand over a draft for each.",
            new.join(", ")
        );
        review::tell(&self.root, &self.space, &*self.agent, &r, &text)?;
        Ok((r, true))
    }

    /// Writes `r`, or, with no PR left, drops it and stops its session.
    fn keep_review(&self, r: &review::Review) -> Result<()> {
        let internal = self.root.join(INTERNAL);
        if r.prs.is_empty() {
            review::kill(&self.space, &r.id);
            review::delete(&internal, &r.id);
            return Ok(());
        }
        review::write(&internal, r)
    }

    /// This week's pins of open units, by when they were pinned.
    fn pins(&self) -> BTreeMap<String, i64> {
        let start = time::week_start_local(time::now_ms());
        let mut map = store::read_map(&self.internal(WEEK));
        map.retain(|slug, at| *at >= start && self.unit(slug).is_ok());
        map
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
/// When a unit's file last changed, ms. A turn's end writes the file, so on
/// a unit that is the person's this is when it became theirs.
fn changed(u: &Unit) -> Option<i64> {
    let at = std::fs::metadata(u.file()).ok()?.modified().ok()?;
    let ms = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some(ms as i64)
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

/// The note a link `target` names: the stem of a relative `.md` path. A
/// `README.md` is a unit's file, never a note.
fn note_id(target: &str) -> Option<String> {
    let (path, _) = split_anchor(target);
    if path.contains("://") || !path.ends_with(".md") {
        return None;
    }
    note::stem(Path::new(path)).filter(|s| s != "README")
}

/// A `../`-style path from a folder to a note.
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
