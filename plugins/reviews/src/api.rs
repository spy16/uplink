use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use uplink_api::core::card;
use uplink_api::core::change::Answer;
use uplink_api::core::diff::Diff;
use uplink_api::core::github::{self, LineComment, Mine};
use uplink_api::core::review::{self, Draft, Next, Review};
use uplink_api::core::{Workspace, spawn, time};
use uplink_api::{Attach, Host, Kind, Lane, Locate, Mark, Plugin, Row, Target};

pub const ID: &str = "reviews";
const WATCHES: &[&str] = &[".uplink/reviews"];

#[derive(Default)]
pub struct Reviews {
    /// When each workspace last searched for PRs to pick up.
    searched: Mutex<HashMap<PathBuf, Instant>>,
}

/// What became of a draft handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// It waits for you.
    Held,
    /// An auto review posted it, as this event.
    Posted(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// No draft yet.
    Reviewing,
    /// A draft you have not submitted.
    Draft,
    /// You submitted the draft; waiting on the author.
    Submitted,
}

/// The PRs one session reads together.
#[derive(Debug, Clone)]
pub struct ReviewView {
    pub id: String,
    pub note: String,
    /// Its session is up.
    pub live: bool,
    /// Picked up by the review loop.
    pub auto: bool,
    /// Re-reviews wait for R.
    pub paused: bool,
    pub prs: Vec<PrView>,
}

#[derive(Debug, Clone)]
pub struct PrView {
    pub key: String,
    /// The review it is in.
    pub review: String,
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
    /// `[reviews] max_rounds`.
    pub max_rounds: u32,
    pub draft: Option<Draft>,
    /// Your latest submitted review, as GitHub reports it.
    pub mine: Option<Mine>,
    /// Why its draft waits for you: see [`review::PrReview::raised`].
    pub raised: Option<String>,
    /// Where it stands for a re-review.
    pub next: Next,
    /// Its review's re-reviews wait for R.
    pub paused: bool,
}

impl ReviewView {
    /// Its first PR's title, and how many more.
    pub fn title(&self) -> String {
        let first = self.prs.first().map_or(self.id.as_str(), |p| &p.title);
        match self.prs.len() {
            0 | 1 => first.to_string(),
            n => format!("{first} +{}", n - 1),
        }
    }
}

impl PrView {
    pub fn section(&self) -> Section {
        match &self.draft {
            Some(d)
                if d.submitted.is_some()
                    || self.mine.as_ref().is_some_and(|m| m.commit == d.head) =>
            {
                Section::Submitted
            }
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

    /// When a draft to replace this one was asked for, until it lands.
    pub fn redraft(&self) -> Option<&str> {
        self.draft.as_ref()?.redraft.as_deref()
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

    fn tick(&self, ws: &Workspace) -> bool {
        let rounds = ws.review_rounds();
        rounds | self.intake(ws)
    }

    /// One row for every review, so they do not crowd the board, and one
    /// for each draft raised to you.
    fn rows(&self, ws: &Workspace) -> Vec<Row> {
        let reviews = views(ws);
        if reviews.is_empty() {
            return Vec::new();
        }
        let prs: Vec<&PrView> = reviews.iter().flat_map(|r| &r.prs).collect();
        let count = |s| prs.iter().filter(|p| p.section() == s).count();
        let (drafts, reviewing, submitted) = (
            count(Section::Draft),
            count(Section::Reviewing),
            count(Section::Submitted),
        );
        let lane = match drafts {
            0 => Lane::Owed,
            _ => Lane::YourTurn,
        };
        let raised = prs
            .iter()
            .filter(|p| p.section() == Section::Draft && p.redraft().is_none());
        let raised = raised.filter_map(|p| {
            Some(Row {
                id: format!("{ID}:{}", p.key),
                lane: Lane::YourTurn,
                title: format!("{} · {}", short(&p.key), p.title),
                context: format!("needs you: {}", p.raised.as_deref()?),
                detail: None,
                who: "you".into(),
                progress: None,
                since: p.draft.as_ref().and_then(|d| time::from_rfc3339(&d.at)),
                asking: false,
                fresh: false,
                mark: Some(Mark::Urgent),
                live: false,
                working: false,
                week: false,
                pinned: false,
                kind: Kind::Pr,
                target: Target::Plugin {
                    plugin: ID,
                    key: format!("review/{}/{}", p.review, p.key),
                },
            })
        });
        let mut rows = vec![Row {
            id: format!("{ID}:summary"),
            lane,
            title: format!("{} {}", reviews.len(), plural(reviews.len())),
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
            mark: None,
            live: reviews.iter().any(|r| r.live),
            working: reviewing > 0,
            week: false,
            pinned: false,
            kind: Kind::Pr,
            target: Target::Plugin {
                plugin: ID,
                key: "list".into(),
            },
        }];
        rows.extend(raised);
        rows
    }

    fn watches(&self) -> &[&'static str] {
        WATCHES
    }
}

impl Reviews {
    /// Runs the review loop's intake when `search_secs` has passed since the
    /// last; whether it picked up a PR.
    fn intake(&self, ws: &Workspace) -> bool {
        let Some(auto) = ws.auto() else {
            return false;
        };
        {
            let Ok(mut searched) = self.searched.lock() else {
                return false;
            };
            let last = searched.get(ws.root());
            if last.is_some_and(|at| at.elapsed() < Duration::from_secs(auto.search_secs)) {
                return false;
            }
            searched.insert(ws.root().to_path_buf(), Instant::now());
        }
        match ws.intake() {
            Ok(keys) => !keys.is_empty(),
            Err(e) => {
                eprintln!("uplink: review loop: {e}");
                false
            }
        }
    }
}

/// Whether the workspace's review loop is on.
pub fn auto_on(host: &Host, ws: &str) -> bool {
    host.core(ws).is_ok_and(|w| w.auto().is_some())
}

/// Whether the review loop stopped picking up PRs for drafts waiting on you.
pub fn backlog_full(host: &Host, ws: &str) -> bool {
    host.core(ws).is_ok_and(|w| w.backlog_full())
}

pub fn list(host: &Host, ws: &str) -> Result<Vec<ReviewView>> {
    Ok(views(host.core(ws)?))
}

pub fn get(host: &Host, ws: &str, id: &str) -> Result<ReviewView> {
    views(host.core(ws)?)
        .into_iter()
        .find(|r| r.id == id)
        .with_context(|| format!("no review {id}"))
}

/// The review `key` is in.
pub fn of(host: &Host, ws: &str, key: &str) -> Result<ReviewView> {
    views(host.core(ws)?)
        .into_iter()
        .find(|r| r.prs.iter().any(|p| p.key == key))
        .with_context(|| format!("{} is not under review", short(key)))
}

pub fn pr(host: &Host, ws: &str, key: &str) -> Result<PrView> {
    of(host, ws, key)?
        .prs
        .into_iter()
        .find(|p| p.key == key)
        .with_context(|| format!("{} is not under review", short(key)))
}

/// The diff `key`'s draft read; the PR's head while there is no draft. Asks
/// GitHub the first time a head is read.
pub fn diff(host: &Host, ws: &str, key: &str) -> Result<Diff> {
    let pr = pr(host, ws, key)?;
    let head = pr.draft.map(|d| d.head).filter(|h| !h.is_empty());
    Ok(host.core(ws)?.diff(key, &head.unwrap_or(pr.head))?)
}

/// The PR `raw` names, when it is a GitHub PR link.
pub fn link(raw: &str) -> Option<String> {
    raw.contains("github.com/")
        .then(|| github::parse(raw, None))
        .flatten()
}

/// Hands `prs` to one reviewer session with your `note`, and starts it. PRs
/// already in one review find it. Returns the review and whether it is new.
pub fn review(host: &Host, ws: &str, prs: &[String], note: &str) -> Result<(Review, bool)> {
    Ok(host.core(ws)?.review(prs, note, false)?)
}

/// Asks for `key`'s review again now: on new commits as a re-review, else
/// from the start. Unless `force`, refuses when the draft read the head
/// GitHub has now.
pub fn again(host: &Host, ws: &str, key: &str, force: bool) -> Result<()> {
    let w = host.core(ws)?;
    let mut p = pr(host, ws, key)?;
    if !force {
        p.head = github::head(key, &w.space().env)?;
        w.refresh_prs_soon()?;
    }
    if let Some(d) = p.draft.as_ref().filter(|d| !force && d.head == p.head) {
        anyhow::bail!(
            "{} has no new commits since the review of {}. Force it to review again.",
            short(key),
            &d.head[..d.head.len().min(7)]
        );
    }
    let text = match &p.draft {
        Some(d) if p.stale() => review::again(key, &d.head, &p.head, p.unresolved),
        _ => format!("Review {key} again from the start, and hand over a new draft."),
    };
    ask(host, ws, &p, &text)
}

/// Asks for a new draft of `key` that applies `how`.
pub fn amend(host: &Host, ws: &str, key: &str, how: &str) -> Result<()> {
    let p = pr(host, ws, key)?;
    ask(host, ws, &p, &format!("Amend your draft of {key}: {how}"))
}

/// Types `text` at review `id`'s session, starting it if it is down.
pub fn tell(host: &Host, ws: &str, id: &str, text: &str) -> Result<()> {
    host.core(ws)?.tell_review(id, text)?;
    Ok(())
}

/// Takes the draft review `id`'s agent hands over for `pr`. While the loop
/// is on, an auto review posts it as S or A would, unless it is raised.
/// Returns the PR's key and what became of the draft.
pub fn draft(host: &Host, ws: &str, id: &str, pr: &str, text: &str) -> Result<(String, Taken)> {
    let w = host.core(ws)?;
    let key = w.draft_review(id, pr, text)?;
    let event = w.auto().and_then(|auto| {
        let r = w.review_of(&key).filter(|r| r.auto)?;
        r.pr(&key)?.auto_event(auto.approve, w.max_rounds())
    });
    let Some(event) = event else {
        return Ok((key, Taken::Held));
    };
    publish(host, ws, &key, event, true).context(
        "the draft is taken but did not post; it waits for the person, so do not hand it over again",
    )?;
    Ok((key, Taken::Posted(event)))
}

/// Stops review `id`'s session; asking it anything starts it again.
pub fn stop(host: &Host, ws: &str, id: &str) -> Result<()> {
    review::kill(host.core(ws)?.space(), id);
    Ok(())
}

/// Review `id`'s session, started if it is down.
pub fn attach(host: &Host, ws: &str, id: &str) -> Result<Attach> {
    let w = host.core(ws)?;
    w.review_up(id)?;
    let space = w.space();
    let review = id.to_string();
    let locate: Locate = Arc::new(move |host, ws| {
        let w = host.core(ws).ok()?;
        let r = w.reviews().into_iter().find(|r| r.id == review)?;
        w.agent().transcript(w.space(), w.root(), &r.session)
    });
    Ok(Attach {
        argv: review::attach_argv(space, id),
        env: spawn::environment(&space.env).into_iter().collect(),
        session: review::session(space, id),
        transcript: w.agent().streams().then_some(locate),
    })
}

/// Stops watching `key`; a review left with no PR goes, and its session.
/// Pauses or resumes the re-reviews of the review `key` is in; says which.
pub fn pause(host: &Host, ws: &str, key: &str) -> Result<String> {
    let (id, paused) = host.core(ws)?.pause_review(key)?;
    Ok(match paused {
        true => format!("Auto re-review paused for {id}"),
        false => format!("Auto re-review resumed for {id}"),
    })
}

pub fn forget(host: &Host, ws: &str, key: &str) -> Result<()> {
    host.core(ws)?.forget_review(key)?;
    Ok(())
}

/// Publishes the draft with the kept comments: changes requested when the
/// PR fails or a kept comment blocks, else a comment. Returns whether it
/// requested changes.
pub fn submit(host: &Host, ws: &str, key: &str) -> Result<bool> {
    let blocking = pr(host, ws, key)?.draft.is_some_and(|d| d.blocking());
    let event = if blocking {
        "REQUEST_CHANGES"
    } else {
        "COMMENT"
    };
    publish(host, ws, key, event, true)?;
    Ok(blocking)
}

/// Submits every PR of review `id` with a draft you have not submitted, as
/// [`submit`] would, stopping at the first that fails. Returns each PR it
/// submitted and whether it requested changes.
pub fn submit_all(host: &Host, ws: &str, id: &str) -> Result<Vec<(String, bool)>> {
    let mut done = Vec::new();
    for p in get(host, ws, id)?.prs {
        if p.section() == Section::Draft {
            let blocking = submit(host, ws, &p.key)
                .with_context(|| format!("after {} submitted", done.len()))?;
            done.push((p.key, blocking));
        }
    }
    Ok(done)
}

/// Approves with the kept comments; the summary is the draft's verdict, so
/// it stays out.
pub fn approve(host: &Host, ws: &str, key: &str) -> Result<()> {
    publish(host, ws, key, "APPROVE", false)
}

/// Takes your answer to the changes `ixs` of `key`'s draft, or takes it back:
/// see [`Draft::answer`].
pub fn answer(
    host: &Host,
    ws: &str,
    key: &str,
    ixs: &[usize],
    answer: Option<Answer>,
    why: &str,
) -> Result<()> {
    let diff = diff(host, ws, key)?;
    host.core(ws)?.edit_draft(key, |d| {
        for ix in ixs {
            d.answer(*ix, answer, why, &diff);
        }
    })?;
    Ok(())
}

/// Posts what your answers come to: see [`Draft::verdict`]. An approval goes
/// without the review body. Returns the event.
pub fn send(host: &Host, ws: &str, key: &str) -> Result<&'static str> {
    let draft = pr(host, ws, key)?.draft;
    let verdict = draft
        .and_then(|d| d.verdict())
        .context("some changes have no answer yet")?;
    publish(host, ws, key, verdict, verdict != "APPROVE")?;
    Ok(verdict)
}

/// Keeps or drops the draft's comment `ix`.
pub fn toggle(host: &Host, ws: &str, key: &str, ix: usize) -> Result<()> {
    host.core(ws)?.edit_draft(key, |d| {
        if let Some(c) = d.comments.get_mut(ix) {
            c.dropped = !c.dropped;
        }
    })?;
    Ok(())
}

/// Drops the draft's comments at `ixs`.
pub fn drop_comments(host: &Host, ws: &str, key: &str, ixs: &[usize]) -> Result<()> {
    host.core(ws)?.edit_draft(key, |d| {
        for (ix, c) in d.comments.iter_mut().enumerate() {
            c.dropped |= ixs.contains(&ix);
        }
    })?;
    Ok(())
}

/// The PR under review that `raw` names: `owner/repo#n`, `repo#n` or a link.
pub fn find(host: &Host, ws: &str, raw: &str) -> Result<PrView> {
    let key = link(raw);
    views(host.core(ws)?)
        .into_iter()
        .flat_map(|r| r.prs)
        .find(|p| p.key == raw || short(&p.key) == raw || key.as_deref() == Some(&p.key))
        .with_context(|| format!("{raw} is not under review"))
}

/// Replaces the draft's summary, the review body it publishes.
pub fn edit_summary(host: &Host, ws: &str, key: &str, text: &str) -> Result<()> {
    host.core(ws)?
        .edit_draft(key, |d| d.summary = text.to_string())?;
    Ok(())
}

/// The person's instructions, written from the starter if missing.
pub fn rules(host: &Host, ws: &str) -> Result<PathBuf> {
    let w = host.core(ws)?;
    review::ensure_rules(w.root())?;
    Ok(w.root().join(review::RULES))
}

/// The file that names the card's rows, written from the starter if missing.
pub fn card(host: &Host, ws: &str) -> Result<PathBuf> {
    Ok(card::ensure(host.core(ws)?.root())?)
}

/// `api#1253` for `acme/api#1253`.
pub fn short(key: &str) -> &str {
    key.split_once('/').map_or(key, |(_, rest)| rest)
}

/// Asks `p`'s session for a new draft with `text`, and marks the one it has
/// as on its way out.
fn ask(host: &Host, ws: &str, p: &PrView, text: &str) -> Result<()> {
    tell(host, ws, &p.review, text)?;
    if p.draft.is_some() {
        host.core(ws)?.edit_draft(&p.key, |d| {
            d.redraft = Some(time::to_rfc3339(time::now_ms()))
        })?;
    }
    Ok(())
}

/// Posts `key`'s draft as `event` with the kept comments, and its summary as
/// the body when `summary`.
fn publish(host: &Host, ws: &str, key: &str, event: &str, summary: bool) -> Result<()> {
    let w = host.core(ws)?;
    let p = pr(host, ws, key)?;
    let Some(draft) = &p.draft else {
        anyhow::bail!("{} has no draft yet", short(key));
    };
    // An approval may follow a review GitHub shows as not one; nothing else
    // posts twice from one draft.
    let approvable = p
        .mine
        .as_ref()
        .is_some_and(|m| m.commit == draft.head && m.state != "APPROVED");
    if draft.submitted.is_some() && !(event == "APPROVE" && approvable) {
        anyhow::bail!(
            "{} was already submitted at {}",
            short(key),
            &draft.head[..draft.head.len().min(7)]
        );
    }
    let body = if summary { draft.summary.as_str() } else { "" };
    let lines: Vec<LineComment> = draft
        .kept()
        .map(|c| LineComment {
            path: c.path.clone(),
            line: c.line,
            old: c.old,
            body: c.body.clone(),
        })
        .collect();
    github::submit(key, &draft.head, event, body, &lines, &w.space().env)?;
    let resolved = w.prs().prs.get(key).map(|pr| pr.resolved);
    w.edit_pr_review(key, |p| {
        p.resolved = resolved;
        if let Some(d) = &mut p.draft {
            d.redraft = None;
            d.submitted = Some(time::to_rfc3339(time::now_ms()));
        }
        Ok(())
    })?;
    w.refresh_prs_soon()?;
    Ok(())
}

fn views(ws: &Workspace) -> Vec<ReviewView> {
    let cache = ws.prs();
    let space = ws.space();
    let max_rounds = ws.max_rounds();
    let now = time::now_ms();
    ws.reviews()
        .into_iter()
        .map(|r| ReviewView {
            live: review::live(space, &r.id),
            auto: r.auto,
            paused: r.paused,
            prs: r
                .prs
                .into_iter()
                .map(|p| {
                    let pr = cache.prs.get(&p.key);
                    PrView {
                        raised: p.raised(r.auto, max_rounds).map(str::to_string),
                        next: pr.map_or(Next::Quiet, |pr| review::next(&p, pr, max_rounds, now)),
                        paused: r.paused,
                        review: r.id.clone(),
                        title: pr.map_or_else(|| p.key.clone(), |p| p.title.clone()),
                        author: pr.map(|p| p.author.clone()).unwrap_or_default(),
                        url: pr.map_or_else(|| pr_url(&p.key), |p| p.url.clone()),
                        head: pr.map(|p| p.head.clone()).unwrap_or_default(),
                        additions: pr.map_or(0, |p| p.additions),
                        deletions: pr.map_or(0, |p| p.deletions),
                        checks: pr.and_then(|p| p.checks.clone()),
                        unresolved: pr.map_or(0, |p| p.unresolved),
                        mine: pr.and_then(|p| p.mine.clone()),
                        round: p.round.clamp(1, max_rounds),
                        max_rounds,
                        draft: p.draft,
                        key: p.key,
                    }
                })
                .collect(),
            id: r.id,
            note: r.note,
        })
        .collect()
}

fn pr_url(key: &str) -> String {
    let (repo, n) = key.rsplit_once('#').unwrap_or((key, ""));
    format!("https://github.com/{repo}/pull/{n}")
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "review" } else { "reviews" }
}
