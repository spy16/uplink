//! News on its way to the agent of the unit it is for: GitHub events on the
//! PRs a unit names and on what it watches, and replies in the Slack threads
//! it watches. Each waits in an outbox until that unit's agent can take it. "Can take it"
//! is strict, because delivery is typing into a terminal: a live session
//! receives only while it sits at its prompt — never mid-turn, and never on a
//! permission dialog, where Enter would answer the dialog. A session that is
//! down is started with the events as its opening prompt, but only when they
//! ask for work; news alone waits for the next time it is up.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::github::{Event, Kind};
use crate::{Error, Result, store, time};

// ===== constants =====

/// Machine-local, beside the PR cache it is derived from.
pub const FILE: &str = "feedback.state.json";

// ===== public types =====

/// Undelivered news, by unit slug, oldest first.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Outbox(pub BTreeMap<String, Vec<News>>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum News {
    Github(Event),
    Slack(Reply),
}

/// A message in a watched Slack thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub channel: String,
    pub thread: String,
    pub ts: String,
    /// `@name`, or the user id when the name is not known.
    pub user: String,
    pub text: String,
}

// ===== public API =====

impl Outbox {
    pub fn read(path: &Path) -> Self {
        store::read(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        let body = serde_json::to_string_pretty(self).map_err(|e| Error::Invalid {
            what: "feedback outbox".into(),
            value: e.to_string(),
        })?;
        store::write(path, &body)
    }

    pub fn push(&mut self, slug: &str, news: News) {
        let list = self.0.entry(slug.to_string()).or_default();
        if !list.contains(&news) {
            list.push(news);
        }
    }
}

impl News {
    /// Whether it asks the agent to act, so a stopped one is started for it.
    pub fn actionable(&self) -> bool {
        match self {
            Self::Github(e) => e.kind.actionable(),
            Self::Slack(_) => true,
        }
    }

    /// Whether the agent has this already: it ticked a task naming the PR at
    /// `ticked`, after the PR merged.
    pub fn known(&self, ticked: Option<i64>, merged: Option<&str>) -> bool {
        let Self::Github(e) = self else { return false };
        matches!(e.kind, Kind::Merged | Kind::Approved)
            && ticked
                .zip(merged.and_then(time::from_rfc3339))
                .is_some_and(|(ticked, merged)| ticked >= merged)
    }
}

/// What the agent is told: one line per PR, issue or run, what happened in
/// GitHub's order with endings last; one per Slack message with how to
/// answer; and the skills that say what to do about them.
pub fn compose(news: &[News], github_skill: &str, slack_skill: &str) -> String {
    let events: Vec<Event> = news
        .iter()
        .filter_map(|n| match n {
            News::Github(e) => Some(e.clone()),
            News::Slack(_) => None,
        })
        .collect();
    let replies: Vec<&Reply> = news
        .iter()
        .filter_map(|n| match n {
            News::Slack(r) => Some(r),
            News::Github(_) => None,
        })
        .collect();
    let mut lines = github(&events, github_skill);
    lines.extend(replies.iter().map(|r| {
        format!(
            "[slack · {} · thread {}] {}: {}\n(answer: uplink slack reply {} --thread {})",
            r.channel, r.thread, r.user, r.text, r.channel, r.thread
        )
    }));
    if !replies.is_empty() {
        lines.push(format!("Follow the {slack_skill} skill."));
    }
    lines.join("\n")
}

// ===== private =====

fn github(events: &[Event], skill: &str) -> Vec<String> {
    if events.is_empty() {
        return Vec::new();
    }
    let mut by_key: BTreeMap<&str, Vec<&Event>> = BTreeMap::new();
    for e in events {
        by_key.entry(e.key.as_str()).or_default().push(e);
    }
    let mut lines: Vec<String> = by_key
        .into_iter()
        .map(|(key, mut evs)| {
            evs.sort_by_key(|e| e.kind.ends());
            let what: Vec<String> = summarise(&evs);
            format!("[github · {key}] {}", what.join(" · "))
        })
        .collect();
    lines.push(format!("Follow the {skill} skill."));
    lines
}

/// Comments fold into one count with every commenter named; everything else
/// is one phrase each.
fn summarise(events: &[&Event]) -> Vec<String> {
    let mut out = Vec::new();
    let mut comments = 0;
    let mut commenters: Vec<&str> = Vec::new();
    for e in events {
        let by = e.by.as_deref().unwrap_or("someone");
        let phrase = match e.kind {
            Kind::Comments(n) => {
                comments += n;
                if !commenters.contains(&by) {
                    commenters.push(by);
                }
                continue;
            }
            Kind::ChangesRequested => format!("changes requested by {by}"),
            Kind::Reviewed => format!("reviewed by {by}"),
            Kind::Approved => format!("approved by {by}"),
            Kind::ChecksFailing => "checks failing".into(),
            Kind::Merged => "merged".into(),
            Kind::Closed => "closed".into(),
            Kind::RunFailed => "run failed".into(),
            Kind::RunPassed => "run passed".into(),
        };
        if !out.contains(&phrase) {
            out.push(phrase);
        }
    }
    if comments > 0 {
        let noun = if comments == 1 { "comment" } else { "comments" };
        out.insert(
            0,
            format!("{comments} new {noun} by {}", commenters.join(", ")),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(key: &str, kind: Kind, by: Option<&str>) -> Event {
        Event {
            key: key.into(),
            kind,
            by: by.map(str::to_string),
        }
    }

    #[test]
    fn a_merge_is_known_once_its_task_is_ticked_after_it() {
        let at = "2026-12-24T18:49:03Z";
        let ms = time::from_rfc3339(at).unwrap();
        let merged = News::Github(ev("a/b#1", Kind::Merged, None));
        assert!(merged.known(Some(ms + 16_000), Some(at)));
        assert!(!merged.known(Some(ms - 1_000), Some(at)));
        assert!(!merged.known(None, Some(at)));
        assert!(!merged.known(Some(ms), None));
        let comment = News::Github(ev("a/b#1", Kind::Comments(1), Some("alex")));
        assert!(!comment.known(Some(ms + 16_000), Some(at)));
    }

    #[test]
    fn one_line_per_pr_with_endings_last() {
        let text = compose(
            &[
                ev("a/b#1", Kind::Merged, None),
                ev("a/b#1", Kind::Comments(2), Some("alex")),
                ev("a/b#1", Kind::Comments(1), Some("bob")),
                ev("a/b#2", Kind::ChecksFailing, None),
                ev("a/b#1", Kind::ChangesRequested, Some("alex")),
            ]
            .map(News::Github),
            "uplink-pr-feedback",
            "uplink-slack",
        );
        assert_eq!(
            text,
            "[github · a/b#1] 3 new comments by alex, bob · changes requested by alex · merged\n\
             [github · a/b#2] checks failing\n\
             Follow the uplink-pr-feedback skill."
        );
    }
}
