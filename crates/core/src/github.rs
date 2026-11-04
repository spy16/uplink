//! What GitHub says about the PRs units point at, and what changed on them.
//!
//! A unit names its PRs in its README; whether one is open, merged, green or
//! waiting on review is GitHub's to say. This asks — through `gh`, so as
//! whoever is logged in — and keeps the answer in a machine-local cache,
//! since the state is fetched rather than written and has no business in the
//! file.
//!
//! One GraphQL call covers every PR in the workspace. Each PR keeps a cursor — the newest GitHub timestamp seen on
//! it — and the next call asks only for the timeline after it, which is both
//! what keeps the call cheap and what turns a refresh into [`Event`]s.
//!
//! "You" is the logged-in `gh` account. The agents post as that account too,
//! so a review or comment by anyone else is feedback, and one by you is the
//! agent's own reply.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};

use crate::spawn::{self, Env};

use crate::{Error, Result, store, time};

// ===== constants =====

/// The least time between two polls when config does not say; the
/// rate-limit budget can only widen it.
pub const DEFAULT_POLL_SECS: u64 = 15;
/// The share of the hourly GraphQL points polling may spend: review sessions'
/// `gh` calls and your own share the same account.
const POLL_SHARE: f64 = 0.2;
/// Under this share of the points left, polling waits for the reset.
const RESERVE: f64 = 0.2;
/// Bumped when the cache's shape changes: a cache from another version is
/// read as nothing seen yet, so an upgrade cannot replay old activity.
const VERSION: u32 = 4;
/// Timeline items per PR per refresh. More than this between two polls is
/// summarised from what fits.
const TIMELINE: u32 = 50;
/// Review threads read per PR; a PR with more counts only these.
const THREADS: u32 = 100;

// ===== public types =====

/// A PR, spelled so GitHub can find it: `owner/repo#number`.
pub type Key = String;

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
    #[serde(default)]
    pub additions: u32,
    #[serde(default)]
    pub deletions: u32,
    /// Review threads not yet resolved.
    #[serde(default)]
    pub unresolved: u32,
    /// Your latest submitted review.
    #[serde(default)]
    pub mine: Option<Mine>,
}

/// A review you submitted: its state and the commit it was made at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mine {
    /// `APPROVED` · `CHANGES_REQUESTED` · `COMMENTED` · `DISMISSED`.
    pub state: String,
    pub commit: String,
}

/// A line comment in a submitted review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineComment {
    pub path: String,
    /// In the new file.
    pub line: u32,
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
    /// GitHub's GraphQL rate limit, as the fetch left it.
    #[serde(default)]
    pub budget: Option<Budget>,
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
}

// ===== public API =====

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
            Kind::ChangesRequested | Kind::Reviewed | Kind::Comments(_) | Kind::ChecksFailing
        )
    }
}

/// Asks GitHub about every key in one call. Returns the new cache and what changed against `previous`. Keys
/// GitHub does not know are left out rather than failing the rest.
pub fn fetch(keys: &[Key], previous: &Cache, env: &Env) -> Result<(Cache, Vec<Event>)> {
    if keys.is_empty() {
        let empty = Cache {
            version: VERSION,
            fetched_ms: time::now_ms(),
            viewer: previous.viewer.clone(),
            prs: BTreeMap::new(),
            budget: previous.budget,
        };
        return Ok((empty, Vec::new()));
    }
    let viewer = login(env)?;
    let base = previous.baseline(&viewer);
    let body = graphql(&query(keys, base, &viewer), env)?;
    // GitHub answers a rejected query, a rate limit or a bad token with only
    // `errors`. Taking that as "no PRs" would forget every cursor.
    if body["data"].is_null() {
        return Err(Error::Invalid {
            what: "gh api graphql".into(),
            value: body["errors"][0]["message"]
                .as_str()
                .unwrap_or("no data")
                .into(),
        });
    }

    let limit = &body["data"]["rateLimit"];
    let mut next = Cache {
        version: VERSION,
        fetched_ms: time::now_ms(),
        viewer: viewer.clone(),
        prs: BTreeMap::new(),
        budget: Some(Budget {
            cost: limit["cost"].as_u64().unwrap_or(0) as u32,
            remaining: limit["remaining"].as_u64().unwrap_or(0) as u32,
            limit: limit["limit"].as_u64().unwrap_or(0) as u32,
            reset_ms: limit["resetAt"]
                .as_str()
                .and_then(time::from_rfc3339)
                .unwrap_or(0),
        }),
    };
    let mut events = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        let node = &body["data"][format!("p{i}")]["pullRequest"];
        if node.is_null() {
            continue;
        }
        let old = base.and_then(|b| b.prs.get(k));
        let (pr, mut found) = read_pr(k, node, old, &viewer);
        events.append(&mut found);
        next.prs.insert(k.clone(), pr);
    }
    Ok((next, events))
}

/// Submits a review on `key` as the logged-in account, pinned to `head`:
/// `event` is `APPROVE`, `REQUEST_CHANGES` or `COMMENT`, with `body` and
/// `comments` on lines.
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
    let comments: Vec<serde_json::Value> = comments
        .iter()
        .map(|c| serde_json::json!({"path": c.path, "line": c.line, "side": "RIGHT", "body": c.body}))
        .collect();
    let review = serde_json::json!({
        "commit_id": head,
        "event": event,
        "body": body,
        "comments": comments,
    });
    let mut child = spawn::command("gh", env)
        .args(["api", "-X", "POST", "--input", "-"])
        .arg(format!("repos/{owner}/{name}/pulls/{number}/reviews"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Invalid {
            what: "gh".into(),
            value: e.to_string(),
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(review.to_string().as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| Error::Invalid {
        what: "gh".into(),
        value: e.to_string(),
    })?;
    if !out.status.success() {
        // gh says only the status on stderr; GitHub's reason is in the body.
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        let reasons: Vec<&str> = body["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e.as_str().or(e["message"].as_str()))
            .collect();
        let value = match (body["message"].as_str(), reasons.is_empty()) {
            (Some(m), true) => m.to_string(),
            (Some(m), false) => format!("{m}: {}", reasons.join("; ")),
            (None, _) => String::from_utf8_lossy(&out.stderr).trim().to_string(),
        };
        return Err(Error::Invalid {
            what: "gh api reviews".into(),
            value,
        });
    }
    Ok(())
}

// ===== private =====

fn login(env: &Env) -> Result<String> {
    let out = spawn::command("gh", env)
        .args(["api", "user", "--jq", ".login"])
        .output()
        .map_err(|e| Error::Invalid {
            what: "gh".into(),
            value: e.to_string(),
        })?;
    let login = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || login.is_empty() {
        return Err(Error::Invalid {
            what: "gh api user".into(),
            value: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(login)
}

fn graphql(query: &str, env: &Env) -> Result<serde_json::Value> {
    let out = spawn::command("gh", env)
        .args(["api", "graphql", "-f", &format!("query={query}")])
        .output()
        .map_err(|e| Error::Invalid {
            what: "gh".into(),
            value: e.to_string(),
        })?;
    // A missing PR makes GitHub report an error *and* return the rest, so the
    // body is read whatever the exit status says.
    serde_json::from_slice(&out.stdout).map_err(|_| Error::Invalid {
        what: "gh api graphql".into(),
        value: String::from_utf8_lossy(&out.stderr).trim().to_string(),
    })
}

fn query(keys: &[Key], base: Option<&Cache>, viewer: &str) -> String {
    let mut q = String::from("query {");
    for (i, k) in keys.iter().enumerate() {
        let Some((owner, name, number)) = split(k) else {
            continue;
        };
        // A PR seen before asks for its timeline since then; one never seen
        // only stamps, so the first refresh after adding it says nothing.
        let timeline = match base.and_then(|b| b.prs.get(k)).map(|p| p.cursor.as_str()) {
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
             {{ state isDraft title reviewDecision url updatedAt headRefOid additions deletions \
             author {{ login }} reviewThreads(first: {THREADS}) {{ nodes {{ isResolved }} }} \
             mine: reviews(last: 1, author: {viewer:?}, states: [APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED]) \
             {{ nodes {{ state commit {{ oid }} }} }} \
             commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{ state }} }} }} }}{timeline} }} }}"
        ));
    }
    q.push_str(" rateLimit { cost remaining limit resetAt } }");
    q
}

/// One PR from the response, and the events its timeline and state changes
/// amount to against what was cached for it.
fn read_pr(
    key: &str,
    node: &serde_json::Value,
    old: Option<&Pr>,
    viewer: &str,
) -> (Pr, Vec<Event>) {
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
        additions: node["additions"].as_u64().unwrap_or_default() as u32,
        deletions: node["deletions"].as_u64().unwrap_or_default() as u32,
        unresolved: node["reviewThreads"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["isResolved"].as_bool() == Some(false))
            .count() as u32,
        mine: node["mine"]["nodes"][0]["state"]
            .as_str()
            .map(|state| Mine {
                state: state.into(),
                commit: str_of(&node["mine"]["nodes"][0]["commit"]["oid"]),
            }),
    };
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

fn str_of(v: &serde_json::Value) -> String {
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
fn split(key: &str) -> Option<(&str, &str, u32)> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ME: &str = "spy16x";
    const KEY: &str = "acme/feed#1";

    fn node(author: &str, timeline: serde_json::Value) -> serde_json::Value {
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
        assert_eq!(
            key("feed", 662, Some(url), None).unwrap(),
            "acme/feed#662"
        );
        assert_eq!(
            key("spy16x/uplink", 21, None, None).unwrap(),
            "spy16x/uplink#21"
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
}
