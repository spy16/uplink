use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use uplink_api::core::Workspace;
use uplink_api::core::github::{self, LineComment, Mine, Pr};
use uplink_api::core::review::{self, Ask, Draft, Failed, MAX_ROUNDS, Step};
use uplink_api::{Event, Host, Kind, Lane, Plugin, Row, Target};

pub const ID: &str = "reviews";
const WATCHES: &[&str] = &[".uplink/reviews"];
/// The steps a run keeps, newest last.
const STEPS: usize = 200;

/// The runs this process has going, by PR. Nothing else knows a run is
/// going: a quit mid-run leaves no flag behind, and the next tick runs the
/// round again.
static RUNNING: Mutex<BTreeMap<String, Run>> = Mutex::new(BTreeMap::new());

pub struct Reviews;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// A run is going, or none has produced a draft yet.
    Reviewing,
    /// A draft you have not submitted.
    Draft,
    /// You submitted the draft; waiting on the author.
    Submitted,
}

#[derive(Debug, Clone)]
pub struct PrView {
    pub key: String,
    pub title: String,
    pub author: String,
    pub url: String,
    pub head: String,
    pub additions: u32,
    pub deletions: u32,
    /// `passing` · `failing` · `pending`.
    pub checks: Option<String>,
    pub unresolved: u32,
    pub round: u32,
    pub draft: Option<Draft>,
    pub failed: Option<Failed>,
    /// Your latest submitted review, as GitHub reports it.
    pub mine: Option<Mine>,
    /// How long the current run has gone on.
    pub running: Option<Duration>,
    /// What the current run has done so far, newest last.
    pub steps: Vec<Step>,
    /// The last run's.
    pub cost_usd: f64,
}

impl PrView {
    pub fn section(&self) -> Section {
        match &self.draft {
            _ if self.running.is_some() => Section::Reviewing,
            Some(d) if self.mine.as_ref().is_some_and(|m| m.commit == d.head) => Section::Submitted,
            Some(_) => Section::Draft,
            None => Section::Reviewing,
        }
    }

    /// The PR has commits the draft did not read.
    pub fn stale(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|d| !self.head.is_empty() && d.head != self.head)
    }

    /// The `+a −d` GitHub counts.
    pub fn size(&self) -> String {
        format!("+{} −{}", self.additions, self.deletions)
    }
}

impl Plugin for Reviews {
    fn id(&self) -> &'static str {
        ID
    }

    /// Drops the PRs that merged or closed and starts every round that is
    /// due. GitHub being unreachable must not stop the rest of the tick.
    fn tick(&self, ws: &Workspace) -> bool {
        let asked = ws.refresh_prs(false).unwrap_or(false);
        let cache = ws.prs();
        let mut changed = false;
        for record in ws.reviews() {
            let pr = cache.prs.get(&record.key);
            if pr.is_some_and(|p| matches!(p.state.as_str(), "merged" | "closed")) {
                ws.forget_review(&record.key);
                changed = true;
            } else if review::needs_round(&record, pr) {
                let ask = if record.draft.is_some() {
                    Ask::Again
                } else {
                    Ask::Review
                };
                changed |= start(ws, &record.key, ask);
            }
        }
        let delivered = ws.deliver_feedback().is_ok_and(|d| !d.is_empty());
        asked || changed || delivered
    }

    /// One row for every review, so they do not crowd the board.
    fn rows(&self, ws: &Workspace) -> Vec<Row> {
        let prs = views(ws);
        if prs.is_empty() {
            return Vec::new();
        }
        let count = |s| prs.iter().filter(|p| p.section() == s).count();
        let (drafts, reviewing, submitted) = (
            count(Section::Draft),
            count(Section::Reviewing),
            count(Section::Submitted),
        );
        let lane = if drafts > 0 {
            Lane::YourTurn
        } else if reviewing > 0 {
            Lane::Working
        } else {
            Lane::Owed
        };
        vec![Row {
            id: format!("{ID}:summary"),
            lane,
            title: format!("{} {}", prs.len(), plural(prs.len())),
            context: format!(
                "{drafts} draft{} ready · {reviewing} reviewing · {submitted} with authors",
                if drafts == 1 { "" } else { "s" }
            ),
            detail: None,
            who: String::new(),
            progress: None,
            since: None,
            asking: false,
            fresh: false,
            live: prs.iter().any(|p| p.running.is_some()),
            kind: Kind::Pr,
            target: Target::Plugin {
                plugin: ID,
                key: "list".into(),
            },
        }]
    }

    fn watches(&self) -> &[&'static str] {
        WATCHES
    }
}

/// Every PR under review.
pub fn list(host: &Host, ws: &str) -> Result<Vec<PrView>> {
    Ok(views(host.core(ws)?))
}

pub fn pr(host: &Host, ws: &str, key: &str) -> Result<PrView> {
    views(host.core(ws)?)
        .into_iter()
        .find(|p| p.key == key)
        .with_context(|| format!("{key} is not under review"))
}

/// The PR `raw` names, when it is a GitHub PR link.
pub fn link(raw: &str) -> Option<String> {
    raw.contains("github.com/")
        .then(|| github::parse(raw, None))
        .flatten()
}

/// Hands `pr` to the reviewer without running it, for a process that does
/// not tick; the app starts the run. Returns the key and whether it is new.
pub fn hand(host: &Host, ws: &str, pr: &str) -> Result<(String, bool)> {
    Ok(host.core(ws)?.review(pr)?)
}

/// Hands `pr` to the reviewer and starts its first round. A PR already under
/// review is left as it is. Returns the key.
pub fn review(host: &Host, ws: &str, pr: &str) -> Result<String> {
    let w = host.core(ws)?;
    let (key, new) = w.review(pr)?;
    if new && start(w, &key, Ask::Review) {
        started(host, ws);
    }
    Ok(key)
}

/// Runs the review again now, whatever the round: on new commits as a
/// re-review, else from the start.
pub fn again(host: &Host, ws: &str, key: &str) -> Result<()> {
    let p = pr(host, ws, key)?;
    let ask = if p.stale() { Ask::Again } else { Ask::Review };
    run(host, ws, key, ask)
}

/// Asks for a new draft that applies `how` to this one.
pub fn amend(host: &Host, ws: &str, key: &str, how: &str) -> Result<()> {
    run(host, ws, key, Ask::Amend(how.to_string()))
}

/// Stops watching `key`; its record goes.
pub fn forget(host: &Host, ws: &str, key: &str) -> Result<()> {
    host.core(ws)?.forget_review(key);
    Ok(())
}

/// Publishes the draft with the comments you kept: changes requested when
/// the PR fails or one of them blocks, else a comment.
pub fn submit(
    host: &Host,
    ws: &str,
    key: &str,
    kept: &[LineComment],
    blocking: bool,
) -> Result<()> {
    let event = if blocking {
        "REQUEST_CHANGES"
    } else {
        "COMMENT"
    };
    publish(host, ws, key, event, true, kept)
}

/// Approves with the comments you kept; the summary is the draft's verdict,
/// so it stays out.
pub fn approve(host: &Host, ws: &str, key: &str, kept: &[LineComment]) -> Result<()> {
    publish(host, ws, key, "APPROVE", false, kept)
}

/// Replaces the draft's summary, the review body it publishes.
pub fn edit_summary(host: &Host, ws: &str, key: &str, text: &str) -> Result<()> {
    host.core(ws)?
        .edit_draft(key, |d| d.summary = text.to_string())?;
    Ok(())
}

/// Replaces the body of the draft's comment `ix`.
pub fn edit_comment(host: &Host, ws: &str, key: &str, ix: usize, text: &str) -> Result<()> {
    host.core(ws)?.edit_draft(key, |d| {
        if let Some(c) = d.comments.get_mut(ix) {
            c.body = text.to_string();
        }
    })?;
    Ok(())
}

/// The person's instructions, written from the starter if missing.
pub fn rules(host: &Host, ws: &str) -> Result<PathBuf> {
    let w = host.core(ws)?;
    review::ensure_rules(w.root())?;
    Ok(w.root().join(review::RULES))
}

/// `api#1253` for `acme/api#1253`.
pub fn short(key: &str) -> &str {
    key.split_once('/').map_or(key, |(_, rest)| rest)
}

/// Starts `ask` now, clearing a failure so its error does not linger.
fn run(host: &Host, ws: &str, key: &str, ask: Ask) -> Result<()> {
    let w = host.core(ws)?;
    if running(key).is_some() {
        bail!("{} is already being reviewed", short(key));
    }
    w.clear_review_failure(key)?;
    if start(w, key, ask) {
        started(host, ws);
    }
    Ok(())
}

/// Tells the screens a run began: it lives in memory, so no file changes to
/// say so.
fn started(host: &Host, ws: &str) {
    host.publish(Event::Plugin {
        workspace: ws.to_string(),
        plugin: ID,
    });
}

/// Runs `ask` on its own thread unless a run for `key` is going. Returns
/// whether it started one.
fn start(ws: &Workspace, key: &str, ask: Ask) -> bool {
    let Ok(mut running) = RUNNING.lock() else {
        return false;
    };
    if running.contains_key(key) {
        return false;
    }
    running.insert(
        key.to_string(),
        Run {
            started: Instant::now(),
            steps: Vec::new(),
        },
    );
    let runner = ws.reviewer();
    let pr: Option<Pr> = ws.prs().prs.get(key).cloned();
    let key = key.to_string();
    std::thread::spawn(move || {
        let record = |step| {
            if let Some(run) = RUNNING.lock().ok().as_mut().and_then(|r| r.get_mut(&key)) {
                if run.steps.len() == STEPS {
                    run.steps.remove(0);
                }
                run.steps.push(step);
            }
        };
        if let Err(e) = runner.run(&key, pr.as_ref(), &ask, record) {
            eprintln!("uplink: review of {key}: {e}");
        }
        if let Ok(mut running) = RUNNING.lock() {
            running.remove(&key);
        }
    });
    true
}

fn running(key: &str) -> Option<Duration> {
    RUNNING.lock().ok()?.get(key).map(|r| r.started.elapsed())
}

fn steps(key: &str) -> Vec<Step> {
    RUNNING
        .lock()
        .ok()
        .and_then(|r| r.get(key).map(|r| r.steps.clone()))
        .unwrap_or_default()
}

fn publish(
    host: &Host,
    ws: &str,
    key: &str,
    event: &str,
    summary: bool,
    kept: &[LineComment],
) -> Result<()> {
    let w = host.core(ws)?;
    let p = pr(host, ws, key)?;
    let Some(draft) = &p.draft else {
        bail!("{} has no draft yet", short(key));
    };
    github::submit(
        key,
        &draft.head,
        event,
        if summary { &draft.summary } else { "" },
        kept,
        &w.space().env,
    )?;
    w.refresh_prs(true)?;
    Ok(())
}

fn views(ws: &Workspace) -> Vec<PrView> {
    let cache = ws.prs();
    ws.reviews()
        .into_iter()
        .map(|r| {
            let pr = cache.prs.get(&r.key);
            PrView {
                title: pr.map_or_else(|| r.key.clone(), |p| p.title.clone()),
                author: pr.map(|p| p.author.clone()).unwrap_or_default(),
                url: pr.map_or_else(|| pr_url(&r.key), |p| p.url.clone()),
                head: pr.map(|p| p.head.clone()).unwrap_or_default(),
                additions: pr.map_or(0, |p| p.additions),
                deletions: pr.map_or(0, |p| p.deletions),
                checks: pr.and_then(|p| p.checks.clone()),
                unresolved: pr.map_or(0, |p| p.unresolved),
                mine: pr.and_then(|p| p.mine.clone()),
                running: running(&r.key),
                steps: steps(&r.key),
                round: r.round.clamp(1, MAX_ROUNDS),
                draft: r.draft,
                failed: r.failed,
                cost_usd: r.cost_usd,
                key: r.key,
            }
        })
        .collect()
}

struct Run {
    started: Instant,
    steps: Vec<Step>,
}

fn pr_url(key: &str) -> String {
    let (repo, n) = key.rsplit_once('#').unwrap_or((key, ""));
    format!("https://github.com/{repo}/pull/{n}")
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "review" } else { "reviews" }
}
