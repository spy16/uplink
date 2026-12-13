//! What a unit's agent asked to hear about: a PR, an issue, a CI run or a
//! Slack thread. The GitHub poll and the Slack connection publish what
//! happens on them; whatever happens on a watch reaches its unit's agent.
//!
//! The PRs a unit names under `## PRs` are watched without asking; these are
//! the rest. A watch on something that finishes — merged, closed, a run done —
//! ends with the news that it finished.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::github::{self, Key};
use crate::{Error, Result, store, time};

// ===== constants =====

/// Machine-local: a watch is about a session on this machine.
pub const FILE: &str = "watches.state.json";

// ===== public types =====

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum Subject {
    Pr {
        key: Key,
    },
    Issue {
        key: Key,
    },
    /// A GitHub Actions run: `owner/repo/actions/runs/<id>`.
    Run {
        key: Key,
    },
    /// A Slack thread, by its channel and its first message's `ts`.
    Slack {
        channel: String,
        thread: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    pub subject: Subject,
    pub unit: String,
    pub since_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Watches(pub Vec<Watch>);

// ===== public API =====

impl Subject {
    /// `kind` (`pr`, `issue`, `run`, `slack`) and what names it: a PR or issue
    /// as `owner/repo#n`, a link, or `repo#n` under `org`; a run as its link
    /// or `owner/repo <id>`; a thread as `<channel> <ts>`.
    pub fn parse(kind: &str, args: &[String], org: Option<&str>) -> Result<Self> {
        let invalid = |what: &str| Error::Invalid {
            what: what.into(),
            value: args.join(" "),
        };
        let one = args.first().map(String::as_str).unwrap_or_default();
        Ok(match kind {
            "pr" => Self::Pr {
                key: github::parse(one, org).ok_or_else(|| invalid("a PR"))?,
            },
            "issue" => Self::Issue {
                key: github::parse(&one.replace("/issues/", "/pull/"), org)
                    .ok_or_else(|| invalid("an issue"))?,
            },
            "run" => Self::Run {
                key: github::run_key(one, args.get(1).map(String::as_str))
                    .ok_or_else(|| invalid("a run: its link, or owner/repo and its id"))?,
            },
            "slack" => match args {
                [channel, thread] => Self::Slack {
                    channel: channel.clone(),
                    thread: thread.clone(),
                },
                _ => return Err(invalid("a thread: its channel and ts")),
            },
            _ => return Err(invalid("pr, issue, run or slack")),
        })
    }

    /// What it is about on GitHub, if it is there.
    pub fn github(&self) -> Option<&Key> {
        match self {
            Self::Pr { key } | Self::Issue { key } | Self::Run { key } => Some(key),
            Self::Slack { .. } => None,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Pr { key } => format!("pr {key}"),
            Self::Issue { key } => format!("issue {key}"),
            Self::Run { key } => format!("run {key}"),
            Self::Slack { channel, thread } => format!("slack {channel} {thread}"),
        }
    }
}

impl Watches {
    pub fn read(path: &Path) -> Self {
        store::read(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        let body = serde_json::to_string_pretty(self).map_err(|e| Error::Invalid {
            what: "watches".into(),
            value: e.to_string(),
        })?;
        store::write(path, &body)
    }

    /// Adds `subject` for `unit`; false when it was watched already.
    pub fn add(&mut self, subject: Subject, unit: &str) -> bool {
        if self
            .0
            .iter()
            .any(|w| w.subject == subject && w.unit == unit)
        {
            return false;
        }
        self.0.push(Watch {
            subject,
            unit: unit.to_string(),
            since_ms: time::now_ms(),
        });
        true
    }

    /// Removes `subject` for `unit`, or for every unit when `unit` is None.
    pub fn remove(&mut self, subject: &Subject, unit: Option<&str>) -> bool {
        let before = self.0.len();
        self.0
            .retain(|w| !(w.subject == *subject && unit.is_none_or(|u| u == w.unit)));
        self.0.len() != before
    }

    /// The units watching `subject`.
    pub fn units(&self, subject: impl Fn(&Subject) -> bool) -> Vec<String> {
        let mut out: Vec<String> = self
            .0
            .iter()
            .filter(|w| subject(&w.subject))
            .map(|w| w.unit.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn subjects_read_as_typed() {
        let run = Subject::parse(
            "run",
            &args(&["https://github.com/acme/web/actions/runs/42/job/7"]),
            None,
        )
        .unwrap();
        assert_eq!(
            run,
            Subject::Run {
                key: "acme/web/actions/runs/42".into()
            }
        );
        let run = Subject::parse("run", &args(&["acme/web", "42"]), None).unwrap();
        assert_eq!(run.github().unwrap(), "acme/web/actions/runs/42");
        let issue = Subject::parse(
            "issue",
            &args(&["https://github.com/acme/web/issues/9"]),
            None,
        )
        .unwrap();
        assert_eq!(
            issue,
            Subject::Issue {
                key: "acme/web#9".into()
            }
        );
        assert!(Subject::parse("slack", &args(&["C1"]), None).is_err());
    }
}
