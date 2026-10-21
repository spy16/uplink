use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use uplink_api::core::Workspace;
use uplink_api::core::github::{self, LineComment};
use uplink_api::core::review::{self, Review};
use uplink_api::core::workspace::REVIEWER;
use uplink_api::{Host, Kind, Lane, Plugin, Row, Target};

pub const ID: &str = "reviews";

pub struct Reviews;

/// Where a PR waiting on you stands, from the reviewer's result for its head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// Every rule passed and nothing in it is always yours.
    Ready,
    NeedsYou,
    /// No result for its head yet.
    PreReviewing,
}

#[derive(Debug, Clone)]
pub struct PrView {
    pub key: String,
    pub title: String,
    pub author: String,
    pub url: String,
    pub body: String,
    pub head: String,
    pub additions: u32,
    pub deletions: u32,
    /// `passing` · `failing` · `pending`.
    pub checks: Option<String>,
    /// Waiting in the reviewer's outbox.
    pub queued: bool,
    /// The latest result, possibly for an older head.
    pub review: Option<Review>,
    /// Why the result file would not parse.
    pub unreadable: Option<String>,
}

impl PrView {
    pub fn section(&self) -> Section {
        match &self.review {
            _ if self.unreadable.is_some() => Section::NeedsYou,
            Some(r) if !self.stale() && r.passed() => Section::Ready,
            Some(_) if !self.stale() => Section::NeedsYou,
            _ => Section::PreReviewing,
        }
    }

    /// The result is for a commit the PR has moved past.
    pub fn stale(&self) -> bool {
        self.review
            .as_ref()
            .is_some_and(|r| !self.head.is_empty() && r.head != self.head)
    }

    /// What a pre-reviewing PR is waiting on.
    pub fn waiting(&self) -> &'static str {
        if self.queued {
            "queued"
        } else if self.stale() {
            "new commits since the review — reviewing again"
        } else {
            "reviewing"
        }
    }

    /// The reviewer's TL;DR, else the description's first paragraph.
    pub fn summary(&self) -> (&'static str, String) {
        match self.review.as_ref().and_then(|r| r.tldr.clone()) {
            Some(t) => ("TL;DR", t),
            None => ("Description", first_paragraph(&self.body)),
        }
    }

    pub fn failed(&self) -> Vec<&str> {
        self.review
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
        if !ws.prs().requested.is_empty() {
            let _ = ws.review(&[]);
        }
        let delivered = ws.deliver_feedback().is_ok_and(|d| !d.is_empty());
        asked || delivered
    }

    fn rows(&self, ws: &Workspace) -> Vec<Row> {
        let prs = views(ws);
        let count = |s| prs.iter().filter(|p| p.section() == s).count();
        let row = |id: String, lane, kind, title: String, context: String, key: String| Row {
            id: format!("{ID}:{id}"),
            lane,
            title,
            context,
            who: String::new(),
            progress: None,
            since: None,
            asking: false,
            kind,
            target: Target::Plugin { plugin: ID, key },
        };
        let mut out: Vec<Row> = prs
            .iter()
            .filter(|p| p.section() == Section::NeedsYou)
            .map(|p| Row {
                who: p.author.clone(),
                ..row(
                    p.key.clone(),
                    Lane::YourTurn,
                    Kind::Pr,
                    format!("{} · {}", short(&p.key), p.title),
                    needs(p),
                    format!("pr/{}", p.key),
                )
            })
            .collect();
        let ready = count(Section::Ready);
        if ready > 0 {
            out.push(row(
                "ready".into(),
                Lane::YourTurn,
                Kind::Ready,
                format!("{ready} {} ready to approve", plural(ready)),
                "every rule passed".into(),
                "list".into(),
            ));
        }
        let pending = count(Section::PreReviewing);
        if pending > 0 {
            out.push(row(
                "pre-reviewing".into(),
                Lane::Working,
                Kind::Pr,
                format!("Pre-reviewing {pending} {}", plural(pending)),
                "the reviewer is checking them against your rules".into(),
                "list".into(),
            ));
        }
        out
    }
}

/// Every PR waiting on your review, newest first.
pub fn list(host: &Host, ws: &str) -> Result<Vec<PrView>> {
    Ok(views(host.core(ws)?))
}

pub fn pr(host: &Host, ws: &str, key: &str) -> Result<PrView> {
    views(host.core(ws)?)
        .into_iter()
        .find(|p| p.key == key)
        .with_context(|| format!("{key} is not waiting on your review"))
}

/// Asks the reviewer for a fresh look at each of `keys`.
pub fn hand(host: &Host, ws: &str, keys: &[&str]) -> Result<()> {
    if !keys.is_empty() {
        host.core(ws)?.review(keys)?;
    }
    Ok(())
}

/// Every PR with no result for its head that is not already queued.
pub fn unreviewed(prs: &[PrView]) -> Vec<&str> {
    prs.iter()
        .filter(|p| p.section() == Section::PreReviewing && !p.queued)
        .map(|p| p.key.as_str())
        .collect()
}

pub fn approve(host: &Host, ws: &str, key: &str, comments: &[LineComment]) -> Result<()> {
    submit(host, ws, key, true, "", comments)
}

pub fn request_changes(
    host: &Host,
    ws: &str,
    key: &str,
    body: &str,
    comments: &[LineComment],
) -> Result<()> {
    submit(host, ws, key, false, body, comments)
}

/// The person's rules, written from the starter if missing.
pub fn rules(host: &Host, ws: &str) -> Result<PathBuf> {
    let w = host.core(ws)?;
    review::ensure_rules(w.root())?;
    Ok(w.root().join(review::RULES))
}

/// The reviewer agent's unit.
pub fn reviewer_slug() -> &'static str {
    REVIEWER
}

/// Whether the reviewer agent is running.
pub fn reviewer_live(host: &Host, ws: &str) -> bool {
    host.core(ws)
        .is_ok_and(|w| w.unit(REVIEWER).is_ok_and(|u| w.live(&u)))
}

/// What a needs-you PR is waiting on you for.
pub fn needs(p: &PrView) -> String {
    if p.unreadable.is_some() {
        return "result unreadable".into();
    }
    let Some(r) = &p.review else {
        return String::new();
    };
    let mut parts = Vec::new();
    if let Some(m) = &r.manual {
        parts.push(format!("always mine: {m}"));
    }
    let failed = p.failed();
    if !failed.is_empty() {
        parts.push(format!("✗ {}", failed.join(", ")));
    }
    if !r.comments.is_empty() {
        let n = r.comments.len();
        parts.push(format!("{n} comment{}", if n == 1 { "" } else { "s" }));
    }
    parts.join(" · ")
}

/// `api#1253` for `acme/api#1253`.
pub fn short(key: &str) -> &str {
    key.split_once('/').map_or(key, |(_, rest)| rest)
}

fn submit(
    host: &Host,
    ws: &str,
    key: &str,
    approve: bool,
    body: &str,
    comments: &[LineComment],
) -> Result<()> {
    let w = host.core(ws)?;
    let p = pr(host, ws, key)?;
    if p.section() == Section::PreReviewing {
        bail!("{key} has commits the reviewer has not seen yet");
    }
    let head = p
        .review
        .as_ref()
        .map(|r| r.head.as_str())
        .unwrap_or(&p.head);
    github::submit(key, head, approve, body, comments, &w.space().env)?;
    w.refresh_prs(true)?;
    Ok(())
}

fn views(ws: &Workspace) -> Vec<PrView> {
    let cache = ws.prs();
    let queued = ws.review_queue();
    cache
        .requested
        .iter()
        .map(|r| {
            let pr = cache.prs.get(&r.key);
            let head = if r.head.is_empty() {
                pr.map(|p| p.head.clone()).unwrap_or_default()
            } else {
                r.head.clone()
            };
            let (review, unreadable) = match review::read(ws.root(), &r.key) {
                Some(Ok(v)) => (Some(v), None),
                Some(Err(e)) => (None, Some(e.to_string())),
                None => (None, None),
            };
            PrView {
                key: r.key.clone(),
                title: r.title.clone(),
                author: r.author.clone(),
                url: r.url.clone(),
                body: r.body.clone(),
                head,
                additions: r.additions,
                deletions: r.deletions,
                checks: pr.and_then(|p| p.checks.clone()),
                queued: queued.contains(&r.key),
                review,
                unreadable,
            }
        })
        .collect()
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "PR" } else { "PRs" }
}

fn first_paragraph(body: &str) -> String {
    body.trim()
        .split("\n\n")
        .find(|p| !p.trim_start().starts_with('#') && !p.trim().starts_with("<!--"))
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
