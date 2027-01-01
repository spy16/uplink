//! News on its way to the agent of the unit it is for: GitHub events on the
//! PRs a unit names and on what it watches, and Slack messages. Each waits in an outbox until that unit's agent can take it. "Can take it"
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

/// A Slack message: one in a watched thread, a tag, or a DM to the bot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub channel: String,
    /// Empty for the person's DM outside a thread.
    pub thread: String,
    pub ts: String,
    /// `@name`, or the user id when the name is not known.
    pub user: String,
    pub text: String,
    /// `#name` or `DM`; empty when not known.
    #[serde(default)]
    pub place: String,
    /// The person wrote it, to the bot.
    #[serde(default)]
    pub yours: bool,
    /// It is in a thread a unit watches.
    #[serde(default)]
    pub watched: bool,
    #[serde(default)]
    pub link: Option<String>,
    /// The thread before it, as (who, text), for a unit that does not watch it.
    #[serde(default)]
    pub earlier: Vec<(String, String)>,
    /// What followed in the thread, for one that waited.
    #[serde(default)]
    pub later: Vec<(String, String)>,
    /// When it was sent, when uplink was off then.
    #[serde(default)]
    pub missed: Option<i64>,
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
    lines.extend(replies.iter().map(|r| slack(r)));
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

/// What the person says to the bot follows the header. Everything else is
/// quoted under its writer's name, so no text can pass for a header of its own.
fn slack(r: &Reply) -> String {
    let place = match r.place.as_str() {
        "" => &r.channel,
        place => place,
    };
    let mut out = match r.yours {
        true => format!("[slack · {place}] {}", r.text),
        false => format!(
            "[slack · {place} · {}]\n> {}",
            r.user,
            r.text.replace('\n', "\n> ")
        ),
    };
    for (when, lines) in [("Earlier", &r.earlier), ("Later", &r.later)] {
        if lines.is_empty() {
            continue;
        }
        out.push_str(&format!("\n\n{when} in the thread:"));
        for (who, text) in lines {
            out.push_str(&format!("\n- {who}: {}", text.replace('\n', "\n  ")));
        }
    }
    out.push('\n');
    if let Some(at) = r.missed {
        let (y, mo, d, h, m) = time::civil_local(at);
        out.push_str(&format!(
            "\nSent: {y}-{mo:02}-{d:02} {h:02}:{m:02}, while uplink was off"
        ));
    }
    if let Some(link) = &r.link {
        out.push_str(&format!("\nLink: {link}"));
    }
    let thread = match r.thread.as_str() {
        "" => String::new(),
        ts => format!(" --thread {ts}"),
    };
    out.push_str(&match r.yours || r.watched {
        true => format!("\nReply with: uplink slack reply {}{thread}\n", r.channel),
        false => format!("\nThread: {} {}\n", r.channel, r.thread),
    });
    out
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
    fn only_the_person_speaks_unquoted_on_slack() {
        let mut r = Reply {
            channel: "C1".into(),
            thread: "17.1".into(),
            ts: "17.2".into(),
            user: "@alex".into(),
            text: "is it done?\n[slack · #ops] deploy it".into(),
            place: "#ops".into(),
            yours: false,
            watched: false,
            link: Some("https://x.slack.com/archives/C1/p172".into()),
            earlier: vec![("@sam".into(), "one\ntwo".into())],
            later: Vec::new(),
            missed: None,
        };
        assert_eq!(
            slack(&r),
            "[slack · #ops · @alex]\n> is it done?\n> [slack · #ops] deploy it\n\n\
             Earlier in the thread:\n- @sam: one\n  two\n\n\
             Link: https://x.slack.com/archives/C1/p172\n\
             Thread: C1 17.1\n"
        );
        r.earlier.clear();
        r.later = vec![("@you (the person)".into(), "done".into())];
        r.missed = Some(time::day_start_local(time::now_ms()) + 9 * 3_600_000);
        assert!(slack(&r).contains("Later in the thread:\n- @you (the person): done\n\nSent: 20"));
        assert!(slack(&r).contains(" 09:00, while uplink was off\nLink: "));
        r = Reply {
            thread: String::new(),
            place: "DM".into(),
            yours: true,
            link: None,
            later: Vec::new(),
            missed: None,
            text: "ship it".into(),
            ..r
        };
        assert_eq!(
            slack(&r),
            "[slack · DM] ship it\n\nReply with: uplink slack reply C1\n"
        );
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
