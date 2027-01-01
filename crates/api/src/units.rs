//! The core: units, their tasks, and their agent sessions.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use uplink_core::queue::{self, Entry};
use uplink_core::unit::State;
use uplink_core::{
    Actor, Phase, Unit, Workspace, ask, control, review, session, spawn, time, when,
};

use crate::{
    Ask, AskView, Attach, Board, CheckoutView, Event, Host, Kind, Lane, Locate, Mark, Resource,
    ResourceKind, Row, Section, Target, TaskView, Turn, UnitPr, UnitView,
};

/// How far below a unit's folder its Markdown files are looked for.
const MARKDOWN_DEPTH: usize = 2;

/// The core API on one workspace. Every change it makes is announced on the
/// host's bus, so views redraw without waiting for the file watcher.
pub struct Units<'a> {
    host: &'a Host,
    name: &'a str,
    ws: &'a Workspace,
}

impl<'a> Units<'a> {
    pub(crate) fn new(host: &'a Host, name: &'a str, ws: &'a Workspace) -> Self {
        Self { host, name, ws }
    }

    /// Every lane, the core's rows first, then what plugins add.
    pub fn board(&self) -> Board {
        let q = self.ws.board();
        let week = self.ws.week();
        let mut sections: Vec<Section> = [
            (Lane::YourTurn, &q.on_you),
            (Lane::Owed, &q.owed),
            (Lane::Deferred, &q.deferred),
            (Lane::Pinned, &q.pinned),
        ]
        .into_iter()
        .map(|(lane, entries)| Section {
            lane,
            rows: entries
                .iter()
                .map(|e| self.row(e, week.contains(&e.unit.slug)))
                .collect(),
        })
        .collect();
        for plugin in self
            .host
            .plugins()
            .iter()
            .filter(|p| !self.ws.switched_off(p.id()))
        {
            for row in plugin.rows(self.ws) {
                if let Some(s) = sections.iter_mut().find(|s| s.lane == row.lane) {
                    s.rows.push(row);
                }
            }
        }
        if let Some(yours) = sections.iter_mut().find(|s| s.lane == Lane::YourTurn) {
            yours.rows.sort_by_key(|r| std::cmp::Reverse(r.since));
        }
        Board { sections }
    }

    pub fn unit(&self, slug: &str) -> Result<UnitView> {
        let u = self.ws.unit(slug)?;
        let live = self.ws.live(&u);
        let turn = turn(&u, live);
        let (above_tasks, below_tasks) = u.prose();
        Ok(UnitView {
            slug: u.slug.clone(),
            title: u.title().to_string(),
            dir: u.path.clone(),
            live,
            starting: live && u.starting(),
            resumable: self.ws.resumable(&u),
            begun: u.session().is_some_and(|s| !s.is_empty()),
            opened: u.opened(),
            progress: u.progress(),
            next: u.next_task().map(|(_, t)| task_line(&t.actor, &t.text)),
            tasks: u
                .tasks()
                .iter()
                .enumerate()
                .map(|(index, t)| TaskView {
                    index,
                    who: who(&t.actor),
                    mark: t.mark,
                    what: t.text.trim().to_string(),
                    done: t.done,
                })
                .collect(),
            prs: self.prs(&u),
            above_tasks,
            below_tasks,
            activity: (turn == Turn::Agent).then(|| self.activity(&u)).flatten(),
            turn,
        })
    }

    /// What the unit links to: its pages, the artifacts its agent published,
    /// its Markdown files and the ones its README links, and its PRs.
    pub fn resources(&self, slug: &str) -> Result<Vec<Resource>> {
        let u = self.ws.unit(slug)?;
        let agent = self.ws.agent();
        let artifacts = u
            .session()
            .and_then(|id| agent.transcript(self.ws.space(), u.workdir(), id))
            .map(|t| agent.artifacts(&t))
            .unwrap_or_default();
        let mut pages = Vec::new();
        walk(&u.path, MARKDOWN_DEPTH, "html", &mut pages);
        let mut out: Vec<Resource> = pages
            .into_iter()
            .map(|path| Resource {
                kind: ResourceKind::Page,
                title: path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
                url: format!("file://{}", path.display()),
                aside: None,
            })
            .collect();
        out.extend(artifacts.into_iter().map(|(title, url)| Resource {
            kind: ResourceKind::Artifact,
            title,
            url,
            aside: None,
        }));
        let root = std::fs::canonicalize(self.ws.root())?;
        let readme = std::fs::canonicalize(u.path.join("README.md")).ok();
        out.extend(markdown(&u.path).into_iter().map(|path| {
            Resource {
                kind: ResourceKind::Markdown,
                title: match Some(&path) == readme.as_ref() {
                    true => "Brief".into(),
                    false => heading(&path),
                },
                url: format!("file://{}", path.display()),
                aside: path
                    .parent()
                    .and_then(|p| p.strip_prefix(&root).ok())
                    .map(|p| p.display().to_string()),
            }
        }));
        out.extend(self.prs(&u).into_iter().filter_map(|p| {
            Some(Resource {
                kind: ResourceKind::Pr,
                title: match p.title {
                    Some(t) => format!("{} · {t}", p.label),
                    None => p.label,
                },
                url: p.url?,
                aside: p.state,
            })
        }));
        Ok(out)
    }

    /// The unit's worktrees: a `git status` each, so slow with many.
    pub fn checkouts(&self, slug: &str) -> Vec<CheckoutView> {
        self.ws
            .checkouts(slug)
            .into_iter()
            .map(|c| CheckoutView {
                repo: c.repo,
                branch: c.branch,
                path: c.path,
                dirty: c.dirty,
            })
            .collect()
    }

    /// Opens a unit for `title`, `brief` under it; returns the slug it picked.
    pub fn create(&self, title: &str, brief: &str) -> Result<String> {
        let u = self.ws.new_unit_with(title, brief)?;
        self.changed(&u.slug);
        Ok(u.slug)
    }

    pub fn add_task(&self, slug: &str, who: &str, mark: Option<Mark>, what: &str) -> Result<()> {
        self.ws.add_task(slug, Actor::parse(who), mark, what)?;
        self.changed(slug);
        Ok(())
    }

    /// Sets a task's mark, or clears it with `None`.
    pub fn mark_task(&self, slug: &str, index: usize, mark: Option<Mark>) -> Result<()> {
        self.ws.mark_task(slug, index, mark)?;
        self.changed(slug);
        Ok(())
    }

    pub fn set_done(&self, slug: &str, index: usize, done: bool) -> Result<()> {
        if done {
            self.ws.tick_task(slug, index)?;
        } else {
            self.ws.untick_task(slug, index)?;
        }
        self.changed(slug);
        Ok(())
    }

    /// What waits on the person, task by task: every open `@you` task of every
    /// open unit, by what it asks.
    pub fn asks(&self) -> Vec<AskView> {
        let now = time::now_ms();
        let mut out = Vec::new();
        for u in self.ws.units() {
            if u.state() == State::Closed || (u.state() == State::Deferred && !u.due(now)) {
                continue;
            }
            let tasks = u.tasks();
            let open = || tasks.iter().enumerate().filter(|(_, t)| !t.done);
            let mut behind = false;
            for (index, t) in open() {
                if t.actor != Actor::You {
                    behind = true;
                    continue;
                }
                let next = open().find(|(i, _)| *i > index).map(|(_, t)| t);
                let what = t.text.trim().to_string();
                out.push(AskView {
                    slug: u.slug.clone(),
                    unit: u.title().to_string(),
                    index,
                    mark: t.mark,
                    ask: if behind { Ask::Later } else { Ask::of(t) },
                    ways: ask::ways(&what),
                    yes_no: ask::yes_no(&what),
                    next: next
                        .filter(|t| t.actor == Actor::Agent)
                        .map(|t| t.text.trim().to_string()),
                    url: t.refs.iter().find_map(|r| self.pr_url(r)),
                    what,
                });
            }
        }
        out.sort_by_key(|a| a.ask);
        out
    }

    /// The person's word on the open `@you` task `what`: ticks it when it
    /// `settles` it, and tells the unit's agent the `words`, starting it if it
    /// is down. An agent that shows a dialog is not told: the words would
    /// answer that.
    pub fn answer(&self, slug: &str, what: &str, settles: bool, words: Option<&str>) -> Result<()> {
        let u = self.ws.unit(slug)?;
        let index = u
            .tasks()
            .iter()
            .position(|t| !t.done && t.actor == Actor::You && t.text.trim() == what)
            .ok_or_else(|| anyhow!("{}: that task is not open any more", u.title()))?;
        if words.is_some() && u.asking() && self.ws.live(&u) {
            bail!("{}: its agent asks you something else first", u.title());
        }
        if settles {
            self.set_done(slug, index, true)?;
        }
        let Some(words) = words else { return Ok(()) };
        let state = if settles { "ticked" } else { "still open" };
        let told = self.send(slug, &format!("On your task “{what}” ({state}): {words}"));
        if told.is_err() && settles {
            self.set_done(slug, index, false)?;
        }
        told
    }

    /// Notes that the agent session named `session` ticked a task.
    pub fn note_tick(&self, slug: &str, index: usize, session: &str) -> Result<()> {
        Ok(self.ws.note_tick(slug, index, session)?)
    }

    /// `when` is `2d`, `monday`, `9am`, RFC 3339, or empty for indefinitely.
    pub fn defer(&self, slug: &str, when: &str, because: &str) -> Result<()> {
        let until = when::parse(when, time::now_ms()).map_err(|e| anyhow!(e))?;
        self.ws.defer(slug, until, because)?;
        self.changed(slug);
        Ok(())
    }

    pub fn surface(&self, slug: &str) -> Result<()> {
        self.ws.surface(slug)?;
        self.changed(slug);
        Ok(())
    }

    /// Pins a unit for this week, or unpins it.
    pub fn week(&self, slug: &str, on: bool) -> Result<()> {
        self.ws.set_week(slug, on)?;
        self.changed(slug);
        Ok(())
    }

    pub fn pin(&self, slug: &str, on: bool) -> Result<()> {
        self.ws.set_pinned(slug, on)?;
        self.changed(slug);
        Ok(())
    }

    pub fn close(&self, slug: &str, conclusion: &str) -> Result<()> {
        self.ws.close(slug, conclusion)?;
        self.changed(slug);
        Ok(())
    }

    pub fn reopen(&self, slug: &str) -> Result<()> {
        self.ws.reopen(slug)?;
        self.changed(slug);
        Ok(())
    }

    /// Starts the unit's agent, resuming its conversation; `false` if it was
    /// already running.
    pub fn start(&self, slug: &str) -> Result<bool> {
        let started = self.ws.start(slug, None)?;
        self.changed(slug);
        Ok(started)
    }

    /// Types `text` at the agent's prompt, starting it if it is down.
    /// Types `text` at a unit's agent, starting it if it is down.
    pub fn send(&self, slug: &str, text: &str) -> Result<()> {
        if slug == control::NAME {
            self.ws.control_up()?;
        }
        self.ws.prompt(slug, text)?;
        self.changed(slug);
        Ok(())
    }

    pub fn kill(&self, slug: &str) -> Result<()> {
        session::kill(self.ws.space(), slug)?;
        self.changed(slug);
        Ok(())
    }

    /// The last `lines` of the agent's pane.
    pub fn peek(&self, slug: &str, lines: u32) -> Result<String> {
        Ok(session::capture(self.ws.space(), slug, lines)?)
    }

    pub fn attach(&self, slug: &str) -> Attach {
        let space = self.ws.space();
        let owner = slug.to_string();
        let locate: Locate = Arc::new(move |host, ws| {
            let w = host.core(ws).ok()?;
            let u = w.unit(&owner).ok()?;
            w.agent().transcript(w.space(), u.workdir(), u.session()?)
        });
        Attach {
            argv: session::attach_argv(space, slug),
            env: spawn::environment(&space.env).into_iter().collect(),
            session: session::name(space, slug),
            transcript: self.ws.agent().streams().then_some(locate),
            dirs: self.ws.dirs(slug),
        }
    }

    /// A worktree of `repo` for the unit, on its own branch; `label` makes a
    /// second one.
    pub fn checkout(&self, slug: &str, repo: &str, label: Option<&str>) -> Result<CheckoutView> {
        let c = self.ws.checkout(slug, repo, label)?;
        self.changed(slug);
        Ok(CheckoutView {
            repo: c.repo,
            branch: c.branch,
            path: c.path,
            dirty: c.dirty,
        })
    }

    /// Records that you looked, which moves it down its lane.
    pub fn seen(&self, slug: &str) -> Result<()> {
        self.ws.mark_seen(slug)?;
        self.changed(slug);
        Ok(())
    }

    /// What an agent hook reports: `agent`, `asking`, or `you`.
    pub fn report(&self, slug: &str, phase: &str) -> Result<()> {
        self.ws.turn(slug, Phase::parse(phase))?;
        self.changed(slug);
        Ok(())
    }

    /// What a hook reports for tmux session `session`: the conversation it
    /// started on, if any, and for a unit its phase.
    pub fn hook(&self, session: &str, phase: &str, started: Option<&str>) -> Result<()> {
        let space = self.ws.space();
        if let Some(slug) = session::slug_of(space, session) {
            if let Some(id) = started {
                self.ws.keep_session(Some(slug), id)?;
            }
            return self.report(slug, phase);
        }
        let Some(id) = started else { return Ok(()) };
        if let Some(review) = review::id_of(space, session) {
            self.ws.keep_review_session(review, id)?;
        }
        Ok(())
    }

    fn changed(&self, slug: &str) {
        self.host.publish(Event::Units {
            workspace: self.name.to_string(),
            slugs: vec![slug.to_string()],
        });
    }

    fn row(&self, e: &Entry, week: bool) -> Row {
        let u = &e.unit;
        let turn = turn(u, e.live);
        let next = u.next_task().map(|(_, t)| task_line(&t.actor, &t.text));
        let (context, detail) = match &turn {
            Turn::Agent => (
                self.activity(u).unwrap_or_else(|| "Working".to_string()),
                next,
            ),
            Turn::Asking => ("Waiting on your answer".to_string(), next),
            Turn::Waiting(name) => (format!("Waiting on {name}"), next),
            Turn::Deferred => (u.because().unwrap_or("Deferred").to_string(), next),
            Turn::You | Turn::Done => (
                u.next_task()
                    .map_or("No open tasks", |(_, t)| t.text.trim())
                    .to_string(),
                self.activity(u),
            ),
        };
        let (done, total) = u.progress();
        let on_you = e.lane == queue::Lane::OnYou;
        Row {
            id: format!("unit:{}", u.slug),
            lane: lane(e.lane),
            title: u.title().to_string(),
            context,
            detail,
            who: match &turn {
                Turn::Agent | Turn::Asking => "agent".to_string(),
                Turn::Waiting(name) => name.clone(),
                Turn::Deferred => String::new(),
                Turn::You | Turn::Done => u
                    .next_task()
                    .map_or("you".to_string(), |(_, t)| who(&t.actor)),
            },
            progress: (total > 0).then_some((done, total)),
            since: match turn {
                Turn::Deferred => u.until(),
                _ => e.item.since,
            },
            asking: turn == Turn::Asking,
            fresh: on_you && !e.working() && e.item.unread(),
            pinned: u.pinned(),
            mark: e.item.mark,
            live: e.live,
            working: e.working(),
            week,
            kind: Kind::Unit,
            target: Target::Unit(u.slug.clone()),
        }
    }

    /// The PRs the unit names, with what GitHub last said of each.
    fn prs(&self, u: &Unit) -> Vec<UnitPr> {
        let cache = self.ws.prs();
        u.prs()
            .iter()
            .map(|p| {
                let key = self.ws.pr_key(&p.pr);
                let known = key.as_ref().and_then(|k| cache.prs.get(k));
                UnitPr {
                    label: p.pr.label(),
                    url: known.map(|k| k.url.clone()).or_else(|| self.pr_url(&p.pr)),
                    title: known.map(|k| k.title.clone()),
                    state: known.map(|k| k.state.clone()),
                }
            })
            .collect()
    }

    fn pr_url(&self, r: &uplink_core::Ref) -> Option<String> {
        r.url
            .clone()
            .or_else(|| self.ws.pr_key(r).map(|k| github_url(&k)))
    }

    fn activity(&self, u: &Unit) -> Option<String> {
        self.ws
            .agent()
            .step(self.ws.space(), u.workdir(), u.session()?)
    }
}

/// The unit's README first, then its other Markdown files, then the ones
/// its README links to elsewhere: each once, symlinks resolved.
fn markdown(dir: &Path) -> Vec<PathBuf> {
    let readme = dir.join("README.md");
    let mut out = vec![readme.clone()];
    walk(dir, MARKDOWN_DEPTH, "md", &mut out);
    let links = std::fs::read_to_string(&readme).unwrap_or_default();
    for target in links
        .split("](")
        .skip(1)
        .filter_map(|s| s.split(')').next())
    {
        let file = target.split('#').next().unwrap_or_default();
        if file.ends_with(".md") && !file.contains("://") {
            out.push(dir.join(file));
        }
    }
    let mut seen = Vec::new();
    for real in out.iter().filter_map(|p| std::fs::canonicalize(p).ok()) {
        if !seen.contains(&real) {
            seen.push(real);
        }
    }
    seen
}

/// Every `.<ext>` file under `dir`, hidden folders left out, `depth` levels
/// down.
fn walk(dir: &Path, depth: usize, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let hidden = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if path.is_dir() && depth > 0 {
            walk(&path, depth - 1, ext, out);
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
}

/// A Markdown file's first `# ` heading, else its name.
fn heading(path: &Path) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("# ").map(|t| t.trim().to_string()))
        })
        .unwrap_or_else(|| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
}

/// `owner/repo#n` as its page on GitHub.
fn github_url(key: &str) -> String {
    format!("https://github.com/{}", key.replacen('#', "/pull/", 1))
}

fn turn(u: &Unit, live: bool) -> Turn {
    if live && u.asking() {
        return Turn::Asking;
    }
    match u.turn(live) {
        uplink_core::Turn::Agent => Turn::Agent,
        uplink_core::Turn::You => Turn::You,
        uplink_core::Turn::Waiting(name) => Turn::Waiting(name),
        uplink_core::Turn::Clock => Turn::Deferred,
        uplink_core::Turn::Done => Turn::Done,
    }
}

fn lane(l: queue::Lane) -> Lane {
    match l {
        queue::Lane::OnYou => Lane::YourTurn,
        queue::Lane::Owed => Lane::Owed,
        queue::Lane::Deferred => Lane::Deferred,
        queue::Lane::Pinned => Lane::Pinned,
    }
}

fn who(a: &Actor) -> String {
    match a {
        Actor::You => "you".to_string(),
        Actor::Agent => "agent".to_string(),
        Actor::Person(name) => name.clone(),
    }
}

fn task_line(a: &Actor, text: &str) -> String {
    format!("@{} {}", who(a), text.trim())
}
