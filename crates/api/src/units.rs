//! The core: units, their tasks, and their agent sessions.

use anyhow::{Result, anyhow};
use uplink_core::queue::{self, Entry};
use uplink_core::{Actor, Phase, Unit, Workspace, control, review, session, spawn, time, when};

use crate::{
    Attach, Board, CheckoutView, Event, Host, Kind, Lane, Row, Section, Target, TaskView, Turn,
    UnitPr, UnitView,
};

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
        let mut sections: Vec<Section> = [
            (Lane::YourTurn, &q.on_you),
            (Lane::Working, &q.working),
            (Lane::Owed, &q.owed),
            (Lane::Deferred, &q.deferred),
            (Lane::Pinned, &q.pinned),
        ]
        .into_iter()
        .map(|(lane, entries)| Section {
            lane,
            rows: entries.iter().map(|e| self.row(e)).collect(),
        })
        .collect();
        for plugin in self.host.plugins() {
            for row in plugin.rows(self.ws) {
                if let Some(s) = sections.iter_mut().find(|s| s.lane == row.lane) {
                    s.rows.push(row);
                }
            }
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
            resumable: u.session().is_some_and(|s| !s.is_empty()),
            progress: u.progress(),
            next: u.next_task().map(|(_, t)| task_line(&t.actor, &t.text)),
            tasks: u
                .tasks()
                .iter()
                .enumerate()
                .map(|(index, t)| TaskView {
                    index,
                    who: who(&t.actor),
                    what: t.text.trim().to_string(),
                    done: t.done,
                })
                .collect(),
            prs: {
                let cache = self.ws.prs();
                u.prs()
                    .iter()
                    .map(|p| {
                        let key = self.ws.pr_key(&p.pr);
                        let known = key.as_ref().and_then(|k| cache.prs.get(k));
                        UnitPr {
                            label: p.pr.label(),
                            url: known
                                .map(|k| k.url.clone())
                                .or_else(|| p.pr.url.clone())
                                .or_else(|| key.map(|k| github_url(&k))),
                            title: known.map(|k| k.title.clone()),
                            state: known.map(|k| k.state.clone()),
                        }
                    })
                    .collect()
            },
            above_tasks,
            below_tasks,
            activity: (turn == Turn::Agent).then(|| self.activity(&u)).flatten(),
            turn,
        })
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

    pub fn add_task(&self, slug: &str, who: &str, what: &str) -> Result<()> {
        self.ws.add_task(slug, Actor::parse(who), what)?;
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
    pub fn send(&self, slug: &str, text: &str) -> Result<()> {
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
        Attach {
            argv: session::attach_argv(space, slug),
            env: spawn::environment(&space.env).into_iter().collect(),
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
        if session == control::session(space) {
            self.ws.keep_session(None, id)?;
        } else if let Some(review) = review::id_of(space, session) {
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

    fn row(&self, e: &Entry) -> Row {
        let u = &e.unit;
        let turn = turn(u, e.turn == uplink_core::Turn::Agent);
        let next = u.next_task().map(|(_, t)| task_line(&t.actor, &t.text));
        let (context, detail) = match &turn {
            Turn::Agent => (
                self.activity(u).unwrap_or_else(|| "Working".to_string()),
                next,
            ),
            Turn::Asking => ("Asking".to_string(), next),
            Turn::Waiting(name) => (format!("Waiting on {name}"), next),
            Turn::Deferred => (u.because().unwrap_or("Deferred").to_string(), next),
            Turn::You | Turn::Done => (
                next.unwrap_or_else(|| "No open tasks".to_string()),
                self.activity(u),
            ),
        };
        let (done, total) = u.progress();
        let changed = modified(u);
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
                Turn::You | Turn::Done => "you".to_string(),
            },
            progress: (total > 0).then_some((done, total)),
            since: match turn {
                Turn::Deferred => u.until(),
                _ => changed,
            },
            asking: turn == Turn::Asking,
            fresh: e.lane == queue::Lane::OnYou && changed > e.seen,
            live: e.live,
            kind: Kind::Unit,
            target: Target::Unit(u.slug.clone()),
        }
    }

    fn activity(&self, u: &Unit) -> Option<String> {
        self.ws.agent().step(self.ws.space(), &u.path, u.session()?)
    }
}

/// `owner/repo#n` as its page on GitHub.
fn github_url(key: &str) -> String {
    format!("https://github.com/{}", key.replacen('#', "/pull/", 1))
}

fn turn(u: &Unit, live: bool) -> Turn {
    match u.turn(live) {
        uplink_core::Turn::Agent if u.asking() => Turn::Asking,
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
        queue::Lane::Working => Lane::Working,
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

fn modified(u: &Unit) -> Option<i64> {
    let at = std::fs::metadata(u.file()).ok()?.modified().ok()?;
    let ms = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some(ms as i64)
}
