use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use uplink_api::core::Workspace;
use uplink_api::core::github::{self, LineComment};
use uplink_api::core::review::{self, Review};
use uplink_api::{Host, Kind, Lane, Plugin, Row, Target};

pub const ID: &str = "reviews";

pub struct Reviews;

/// Where a review unit's current round stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// The agent has not written this round's draft yet.
    Reviewing,
    /// A draft waits for you to submit it.
    Draft,
    /// Submitted; waiting on the author.
    Submitted,
}

#[derive(Debug, Clone)]
pub struct PrView {
    pub key: String,
    /// The review unit.
    pub slug: String,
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
    /// The head this round's review was submitted at.
    pub submitted: Option<String>,
    /// The review unit's agent is running.
    pub live: bool,
    /// The agent's latest draft, possibly from an earlier round.
    pub review: Option<Review>,
    /// Why the draft would not parse.
    pub unreadable: Option<String>,
    pub approach: Option<String>,
}

impl PrView {
    pub fn section(&self) -> Section {
        if self.submitted.is_some() {
            Section::Submitted
        } else if self.unreadable.is_some() || self.current().is_some() {
            Section::Draft
        } else {
            Section::Reviewing
        }
    }

    /// The draft for this round, if the agent has written it.
    pub fn current(&self) -> Option<&Review> {
        self.review.as_ref().filter(|r| r.round >= self.round)
    }

    /// The draft was read at a commit the PR has moved past.
    pub fn stale(&self) -> bool {
        self.current()
            .is_some_and(|r| !self.head.is_empty() && r.head != self.head)
    }

    pub fn failed(&self) -> Vec<&str> {
        self.current()
            .iter()
            .flat_map(|r| &r.rules)
            .filter(|r| !r.ok)
            .map(|r| r.name.as_str())
            .collect()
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

    /// GitHub being unreachable must not stop the rest of the tick.
    fn tick(&self, ws: &Workspace) -> bool {
        let asked = ws.refresh_prs(false).unwrap_or(false);
        let moved = ws.review_rounds().is_ok_and(|m| !m.is_empty());
        let delivered = ws.deliver_feedback().is_ok_and(|d| !d.is_empty());
        asked || moved || delivered
    }

    /// One row for all reviews, so they do not crowd the board.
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
            live: reviewing > 0,
            kind: Kind::Pr,
            target: Target::Plugin {
                plugin: ID,
                key: "list".into(),
            },
        }]
    }
}

/// Every review unit's PR.
pub fn list(host: &Host, ws: &str) -> Result<Vec<PrView>> {
    Ok(views(host.core(ws)?))
}

pub fn pr(host: &Host, ws: &str, key: &str) -> Result<PrView> {
    views(host.core(ws)?)
        .into_iter()
        .find(|p| p.key == key)
        .with_context(|| format!("{key} has no review unit"))
}

/// The PR `raw` names, when it is a GitHub PR link.
pub fn link(raw: &str) -> Option<String> {
    raw.contains("github.com/")
        .then(|| github::parse(raw, None))
        .flatten()
}

/// Opens a review unit for `pr`, or finds the one it has; returns its key.
pub fn review(host: &Host, ws: &str, pr: &str) -> Result<String> {
    let slug = host.units(ws)?.review(pr)?;
    let w = host.core(ws)?;
    Ok(w.unit(&slug)?.review().unwrap_or_default().to_string())
}

/// Publishes this round's draft with the comments you kept: changes
/// requested when one of them blocks, else a comment.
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
    publish(host, ws, key, event, kept)
}

pub fn approve(host: &Host, ws: &str, key: &str, kept: &[LineComment]) -> Result<()> {
    publish(host, ws, key, "APPROVE", kept)
}

/// Tells the review agent how to change its draft.
pub fn amend(host: &Host, ws: &str, key: &str, how: &str) -> Result<()> {
    let p = pr(host, ws, key)?;
    let text = format!(
        "Amend your draft review of {key}: {how}. Rewrite `{}` for round {}.",
        review::DRAFT,
        p.round
    );
    host.units(ws)?.send(&p.slug, &text)
}

/// The person's rules, written from the starter if missing.
pub fn rules(host: &Host, ws: &str) -> Result<PathBuf> {
    let w = host.core(ws)?;
    review::ensure_rules(w.root())?;
    Ok(w.root().join(review::RULES))
}

/// `api#1253` for `acme/api#1253`.
pub fn short(key: &str) -> &str {
    key.split_once('/').map_or(key, |(_, rest)| rest)
}

fn publish(host: &Host, ws: &str, key: &str, event: &str, kept: &[LineComment]) -> Result<()> {
    let w = host.core(ws)?;
    let p = pr(host, ws, key)?;
    let Some(draft) = p.current() else {
        bail!("{key} has no draft for round {} yet", p.round);
    };
    github::submit(
        key,
        &draft.head,
        event,
        &draft.summary,
        kept,
        &w.space().env,
    )?;
    w.mark_submitted(&p.slug, &draft.head)?;
    w.refresh_prs(true)?;
    Ok(())
}

fn views(ws: &Workspace) -> Vec<PrView> {
    let cache = ws.prs();
    ws.reviews()
        .into_iter()
        .filter_map(|u| {
            let key = u.review()?.to_string();
            let pr = cache.prs.get(&key);
            let (review, unreadable) = match review::read(&u.path) {
                Some(Ok(v)) => (Some(v), None),
                Some(Err(e)) => (None, Some(e.to_string())),
                None => (None, None),
            };
            Some(PrView {
                slug: u.slug.clone(),
                title: pr.map_or_else(|| key.clone(), |p| p.title.clone()),
                author: pr.map(|p| p.author.clone()).unwrap_or_default(),
                url: pr.map_or_else(|| pr_url(&key), |p| p.url.clone()),
                head: pr.map(|p| p.head.clone()).unwrap_or_default(),
                additions: pr.map_or(0, |p| p.additions),
                deletions: pr.map_or(0, |p| p.deletions),
                checks: pr.and_then(|p| p.checks.clone()),
                unresolved: pr.map_or(0, |p| p.unresolved),
                round: u.round(),
                submitted: u.submitted().map(str::to_string),
                live: ws.live(&u),
                approach: review::approach(&u.path),
                review,
                unreadable,
                key,
            })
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
