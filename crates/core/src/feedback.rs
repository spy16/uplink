//! PR events on their way to the agent whose unit names the PR.
//!
//! A refresh turns GitHub's timeline into [`Event`]s; each goes to one unit
//! and waits in an outbox until that unit's agent can take it. "Can take it"
//! is strict, because delivery is typing into a terminal: a live session
//! receives only while it sits at its prompt — never mid-turn, and never on a
//! permission dialog, where Enter would answer the dialog. A session that is
//! down is started with the events as its opening prompt, but only when they
//! ask for work; news alone waits for the next time it is up.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::github::{Event, Kind};
use crate::{Error, Result, store};

// ===== constants =====

/// Machine-local, beside the PR cache it is derived from.
pub const FILE: &str = "feedback.state.json";

// ===== public types =====

/// Undelivered events, by unit slug, oldest first.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Outbox(pub BTreeMap<String, Vec<Event>>);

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

    pub fn push(&mut self, slug: &str, event: Event) {
        self.0.entry(slug.to_string()).or_default().push(event);
    }
}

/// What the agent is told: one line per PR, what happened in GitHub's order
/// with endings last, and the skill that says what to do about it.
pub fn compose(events: &[Event], skill: &str) -> String {
    let mut by_pr: BTreeMap<&str, Vec<&Event>> = BTreeMap::new();
    for e in events {
        by_pr.entry(e.key.as_str()).or_default().push(e);
    }
    let mut lines: Vec<String> = by_pr
        .into_iter()
        .map(|(key, mut evs)| {
            evs.sort_by_key(|e| matches!(e.kind, Kind::Merged | Kind::Closed));
            let what: Vec<String> = summarise(&evs);
            format!("[github · {key}] {}", what.join(" · "))
        })
        .collect();
    lines.push(format!("Follow the {skill} skill."));
    lines.join("\n")
}

// ===== private =====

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
            Kind::Pushed => format!("new commits by {by}"),
            Kind::Requested if e.by.is_none() => "review requested".into(),
            Kind::Requested => format!("review requested by {by}"),
            Kind::Merged => "merged".into(),
            Kind::Closed => "closed without merging".into(),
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
    fn one_line_per_pr_with_endings_last() {
        let text = compose(
            &[
                ev("a/b#1", Kind::Merged, None),
                ev("a/b#1", Kind::Comments(2), Some("alex")),
                ev("a/b#1", Kind::Comments(1), Some("bob")),
                ev("a/b#2", Kind::ChecksFailing, None),
                ev("a/b#1", Kind::ChangesRequested, Some("alex")),
            ],
            "uplink-pr-feedback",
        );
        assert_eq!(
            text,
            "[github · a/b#1] 3 new comments by alex, bob · changes requested by alex · merged\n\
             [github · a/b#2] checks failing\n\
             Follow the uplink-pr-feedback skill."
        );
    }
}
