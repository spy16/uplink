//! What GitHub says about the PRs units point at, and what changed on them.
//!
//! A unit names its PRs in its README; whether one is open, merged, green or
//! waiting on review is GitHub's to say. This asks — over [`crate::http`], so
//! as whoever the token belongs to — and keeps the answer in a machine-local
//! cache, since the state is fetched rather than written and has no business
//! in the file.
//!
//! One GraphQL call covers up to [`CHUNK`] PRs. Each PR keeps a cursor — the
//! newest GitHub timestamp seen on it — and the next call asks only for the
//! timeline after it, which is both what keeps the call cheap and what turns a
//! refresh into [`Event`]s.
//!
//! "You" is the token's account. The agents post as that account too, so a
//! review or comment by anyone else is feedback, and one by you is the
//! agent's own reply.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::spawn::Env;
use crate::{Error, Result, http, store, time};

// ===== constants =====

/// The least time between two polls when config does not say; the
/// rate-limit budget can only widen it.
pub const DEFAULT_POLL_SECS: u64 = 15;
/// The share of the hourly GraphQL points polling may spend: review sessions'
/// `gh` calls and your own share the same account.
const POLL_SHARE: f64 = 0.2;
/// Under this share of the points left, polling waits for the reset.
const RESERVE: f64 = 0.2;
/// The least time between two asks about one run: each is a REST call of its
/// own.
const RUN_EVERY_MS: i64 = 30_000;
/// Bumped when the cache's shape changes: a cache from another version is
/// read as nothing seen yet, so an upgrade cannot replay old activity.
const VERSION: u32 = 4;
/// Timeline items per PR per refresh. More than this between two polls is
/// summarised from what fits.
const TIMELINE: u32 = 50;
/// Review threads read per PR; a PR with more counts only these.
const THREADS: u32 = 100;
/// PRs per GraphQL call, so one slow group cannot fail the rest.
const CHUNK: usize = 15;
/// How far this machine's clock may run ahead of GitHub's when a lost submit
/// is looked for.
const SKEW_MS: i64 = 30_000;

// ===== public types =====

/// A PR, spelled so GitHub can find it: `owner/repo#number`.
pub type Key = String;

/// An open PR a search found.
#[derive(Debug, Clone)]
pub struct Found {
    pub key: Key,
    pub author: String,
    pub bot: bool,
    /// RFC 3339, GitHub's clock.
    pub updated: String,
    pub head: String,
    /// The searcher's latest submitted review.
    pub mine: Option<Mine>,
    /// It asks the searcher for a review by name.
    pub requested: bool,
}

/// What GitHub reported, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pr {
    /// `open` · `draft` · `merged` · `closed`.
    pub state: String,
    pub title: String,
    /// `approved` · `changes requested` · `review required`, when GitHub has
    /// one.
    pub review: Option<String>,
    pub url: String,
    #[serde(default)]
    pub author: String,
    /// The head commit, so a push to someone else's PR is noticed.
    #[serde(default)]
    pub head: String,
    /// `passing` · `failing` · `pending`; `None` when the head has no checks.
    #[serde(default)]
    pub checks: Option<String>,
    /// The newest GitHub timestamp seen on this PR. GitHub's clock, never
    /// this machine's, so skew cannot lose or repeat an event.
    #[serde(default)]
    pub cursor: String,
    /// The head whose failing checks were already reported — a flaky job
    /// failing twice on one commit is one event.
    #[serde(default)]
    pub failed_head: Option<String>,
    /// When it merged, RFC 3339.
    #[serde(default)]
    pub merged: Option<String>,
    #[serde(default)]
    pub additions: u32,
    #[serde(default)]
    pub deletions: u32,
    /// Review threads not yet resolved.
    #[serde(default)]
    pub unresolved: u32,
    #[serde(default)]
    pub resolved: u32,
    /// Open threads you started whose last comment is yours.
    #[serde(default)]
    pub waiting: u32,
    /// When someone last answered an open thread you started, RFC 3339.
    #[serde(default)]
    pub answered: Option<String>,
    /// Your latest submitted review.
    #[serde(default)]
    pub mine: Option<Mine>,
}

/// A review you submitted: its state, the commit it was made at, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mine {
    /// `APPROVED` · `CHANGES_REQUESTED` · `COMMENTED` · `DISMISSED`.
    pub state: String,
    pub commit: String,
    /// RFC 3339; empty in a cache written before it was fetched.
    #[serde(default)]
    pub at: String,
}

/// A line comment in a submitted review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineComment {
    pub path: String,
    pub line: u32,
    /// The line is one the PR removes, by its old number.
    pub old: bool,
    pub body: String,
}

/// The cache: every PR last fetched, and when the fetch ran.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Cache {
    #[serde(default)]
    pub version: u32,
    pub fetched_ms: i64,
    /// The `gh` login the cache was fetched as.
    #[serde(default)]
    pub viewer: String,
    pub prs: BTreeMap<Key, Pr>,
    #[serde(default)]
    pub issues: BTreeMap<Key, Issue>,
    #[serde(default)]
    pub runs: BTreeMap<Key, Run>,
    /// GitHub's GraphQL rate limit, as the fetch left it.
    #[serde(default)]
    pub budget: Option<Budget>,
}

/// An issue a unit watches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// `open` · `closed`.
    pub state: String,
    pub title: String,
    pub url: String,
    /// As [`Pr::cursor`].
    pub cursor: String,
}

/// A GitHub Actions run a unit watches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub name: String,
    /// `queued` · `in_progress` · `completed` …
    pub status: String,
    /// `success` · `failure` · `cancelled` …, once completed.
    pub conclusion: Option<String>,
    pub url: String,
    /// When it was last asked about, by this machine's clock.
    #[serde(default)]
    pub checked_ms: i64,
}

/// What the last poll cost and what the account has left this hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    pub cost: u32,
    pub remaining: u32,
    pub limit: u32,
    pub reset_ms: i64,
}

/// Something that happened on a PR since the last refresh.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub key: Key,
    pub kind: Kind,
    /// Who did it, when it was someone.
    pub by: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    ChangesRequested,
    Reviewed,
    Comments(u32),
    ChecksFailing,
    Approved,
    Merged,
    Closed,
    RunFailed,
    RunPassed,
}

// ===== public API =====

/// A run's key, `owner/repo/actions/runs/<id>`, from its link, or from
/// `owner/repo` and its id.
pub fn run_key(raw: &str, id: Option<&str>) -> Option<Key> {
    let (repo, id) = match raw.split_once("/actions/runs/") {
        Some((_, rest)) => (owner_repo(raw)?, rest.split(['/', '?', '#']).next()?),
        None => (raw.trim().to_string(), id?),
    };
    id.parse::<u64>().ok()?;
    split(&format!("{repo}#1"))?;
    Some(format!("{repo}/actions/runs/{id}"))
}

/// `owner/repo#n` for a ref, using `org` for a bare `repo#n` — or nothing, if
/// it names no owner and there is no org to assume.
pub fn key(repo: &str, number: u32, url: Option<&str>, org: Option<&str>) -> Option<Key> {
    let path = match url.and_then(owner_repo) {
        Some(from_url) => from_url,
        None if repo.contains('/') => repo.to_string(),
        None => format!("{}/{repo}", org?),
    };
    Some(format!("{path}#{number}"))
}

/// A PR as someone typed it — `owner/repo#n`, a link, or `repo#n` under
/// `org` — as a key, or nothing if it names no PR.
pub fn parse(raw: &str, org: Option<&str>) -> Option<Key> {
    let raw = raw.trim();
    let key = match raw.split_once("/pull/") {
        Some((_, n)) => format!("{}#{}", owner_repo(raw)?, n.split(['/', '#', '?']).next()?),
        None if raw.contains('/') => raw.to_string(),
        None => format!("{}/{raw}", org?),
    };
    split(&key).map(|(o, n, num)| format!("{o}/{n}#{num}"))
}

impl Cache {
    pub fn read(path: &Path) -> Self {
        store::read(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        let body = serde_json::to_string_pretty(self).map_err(|e| Error::Invalid {
            what: "PR cache".into(),
            value: e.to_string(),
        })?;
        store::write(path, &body)
    }

    /// When the next poll may run: `floor_secs` after this one, widened so
    /// polling spends at most [`POLL_SHARE`] of the hourly points, and held
    /// to the reset once fewer than [`RESERVE`] of them are left.
    pub fn next_ms(&self, floor_secs: u64) -> i64 {
        let mut gap = floor_secs as i64 * 1000;
        let Some(b) = self.budget.filter(|b| b.limit > 0) else {
            return self.fetched_ms + gap;
        };
        let share = (b.limit as f64 * POLL_SHARE).max(1.);
        gap = gap.max((b.cost as f64 * 3_600_000. / share) as i64);
        let next = self.fetched_ms + gap;
        if (b.remaining as f64) < b.limit as f64 * RESERVE {
            next.max(b.reset_ms)
        } else {
            next
        }
    }

    /// What this cache can be diffed against: itself, unless it was written
    /// by another version or as another account — then nothing has been
    /// seen, and a refresh only stamps.
    fn baseline(&self, viewer: &str) -> Option<&Self> {
        (self.version == VERSION && self.viewer == viewer).then_some(self)
    }
}

impl Kind {
    /// Whether this asks the agent to do something, rather than telling it
    /// something happened — the difference between starting it and waiting.
    pub fn actionable(self) -> bool {
        matches!(
            self,
            Kind::ChangesRequested
                | Kind::Reviewed
                | Kind::Comments(_)
                | Kind::ChecksFailing
                | Kind::RunFailed
        )
    }

    /// Whether nothing more will happen on what it is about.
    pub fn ends(self) -> bool {
        matches!(
            self,
            Kind::Merged | Kind::Closed | Kind::RunFailed | Kind::RunPassed
        )
    }
}

/// Asks GitHub about every PR and issue, [`CHUNK`] at a time in one GraphQL
/// call each, and about each run not yet finished. Returns the new cache and
/// what changed against `previous`. Keys GitHub does not know are left out; a
/// chunk that fails keeps its items as `previous` had them. Fails only when
/// every chunk does.
pub fn fetch(
    keys: &[Key],
    issues: &[Key],
    runs: &[Key],
    previous: &Cache,
    env: &Env,
) -> Result<(Cache, Vec<Event>)> {
    let mut next = Cache {
        version: VERSION,
        fetched_ms: time::now_ms(),
        viewer: previous.viewer.clone(),
        prs: BTreeMap::new(),
        issues: BTreeMap::new(),
        runs: BTreeMap::new(),
        budget: previous.budget,
    };
    if keys.is_empty() && issues.is_empty() && runs.is_empty() {
        return Ok((next, Vec::new()));
    }
    let viewer = http::viewer(env)?;
    let base = previous.baseline(&viewer);
    next.viewer = viewer.clone();
    let mut events = Vec::new();
    let mut cost = 0;
    let mut answered = false;
    let mut failed = None;
    let items: Vec<(&Key, bool)> = keys
        .iter()
        .map(|k| (k, false))
        .chain(issues.iter().map(|k| (k, true)))
        .collect();
    for chunk in items.chunks(CHUNK) {
        let data = match http::graphql(&query(chunk, base, &viewer), env) {
            // GitHub answers a rejected query, a rate limit or a bad token
            // with only `errors`. Taking that as "no PRs" would forget every
            // cursor.
            Ok(body) if body["data"].is_null() => Err(Error::Github(
                body["errors"][0]["message"]
                    .as_str()
                    .unwrap_or("no data")
                    .into(),
            )),
            Ok(mut body) => Ok(body["data"].take()),
            Err(e) => Err(e),
        };
        let data = match data {
            Ok(d) => d,
            Err(e) => {
                for (k, _) in chunk {
                    if let Some(pr) = base.and_then(|b| b.prs.get(*k)) {
                        next.prs.insert((*k).clone(), pr.clone());
                    }
                    if let Some(issue) = base.and_then(|b| b.issues.get(*k)) {
                        next.issues.insert((*k).clone(), issue.clone());
                    }
                }
                failed = Some(e);
                continue;
            }
        };
        answered = true;
        let limit = &data["rateLimit"];
        cost += limit["cost"].as_u64().unwrap_or(0) as u32;
        next.budget = Some(Budget {
            cost,
            remaining: limit["remaining"].as_u64().unwrap_or(0) as u32,
            limit: limit["limit"].as_u64().unwrap_or(0) as u32,
            reset_ms: limit["resetAt"]
                .as_str()
                .and_then(time::from_rfc3339)
                .unwrap_or(0),
        });
        for (i, (k, issue)) in chunk.iter().enumerate() {
            let node = &data[format!("p{i}")];
            if *issue {
                let node = &node["issue"];
                if node.is_null() {
                    continue;
                }
                let old = base.and_then(|b| b.issues.get(*k));
                let (it, mut found) = read_issue(k, node, old, &viewer);
                events.append(&mut found);
                next.issues.insert((*k).clone(), it);
                continue;
            }
            let node = &node["pullRequest"];
            if node.is_null() {
                continue;
            }
            let old = base.and_then(|b| b.prs.get(*k));
            let (pr, mut found) = read_pr(k, node, old, &viewer);
            events.append(&mut found);
            next.prs.insert((*k).clone(), pr);
        }
    }
    for k in runs {
        let old = previous.runs.get(k);
        if let Some(old) =
            old.filter(|r| r.status == "completed" || next.fetched_ms - r.checked_ms < RUN_EVERY_MS)
        {
            next.runs.insert(k.clone(), old.clone());
            continue;
        }
        match http::read(&format!("/repos/{k}"), None, env) {
            Ok(body) => {
                answered = true;
                let run = Run {
                    checked_ms: next.fetched_ms,
                    ..read_run(&body)
                };
                if run.status == "completed" {
                    let kind = match run.conclusion.as_deref() {
                        Some("success" | "skipped" | "neutral") => Kind::RunPassed,
                        _ => Kind::RunFailed,
                    };
                    events.push(Event {
                        key: k.clone(),
                        kind,
                        by: None,
                    });
                }
                next.runs.insert(k.clone(), run);
            }
            Err(e) => {
                if let Some(run) = old {
                    next.runs.insert(k.clone(), run.clone());
                }
                failed = Some(e);
            }
        }
    }
    match failed {
        Some(e) if !answered => Err(e),
        Some(e) => {
            eprintln!("uplink: some PRs kept their last state: {e}");
            Ok((next, events))
        }
        None => Ok((next, events)),
    }
}

/// Submits a review on `key` as the token's account, pinned to `head`:
/// `event` is `APPROVE`, `REQUEST_CHANGES` or `COMMENT`, with `body` and
/// `comments` on lines. A submit whose answer is lost is looked for on the
/// PR before it is sent again, and sent again only when it is not there.
pub fn submit(
    key: &str,
    head: &str,
    event: &str,
    body: &str,
    comments: &[LineComment],
    env: &Env,
) -> Result<()> {
    let (owner, name, number) = split(key).ok_or_else(|| Error::Invalid {
        what: "a PR".into(),
        value: key.to_string(),
    })?;
    let comments: Vec<Value> = comments
        .iter()
        .map(|c| {
            let side = if c.old { "LEFT" } else { "RIGHT" };
            serde_json::json!({"path": c.path, "line": c.line, "side": side, "body": c.body})
        })
        .collect();
    let review = serde_json::json!({
        "commit_id": head,
        "event": event,
        "body": body,
        "comments": comments,
    });
    let path = format!("/repos/{owner}/{name}/pulls/{number}/reviews");
    let viewer = http::viewer(env)?;
    let since = time::now_ms() - SKEW_MS;
    let mut lost = String::new();
    for _ in 0..2 {
        lost = match http::send(&path, Some(&review), env) {
            Ok(r) if r.ok() => return Ok(()),
            Ok(r) if r.status < 500 => return Err(r.error(&path)),
            Ok(r) => r.reason(),
            Err(e) => e,
        };
        let reviews = http::read(&format!("{path}?per_page=100"), None, env).map_err(|e| {
            Error::Github(format!(
                "{key}: {lost}, and whether the review posted is unknown ({e}): look on GitHub before submitting again"
            ))
        })?;
        if landed(&reviews, &viewer, head, event, since) {
            return Ok(());
        }
    }
    Err(Error::Github(format!("{key}: {lost}")))
}

/// The commit `key`'s branch points at now.
pub fn head(key: &str, env: &Env) -> Result<String> {
    let (owner, name, number) = split(key).ok_or_else(|| Error::Invalid {
        what: "a PR".into(),
        value: key.to_string(),
    })?;
    let pr = http::read(&format!("/repos/{owner}/{name}/pulls/{number}"), None, env)?;
    Ok(pr["head"]["sha"].as_str().unwrap_or_default().to_string())
}

/// The open PRs stacked with `key` in its repo, bottom first: each one's
/// base branch is the head branch of one below it.
pub fn stack(key: &str, env: &Env) -> Result<Vec<Key>> {
    let (owner, name, number) = split(key).ok_or_else(|| Error::Invalid {
        what: "a PR".into(),
        value: key.to_string(),
    })?;
    stacked(owner, name, number, |q| {
        http::read(&format!("/repos/{owner}/{name}/pulls{q}"), None, env)
    })
}

/// Open PRs, not drafts and not `viewer`'s, in repos still in use, updated
/// on or after `since` (`YYYY-MM-DD`) when set, for each of `scopes`: search
/// qualifiers such as `repo:o/r`. At most 100 a scope, the latest updated.
pub fn search(
    scopes: &[String],
    viewer: &str,
    since: Option<&str>,
    env: &Env,
) -> Result<Vec<Found>> {
    let updated = since.map_or(String::new(), |d| format!(" updated:>={d}"));
    let mut q = String::from("query {");
    for (i, scope) in scopes.iter().enumerate() {
        let terms = format!(
            "is:pr is:open draft:false archived:false -author:{viewer}{updated} sort:updated-desc {scope}"
        );
        q.push_str(&format!(
            " s{i}: search(query: {terms:?}, type: ISSUE, first: 100) {{ nodes {{ ... on PullRequest \
             {{ number updatedAt headRefOid repository {{ nameWithOwner }} author {{ __typename login }} \
             mine: reviews(last: 1, author: {viewer:?}, states: [APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED]) \
             {{ nodes {{ state submittedAt commit {{ oid }} }} }} \
             reviewRequests(first: 20) {{ nodes {{ requestedReviewer {{ ... on User {{ login }} }} }} }} }} }} }}"
        ));
    }
    q.push_str(" }");
    let body = http::graphql(&q, env)?;
    if body["data"].is_null() {
        return Err(Error::Github(
            body["errors"][0]["message"]
                .as_str()
                .unwrap_or("search: no data")
                .into(),
        ));
    }
    let mut found = Vec::new();
    for i in 0..scopes.len() {
        for n in body["data"][format!("s{i}")]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let (Some(repo), Some(number)) = (
                n["repository"]["nameWithOwner"].as_str(),
                n["number"].as_u64(),
            ) else {
                continue;
            };
            let author = str_of(&n["author"]["login"]);
            found.push(Found {
                key: format!("{repo}#{number}"),
                bot: n["author"]["__typename"].as_str() == Some("Bot") || author.ends_with("[bot]"),
                author,
                updated: str_of(&n["updatedAt"]),
                head: str_of(&n["headRefOid"]),
                mine: n["mine"]["nodes"][0]["state"].as_str().map(|state| Mine {
                    state: state.into(),
                    commit: str_of(&n["mine"]["nodes"][0]["commit"]["oid"]),
                    at: str_of(&n["mine"]["nodes"][0]["submittedAt"]),
                }),
                requested: n["reviewRequests"]["nodes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|r| {
                        r["requestedReviewer"]["login"]
                            .as_str()
                            .is_some_and(|l| l.eq_ignore_ascii_case(viewer))
                    }),
            });
        }
    }
    Ok(found)
}

/// The files each PR changes, the first 100, [`CHUNK`] PRs a call.
pub fn files(keys: &[Key], env: &Env) -> Result<BTreeMap<Key, Vec<String>>> {
    let mut out = BTreeMap::new();
    for chunk in keys.chunks(CHUNK) {
        let mut q = String::from("query {");
        for (i, k) in chunk.iter().enumerate() {
            if let Some((owner, name, number)) = split(k) {
                q.push_str(&format!(
                    " f{i}: repository(owner: {owner:?}, name: {name:?}) {{ pullRequest(number: {number}) \
                     {{ files(first: 100) {{ nodes {{ path }} }} }} }}"
                ));
            }
        }
        q.push_str(" }");
        let body = http::graphql(&q, env)?;
        for (i, k) in chunk.iter().enumerate() {
            let paths = body["data"][format!("f{i}")]["pullRequest"]["files"]["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| str_of(&f["path"]))
                .collect();
            out.insert(k.clone(), paths);
        }
    }
    Ok(out)
}

// ===== private =====

/// Whether `reviews`, a PR's reviews as REST lists them, hold one `viewer`
/// submitted as `event` at `head` since `since_ms`.
fn landed(reviews: &Value, viewer: &str, head: &str, event: &str, since_ms: i64) -> bool {
    let state = match event {
        "APPROVE" => "APPROVED",
        "REQUEST_CHANGES" => "CHANGES_REQUESTED",
        _ => "COMMENTED",
    };
    reviews.as_array().into_iter().flatten().any(|r| {
        r["user"]["login"].as_str() == Some(viewer)
            && r["commit_id"].as_str() == Some(head)
            && r["state"].as_str() == Some(state)
            && r["submitted_at"]
                .as_str()
                .and_then(time::from_rfc3339)
                .is_some_and(|at| at >= since_ms)
    })
}

fn query(items: &[(&Key, bool)], base: Option<&Cache>, viewer: &str) -> String {
    let mut q = String::from("query {");
    for (i, (k, issue)) in items.iter().enumerate() {
        let Some((owner, name, number)) = split(k) else {
            continue;
        };
        if *issue {
            let since = base
                .and_then(|b| b.issues.get(*k))
                .map(|it| it.cursor.as_str())
                .filter(|c| !c.is_empty());
            let timeline = since.map_or(String::new(), |since| {
                format!(
                    " timelineItems(since: {since:?}, first: {TIMELINE}, itemTypes: [ISSUE_COMMENT]) \
                     {{ nodes {{ __typename ... on IssueComment {{ createdAt author {{ __typename login }} }} }} }}"
                )
            });
            q.push_str(&format!(
                " p{i}: repository(owner: {owner:?}, name: {name:?}) {{ issue(number: {number}) \
                 {{ state title url updatedAt{timeline} }} }}"
            ));
            continue;
        }
        // A PR seen before asks for its timeline since then; one never seen
        // only stamps, so the first refresh after adding it says nothing.
        let timeline = match base.and_then(|b| b.prs.get(*k)).map(|p| p.cursor.as_str()) {
            Some(since) if !since.is_empty() => format!(
                " timelineItems(since: {since:?}, first: {TIMELINE}, itemTypes: [PULL_REQUEST_REVIEW, ISSUE_COMMENT]) \
                 {{ nodes {{ __typename \
                 ... on PullRequestReview {{ state body submittedAt author {{ __typename login }} comments {{ totalCount }} }} \
                 ... on IssueComment {{ createdAt author {{ __typename login }} }} }} }}"
            ),
            _ => String::new(),
        };
        q.push_str(&format!(
            " p{i}: repository(owner: {owner:?}, name: {name:?}) {{ pullRequest(number: {number}) \
             {{ state isDraft title reviewDecision url updatedAt mergedAt headRefOid additions deletions \
             author {{ login }} reviewThreads(first: {THREADS}) {{ nodes {{ isResolved \
             opener: comments(first: 1) {{ nodes {{ author {{ login }} }} }} \
             latest: comments(last: 1) {{ nodes {{ author {{ login }} createdAt }} }} }} }} \
             mine: reviews(last: 1, author: {viewer:?}, states: [APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED]) \
             {{ nodes {{ state submittedAt commit {{ oid }} }} }} \
             commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{ state }} }} }} }}{timeline} }} }}"
        ));
    }
    q.push_str(" rateLimit { cost remaining limit resetAt } }");
    q
}

/// One PR from the response, and the events its timeline and state changes
/// amount to against what was cached for it.
fn read_pr(key: &str, node: &Value, old: Option<&Pr>, viewer: &str) -> (Pr, Vec<Event>) {
    let state = match (node["state"].as_str(), node["isDraft"].as_bool()) {
        (Some("OPEN"), Some(true)) => "draft",
        (Some("OPEN"), _) => "open",
        (Some("MERGED"), _) => "merged",
        _ => "closed",
    };
    let checks = match node["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"].as_str()
    {
        Some("SUCCESS") => Some("passing"),
        Some("FAILURE" | "ERROR") => Some("failing"),
        Some(_) => Some("pending"),
        None => None,
    };
    let mut pr = Pr {
        state: state.into(),
        title: str_of(&node["title"]),
        review: node["reviewDecision"]
            .as_str()
            .map(|r| r.to_lowercase().replace('_', " ")),
        url: str_of(&node["url"]),
        author: str_of(&node["author"]["login"]),
        head: str_of(&node["headRefOid"]),
        checks: checks.map(str::to_string),
        cursor: old.map(|o| o.cursor.clone()).unwrap_or_default(),
        failed_head: old.and_then(|o| o.failed_head.clone()),
        merged: node["mergedAt"].as_str().map(str::to_string),
        additions: node["additions"].as_u64().unwrap_or_default() as u32,
        deletions: node["deletions"].as_u64().unwrap_or_default() as u32,
        unresolved: threads(node, false),
        resolved: threads(node, true),
        waiting: 0,
        answered: None,
        mine: node["mine"]["nodes"][0]["state"]
            .as_str()
            .map(|state| Mine {
                state: state.into(),
                commit: str_of(&node["mine"]["nodes"][0]["commit"]["oid"]),
                at: str_of(&node["mine"]["nodes"][0]["submittedAt"]),
            }),
    };
    (pr.waiting, pr.answered) = answers(node, viewer);
    let Some(old) = old else {
        pr.cursor = str_of(&node["updatedAt"]);
        return (pr, Vec::new());
    };

    let mine = pr.author == viewer;
    let mut events = Vec::new();
    let mut event = |kind, by: Option<&str>| {
        events.push(Event {
            key: key.to_string(),
            kind,
            by: by.map(str::to_string),
        })
    };

    for item in node["timelineItems"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let at = str_of(item.get("submittedAt").unwrap_or(&item["createdAt"]));
        // `since` is inclusive, and a draft review has no time at all.
        if at.is_empty() || at.as_str() <= old.cursor.as_str() {
            continue;
        }
        if at > pr.cursor {
            pr.cursor = at;
        }
        let by = str_of(&item["author"]["login"]);
        let bot = item["author"]["__typename"].as_str() == Some("Bot");
        if !mine || by == viewer {
            continue;
        }
        let kind = match (item["__typename"].as_str(), item["state"].as_str()) {
            (Some("PullRequestReview"), Some("CHANGES_REQUESTED")) => Kind::ChangesRequested,
            // A bot's opinion is only worth an interruption when it blocks.
            _ if bot => continue,
            (Some("PullRequestReview"), Some("APPROVED")) => Kind::Approved,
            (Some("PullRequestReview"), Some("COMMENTED"))
                if str_of(&item["body"]).trim().is_empty() =>
            {
                Kind::Comments(item["comments"]["totalCount"].as_u64().unwrap_or(1) as u32)
            }
            (Some("PullRequestReview"), Some("COMMENTED")) => Kind::Reviewed,
            (Some("IssueComment"), _) => Kind::Comments(1),
            _ => continue,
        };
        event(kind, Some(&by));
    }

    if mine
        && pr.checks.as_deref() == Some("failing")
        && pr.failed_head.as_deref() != Some(&pr.head)
    {
        pr.failed_head = Some(pr.head.clone());
        event(Kind::ChecksFailing, None);
    }
    if old.state != pr.state {
        match state {
            "merged" => event(Kind::Merged, None),
            "closed" => event(Kind::Closed, None),
            _ => {}
        }
    }
    (pr, events)
}

/// One issue from the response: comments by anyone but you since the
/// cursor, and its closing.
fn read_issue(key: &str, node: &Value, old: Option<&Issue>, viewer: &str) -> (Issue, Vec<Event>) {
    let state = match node["state"].as_str() {
        Some("OPEN") => "open",
        _ => "closed",
    };
    let mut issue = Issue {
        state: state.into(),
        title: str_of(&node["title"]),
        url: str_of(&node["url"]),
        cursor: old.map(|o| o.cursor.clone()).unwrap_or_default(),
    };
    let Some(old) = old else {
        issue.cursor = str_of(&node["updatedAt"]);
        return (issue, Vec::new());
    };
    let mut events = Vec::new();
    for item in node["timelineItems"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let at = str_of(&item["createdAt"]);
        if at.is_empty() || at.as_str() <= old.cursor.as_str() {
            continue;
        }
        if at > issue.cursor {
            issue.cursor = at;
        }
        let by = str_of(&item["author"]["login"]);
        if by == viewer || item["author"]["__typename"].as_str() == Some("Bot") {
            continue;
        }
        events.push(Event {
            key: key.to_string(),
            kind: Kind::Comments(1),
            by: Some(by),
        });
    }
    if old.state != issue.state && state == "closed" {
        events.push(Event {
            key: key.to_string(),
            kind: Kind::Closed,
            by: None,
        });
    }
    (issue, events)
}

fn read_run(body: &Value) -> Run {
    Run {
        name: str_of(&body["name"]),
        status: str_of(&body["status"]),
        conclusion: body["conclusion"].as_str().map(str::to_string),
        url: str_of(&body["html_url"]),
        checked_ms: 0,
    }
}

/// Of the open threads `viewer` started: how many end with their comment,
/// and when the latest that ends with someone else's got it.
fn answers(node: &Value, viewer: &str) -> (u32, Option<String>) {
    let login = |t: &Value, at: &str| t[at]["nodes"][0]["author"]["login"].as_str() == Some(viewer);
    let mut waiting = 0;
    let mut answered: Option<String> = None;
    let open = node["reviewThreads"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["isResolved"].as_bool() == Some(false) && login(t, "opener"));
    for t in open {
        if login(t, "latest") {
            waiting += 1;
            continue;
        }
        let at = str_of(&t["latest"]["nodes"][0]["createdAt"]);
        if answered.as_ref().is_none_or(|a| at > *a) {
            answered = Some(at);
        }
    }
    (waiting, answered)
}

fn threads(node: &Value, resolved: bool) -> u32 {
    node["reviewThreads"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["isResolved"].as_bool() == Some(resolved))
        .count() as u32
}

fn str_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// `owner/repo` from a GitHub PR link.
fn owner_repo(url: &str) -> Option<String> {
    let rest = url.split("github.com/").nth(1)?;
    let mut parts = rest.split('/');
    let owner = parts.next().filter(|s| !s.is_empty())?;
    let repo = parts.next().filter(|s| !s.is_empty())?;
    Some(format!("{owner}/{repo}"))
}

/// `owner`, `name`, `number` — only for a key GitHub could hold, so one odd
/// line in a README cannot get the whole query rejected.
pub(crate) fn split(key: &str) -> Option<(&str, &str, u32)> {
    let (path, number) = key.rsplit_once('#')?;
    let (owner, name) = path.split_once('/')?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    };
    (plain(owner) && plain(name)).then_some(())?;
    Some((owner, name, number.parse().ok()?))
}

/// [`stack`], with `pulls` reading `/repos/{owner}/{name}/pulls{q}`.
fn stacked(
    owner: &str,
    name: &str,
    number: u32,
    pulls: impl Fn(&str) -> Result<Value>,
) -> Result<Vec<Key>> {
    let branch = |p: &Value, side: &str| p[side]["ref"].as_str().unwrap_or_default().to_string();
    let num = |p: &Value| p["number"].as_u64().unwrap_or_default() as u32;
    let open = |filter: String| -> Result<Vec<Value>> {
        let found = pulls(&format!("?state=open&per_page=100&{filter}"))?;
        Ok(found.as_array().cloned().unwrap_or_default())
    };
    let me = pulls(&format!("/{number}"))?;
    let mut seen = vec![number];
    let mut below = Vec::new();
    let mut base = branch(&me, "base");
    while let Some(p) = open(format!("head={owner}:{}", escape(&base)))?
        .into_iter()
        .next()
    {
        if seen.contains(&num(&p)) {
            break;
        }
        seen.push(num(&p));
        below.push(num(&p));
        base = branch(&p, "base");
    }
    below.reverse();
    let mut above = Vec::new();
    let mut heads = vec![branch(&me, "head")];
    while let Some(head) = heads.pop() {
        for p in open(format!("base={}", escape(&head)))? {
            if !seen.contains(&num(&p)) {
                seen.push(num(&p));
                above.push(num(&p));
                heads.push(branch(&p, "head"));
            }
        }
    }
    Ok(below
        .into_iter()
        .chain([number])
        .chain(above)
        .map(|n| format!("{owner}/{name}#{n}"))
        .collect())
}

/// `s` as a query value.
fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ME: &str = "spy16";
    const KEY: &str = "acme/feed#1";

    #[test]
    fn a_stack_runs_from_its_bottom_to_its_top() {
        let pr = |n: u32, base: &str, head: &str| json!({"number": n, "base": {"ref": base}, "head": {"ref": head}});
        let prs = [
            pr(1, "main", "a"),
            pr(2, "a", "b"),
            pr(3, "b", "c"),
            pr(4, "b", "d"),
            pr(5, "main", "e"),
        ];
        let pulls = |q: &str| -> Result<Value> {
            if let Some(n) = q.strip_prefix('/') {
                return Ok(prs[n.parse::<usize>().unwrap() - 1].clone());
            }
            let (side, branch) = match q.rsplit_once("&head=acme:") {
                Some((_, b)) => ("head", b),
                None => ("base", q.rsplit_once("&base=").unwrap().1),
            };
            let hits = prs.iter().filter(|p| p[side]["ref"] == branch);
            Ok(Value::Array(hits.cloned().collect()))
        };
        let stack = |n| stacked("acme", "feed", n, pulls).unwrap();
        let keys =
            |ns: &[u32]| -> Vec<Key> { ns.iter().map(|n| format!("acme/feed#{n}")).collect() };
        assert_eq!(stack(2), keys(&[1, 2, 3, 4]));
        assert_eq!(stack(3), keys(&[1, 2, 3]));
        assert_eq!(stack(5), keys(&[5]));
    }

    #[test]
    fn a_thread_you_started_is_answered_when_its_last_comment_is_not_yours() {
        let thread = |resolved, opener: &str, latest: &str, at: &str| {
            json!({
                "isResolved": resolved,
                "opener": {"nodes": [{"author": {"login": opener}}]},
                "latest": {"nodes": [{"author": {"login": latest}, "createdAt": at}]},
            })
        };
        let node = json!({"reviewThreads": {"nodes": [
            thread(false, ME, ME, "2026-10-01T00:00:00Z"),
            thread(false, ME, "dev", "2026-10-02T00:00:00Z"),
            thread(false, ME, "dev", "2026-10-03T00:00:00Z"),
            thread(true, ME, "dev", "2026-10-04T00:00:00Z"),
            thread(false, "other", "dev", "2026-10-05T00:00:00Z"),
        ]}});
        assert_eq!(
            answers(&node, ME),
            (1, Some("2026-10-03T00:00:00Z".to_string()))
        );
    }

    fn node(author: &str, timeline: Value) -> Value {
        json!({
            "state": "OPEN", "isDraft": false, "title": "t", "reviewDecision": null,
            "url": "u", "updatedAt": "2026-10-01T00:00:00Z", "headRefOid": "aaa",
            "author": {"login": author},
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]},
            "timelineItems": {"nodes": timeline},
        })
    }

    fn seen(author: &str) -> Pr {
        read_pr(KEY, &node(author, json!([])), None, ME).0
    }

    fn kinds(events: &[Event]) -> Vec<Kind> {
        events.iter().map(|e| e.kind).collect()
    }

    #[test]
    fn keys_come_from_links_then_paths_then_the_org() {
        let url = "https://github.com/acme/feed/pull/662";
        assert_eq!(key("feed", 662, Some(url), None).unwrap(), "acme/feed#662");
        assert_eq!(
            key("spy16/uplink", 21, None, None).unwrap(),
            "spy16/uplink#21"
        );
        assert_eq!(key("feed", 1, None, Some("acme")).unwrap(), "acme/feed#1");
        assert!(
            key("feed", 1, None, None).is_none(),
            "a bare ref needs an org"
        );
    }

    #[test]
    fn only_a_key_github_could_hold_is_one() {
        assert_eq!(parse("acme/feed#1", None).unwrap(), "acme/feed#1");
        assert_eq!(parse("feed#1", Some("acme")).unwrap(), "acme/feed#1");
        assert_eq!(
            parse("https://github.com/acme/feed/pull/7/files", None).unwrap(),
            "acme/feed#7"
        );
        assert!(parse("feed#1", None).is_none());
        assert!(parse("a/b/c#1", None).is_none());
        assert!(parse("acme/feed", None).is_none());
    }

    #[test]
    fn first_sight_stamps_and_says_nothing() {
        let (pr, events) = read_pr(KEY, &node(ME, json!([])), None, ME);
        assert!(events.is_empty());
        assert_eq!(pr.cursor, "2026-10-01T00:00:00Z");
    }

    #[test]
    fn feedback_on_your_pr_is_news_and_your_own_replies_are_not() {
        let old = seen(ME);
        let timeline = json!([
            {"__typename": "PullRequestReview", "state": "CHANGES_REQUESTED", "body": "no",
             "submittedAt": "2026-10-02T00:00:00Z", "author": {"__typename": "User", "login": "alex"},
             "comments": {"totalCount": 2}},
            {"__typename": "IssueComment", "createdAt": "2026-10-02T01:00:00Z",
             "author": {"__typename": "User", "login": ME}},
            {"__typename": "PullRequestReview", "state": "COMMENTED", "body": "",
             "submittedAt": "2026-10-02T02:00:00Z", "author": {"__typename": "User", "login": "bob"},
             "comments": {"totalCount": 3}},
            {"__typename": "PullRequestReview", "state": "PENDING", "body": "",
             "submittedAt": null, "author": {"__typename": "User", "login": "bob"},
             "comments": {"totalCount": 1}},
            {"__typename": "IssueComment", "createdAt": "2026-10-02T03:00:00Z",
             "author": {"__typename": "Bot", "login": "github-actions"}},
        ]);
        let (pr, events) = read_pr(KEY, &node(ME, timeline), Some(&old), ME);
        assert_eq!(kinds(&events), [Kind::ChangesRequested, Kind::Comments(3)]);
        assert_eq!(
            pr.cursor, "2026-10-02T03:00:00Z",
            "the cursor follows every item, ours too"
        );
    }

    #[test]
    fn the_cursor_is_exclusive() {
        let old = seen(ME);
        let timeline = json!([{"__typename": "IssueComment", "createdAt": old.cursor.clone(),
             "author": {"__typename": "User", "login": "alex"}}]);
        let (_, events) = read_pr(KEY, &node(ME, timeline), Some(&old), ME);
        assert!(events.is_empty());
    }

    #[test]
    fn failing_checks_are_reported_once_per_commit() {
        let old = seen(ME);
        let mut red = node(ME, json!([]));
        red["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"] = json!("FAILURE");
        let (pr, events) = read_pr(KEY, &red, Some(&old), ME);
        assert_eq!(kinds(&events), [Kind::ChecksFailing]);
        let (_, again) = read_pr(KEY, &red, Some(&pr), ME);
        assert!(again.is_empty(), "the same head failing again is not news");
    }

    #[test]
    fn someone_elses_pr_reports_endings_only() {
        let old = seen("alex");
        let mut pushed = node(
            "alex",
            json!([{"__typename": "IssueComment",
             "createdAt": "2026-10-03T00:00:00Z", "author": {"__typename": "User", "login": "bob"}}]),
        );
        pushed["headRefOid"] = json!("bbb");
        let (pr, events) = read_pr(KEY, &pushed, Some(&old), ME);
        assert!(events.is_empty());
        let mut merged = pushed.clone();
        merged["state"] = json!("MERGED");
        let (_, events) = read_pr(KEY, &merged, Some(&pr), ME);
        assert_eq!(kinds(&events), [Kind::Merged]);
    }

    #[test]
    fn an_issue_reports_others_comments_and_its_closing() {
        let issue = |state: &str, timeline: Value| {
            json!({"state": state, "title": "t", "url": "u", "updatedAt": "2026-10-01T00:00:00Z",
                   "timelineItems": {"nodes": timeline}})
        };
        let (old, events) = read_issue(KEY, &issue("OPEN", json!([])), None, ME);
        assert!(events.is_empty());
        let timeline = json!([
            {"createdAt": "2026-10-02T00:00:00Z", "author": {"__typename": "User", "login": "alex"}},
            {"createdAt": "2026-10-02T01:00:00Z", "author": {"__typename": "User", "login": ME}},
        ]);
        let (new, events) = read_issue(KEY, &issue("CLOSED", timeline), Some(&old), ME);
        assert_eq!(kinds(&events), [Kind::Comments(1), Kind::Closed]);
        assert_eq!(new.cursor, "2026-10-02T01:00:00Z");
    }

    #[test]
    fn another_version_or_account_is_a_fresh_start() {
        let cache = Cache {
            version: VERSION,
            viewer: ME.into(),
            ..Cache::default()
        };
        assert!(cache.baseline(ME).is_some());
        assert!(cache.baseline("someone").is_none());
        assert!(Cache::default().baseline(ME).is_none());
    }

    #[test]
    fn polling_spends_its_share_of_the_points_and_waits_out_a_low_balance() {
        let at = |cost, remaining| Cache {
            fetched_ms: 1_000_000,
            budget: Some(Budget {
                cost,
                remaining,
                limit: 5000,
                reset_ms: 9_000_000,
            }),
            ..Cache::default()
        };
        assert_eq!(Cache::default().next_ms(15), 15_000);
        // 1 point a poll fits a 15 s floor; 10 a poll needs 36 s.
        assert_eq!(at(1, 4000).next_ms(15), 1_015_000);
        assert_eq!(at(10, 4000).next_ms(15), 1_036_000);
        assert_eq!(at(1, 999).next_ms(15), 9_000_000);
    }

    #[test]
    fn a_lost_submit_counts_as_posted_only_when_github_holds_it() {
        let at = time::from_rfc3339("2026-12-07T10:00:00Z").unwrap();
        let review = |login: &str, commit: &str, state: &str, when: &str| json!({"user": {"login": login}, "commit_id": commit, "state": state, "submitted_at": when});
        let posted = review(ME, "aaa", "APPROVED", "2026-12-07T10:00:05Z");
        assert!(landed(&json!([posted]), ME, "aaa", "APPROVE", at));
        for other in [
            review("alex", "aaa", "APPROVED", "2026-12-07T10:00:05Z"),
            review(ME, "bbb", "APPROVED", "2026-12-07T10:00:05Z"),
            review(ME, "aaa", "COMMENTED", "2026-12-07T10:00:05Z"),
            review(ME, "aaa", "APPROVED", "2026-12-07T09:59:00Z"),
        ] {
            assert!(
                !landed(&json!([other]), ME, "aaa", "APPROVE", at),
                "{other}"
            );
        }
        let changes = review(ME, "aaa", "CHANGES_REQUESTED", "2026-12-07T10:00:05Z");
        assert!(landed(&json!([changes]), ME, "aaa", "REQUEST_CHANGES", at));
        assert!(!landed(&json!([]), ME, "aaa", "COMMENT", at));
    }
}
