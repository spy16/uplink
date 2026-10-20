use anyhow::{Context, Result};
use uplink_api::core::workspace::REVIEWER;
use uplink_api::core::{Workspace, github};
use uplink_api::{Host, Lane, Plugin, Row, Target};

pub const ID: &str = "reviews";

pub struct Reviews;

/// Where a PR waiting on you stands with the reviewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Not handed to the reviewer yet.
    New,
    Reviewing,
    /// The reviewer wants you to look.
    NeedsYou,
    /// Approved or skipped by the reviewer.
    Done,
}

#[derive(Debug, Clone)]
pub struct PrView {
    pub key: String,
    pub title: String,
    pub author: String,
    pub url: String,
    pub stage: Stage,
    /// What the reviewer wrote: `needs you — the one thing`.
    pub verdict: Option<String>,
    /// `passing` · `failing` · `pending`.
    pub checks: Option<String>,
    /// `approved` · `changes requested` · `review required`.
    pub review: Option<String>,
    pub state: String,
}

impl Plugin for Reviews {
    fn id(&self) -> &'static str {
        ID
    }

    /// GitHub being unreachable must not stop the rest of the tick.
    fn tick(&self, ws: &Workspace) -> bool {
        let asked = ws.refresh_prs(false).unwrap_or(false);
        let delivered = ws.deliver_feedback().is_ok_and(|d| !d.is_empty());
        asked || delivered
    }

    fn rows(&self, ws: &Workspace) -> Vec<Row> {
        views(ws)
            .into_iter()
            .filter_map(|p| {
                // New ones wait on the Reviews page; the board gets what the
                // reviewer is on and what it hands back.
                let (lane, context) = match p.stage {
                    Stage::NeedsYou => (Lane::YourTurn, p.verdict.clone().unwrap_or_default()),
                    Stage::Reviewing => (Lane::Working, "Reviewer is on it".to_string()),
                    Stage::New | Stage::Done => return None,
                };
                Some(Row {
                    id: format!("{ID}:{}", p.key),
                    lane,
                    title: format!("{} · {}", p.key, p.title),
                    context,
                    who: p.author.clone(),
                    progress: None,
                    since: None,
                    asking: false,
                    target: Target::Plugin {
                        plugin: ID,
                        key: format!("pr/{}", p.key),
                    },
                })
            })
            .collect()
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

/// Hands PRs to the reviewer; none named hands every one it has not had.
pub fn hand(host: &Host, ws: &str, keys: &[&str]) -> Result<()> {
    host.core(ws)?.review(keys)?;
    Ok(())
}

pub fn approve(host: &Host, ws: &str, key: &str) -> Result<()> {
    let w = host.core(ws)?;
    github::submit(&pr(host, ws, key)?.url, true, "", &w.space().env)?;
    w.refresh_prs(true)?;
    Ok(())
}

pub fn request_changes(host: &Host, ws: &str, key: &str, body: &str) -> Result<()> {
    let w = host.core(ws)?;
    github::submit(&pr(host, ws, key)?.url, false, body, &w.space().env)?;
    w.refresh_prs(true)?;
    Ok(())
}

pub fn diff(host: &Host, ws: &str, key: &str) -> Result<String> {
    let w = host.core(ws)?;
    Ok(github::diff(&pr(host, ws, key)?.url, &w.space().env)?)
}

/// The reviewer agent's unit.
pub fn reviewer_slug() -> &'static str {
    REVIEWER
}

fn views(ws: &Workspace) -> Vec<PrView> {
    let cache = ws.prs();
    let verdicts = ws.verdicts();
    let queued = ws.review_queue();
    cache
        .requested
        .iter()
        .map(|r| {
            let verdict = verdicts.get(&r.key).filter(|v| !v.is_empty()).cloned();
            let stage = match verdict.as_deref() {
                _ if queued.contains(&r.key) => Stage::Reviewing,
                None => Stage::New,
                Some(v) if v.starts_with("needs you") => Stage::NeedsYou,
                Some(v) if v.starts_with("approved") || v.starts_with("skipped") => Stage::Done,
                Some(_) => Stage::Reviewing,
            };
            let pr = cache.prs.get(&r.key);
            PrView {
                key: r.key.clone(),
                title: r.title.clone(),
                author: r.author.clone(),
                url: r.url.clone(),
                stage,
                verdict,
                checks: pr.and_then(|p| p.checks.clone()),
                review: pr.and_then(|p| p.review.clone()),
                state: pr.map(|p| p.state.clone()).unwrap_or_else(|| "open".into()),
            }
        })
        .collect()
}
