//! Every timer uplink knows about, in one file.
//!
//! ```toml
//! # <root>/.uplink/schedules.toml
//! [[schedule]]
//! title = "Daily standup"
//! crontab = "30 9 * * 1-5"      # 5-field cron | @every 1h | @ts <RFC3339>
//! command = "uplink send control 'standup'"
//! enabled = true                # optional
//! unit = "control"              # optional; inert while that unit is gone
//! ```
//!
//! A reminder is an entry with `remind = true`: firing rings uplink's bell
//! with its title until you mark it done. Any other entry's effect is
//! whatever its command does: the standup and a PR poll are entries here too.
//!
//! **No daemon.** [`Workspace::tick`](crate::Workspace::tick) is one pass that
//! exits; the app calls it on a timer while open. `uplink sched` lists, adds,
//! removes and runs entries.
//!
//! Run state churns and is per-machine, so it lives beside the file in
//! `.uplink/schedules.state.json`, which the workspace gitignores. `fired_at` is
//! the one thing written back into the tracked file, because a one-shot that
//! fired here must not fire again on another clone.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::time;

// ===== constants =====

pub const FILE: &str = "schedules.toml";
pub const STATE: &str = "schedules.state.json";
/// Carries the due occurrence into a fired command, so what it runs can say
/// it is late.
pub const SCHEDULED_AT: &str = "UPLINK_SCHEDULED_AT";
/// A fire later than this after its due time counts as caught up, not on time.
pub const LATE_MS: i64 = 5 * 60 * 1000;

const MINUTE: i64 = 60_000;

// ===== public types =====

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Schedule {
    pub title: String,
    pub crontab: String,
    pub command: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Scopes the entry to a unit: the command runs from that unit's folder,
    /// and the entry is inert while the unit is closed or missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Stamped when a one-shot fires. Never set by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fired_at: Option<String>,
    /// Firing rings the bell with `title`; `command` is unused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remind: bool,
}

/// The parsed `crontab` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spec {
    /// Minute, hour, day, month, weekday — `*`, a number, a list, or a range.
    Cron(Cron),
    /// A fixed cadence measured from the last run.
    Every(i64),
    /// One shot at an instant.
    At(i64),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cron {
    pub minute: Field,
    pub hour: Field,
    pub day: Field,
    pub month: Field,
    pub weekday: Field,
}

/// One column of a cron expression.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Field {
    #[default]
    Any,
    Set(Vec<i64>),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunState {
    /// When the entry last ran — or, on first sight, when it was first seen.
    /// That stamp is what stops a long-lived cron replaying history.
    pub last_run: Option<i64>,
    pub ok: Option<bool>,
    /// Tail of the command's combined output.
    #[serde(default)]
    pub output: String,
    /// When a reminder rang, until you mark it done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rang: Option<i64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct File {
    #[serde(default, rename = "schedule")]
    pub schedules: Vec<Schedule>,
}

// ===== public API =====

impl Schedule {
    /// How an entry is addressed: its title, slugified.
    pub fn key(&self) -> String {
        crate::unit::slugify(&self.title)
    }

    pub fn spec(&self) -> Option<Spec> {
        Spec::parse(&self.crontab)
    }

    /// Whether this entry is due, given when it last ran.
    ///
    /// A recurring entry catches up **at most once**: it fires when the latest
    /// occurrence at or before now is newer than the last run, so a machine
    /// that was asleep for a week runs the job once rather than fifty times.
    /// On first sight it stamps without firing, for the same reason.
    pub fn due(&self, last: Option<i64>, now: i64) -> bool {
        if !self.enabled || self.fired_at.is_some() {
            return false;
        }
        match self.spec() {
            None => false,
            Some(Spec::At(t)) => t <= now,
            Some(Spec::Every(ms)) => match last {
                None => false,
                Some(l) => now - l >= ms,
            },
            Some(Spec::Cron(c)) => match (last, c.previous(now)) {
                (Some(l), Some(prev)) => prev > l,
                _ => false,
            },
        }
    }

    /// When this entry next runs, for the UI. `None` when it is disabled,
    /// already fired, or unparsable.
    pub fn next_run(&self, last: Option<i64>, now: i64) -> Option<i64> {
        if !self.enabled || self.fired_at.is_some() {
            return None;
        }
        match self.spec()? {
            Spec::At(t) => (t > now).then_some(t),
            Spec::Every(ms) => Some(last.map_or(now, |l| l + ms)),
            Spec::Cron(c) => c.next(now),
        }
    }
}

impl Spec {
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if let Some(rest) = raw.strip_prefix("@every") {
            return Some(Spec::Every(duration(rest.trim())?));
        }
        if let Some(rest) = raw.strip_prefix("@ts") {
            return Some(Spec::At(time::from_rfc3339(rest.trim())?));
        }
        let expanded = match raw {
            "@hourly" => "0 * * * *",
            "@daily" | "@midnight" => "0 0 * * *",
            "@weekly" => "0 0 * * 0",
            other => other,
        };
        Cron::parse(expanded).map(Spec::Cron)
    }
}

impl Cron {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut f = raw.split_whitespace();
        let mut next = |lo, hi| Field::parse(f.next()?, lo, hi);
        let c = Cron {
            minute: next(0, 59)?,
            hour: next(0, 23)?,
            day: next(1, 31)?,
            month: next(1, 12)?,
            weekday: next(0, 6)?,
        };
        f.next().is_none().then_some(c)
    }

    /// The latest occurrence at or before `now`, searched a minute at a time.
    /// A year is the cap: a pattern with no match in one is one that never
    /// runs, and saying so beats looping.
    pub fn previous(&self, now: i64) -> Option<i64> {
        let mut at = floor_minute(now);
        for _ in 0..(366 * 24 * 60) {
            if self.matches(at) {
                return Some(at);
            }
            at -= MINUTE;
        }
        None
    }

    pub fn next(&self, now: i64) -> Option<i64> {
        let mut at = floor_minute(now) + MINUTE;
        for _ in 0..(366 * 24 * 60) {
            if self.matches(at) {
                return Some(at);
            }
            at += MINUTE;
        }
        None
    }

    /// Local time, because a standup at 09:30 means 09:30 where you are.
    pub fn matches(&self, ms: i64) -> bool {
        let (y, mo, d, h, mi) = time::civil_local(ms);
        self.minute.has(mi)
            && self.hour.has(h)
            && self.month.has(mo)
            && self.day.has(d)
            && self.weekday.has(time::weekday_local(ms))
            && y > 1970
    }
}

impl Field {
    /// `*` · `5` · `1,15` · `1-5` · `*/15`, and any of those in a list.
    pub fn parse(raw: &str, lo: i64, hi: i64) -> Option<Self> {
        if raw == "*" {
            return Some(Field::Any);
        }
        let mut out = Vec::new();
        for part in raw.split(',') {
            let (body, step) = match part.split_once('/') {
                Some((b, s)) => (b, s.parse::<i64>().ok()?),
                None => (part, 1),
            };
            let (from, to) = match body {
                "*" => (lo, hi),
                b => match b.split_once('-') {
                    Some((a, z)) => (a.parse().ok()?, z.parse().ok()?),
                    None => {
                        let n: i64 = b.parse().ok()?;
                        (n, n)
                    }
                },
            };
            if from < lo || to > hi || from > to || step < 1 {
                return None;
            }
            out.extend((from..=to).step_by(step as usize));
        }
        (!out.is_empty()).then_some(Field::Set(out))
    }

    pub fn has(&self, v: i64) -> bool {
        match self {
            Field::Any => true,
            Field::Set(s) => s.contains(&v),
        }
    }
}

/// Appends the marker a caught-up run carries, so whoever reads the text
/// knows it was meant for earlier.
pub fn late_marker(text: &str, scheduled: i64, now: i64) -> String {
    if now - scheduled <= LATE_MS {
        return text.to_string();
    }
    format!("{text} (late — due {})", time::to_rfc3339(scheduled))
}

pub type States = BTreeMap<String, RunState>;

// ===== private =====

fn yes() -> bool {
    true
}

fn floor_minute(ms: i64) -> i64 {
    ms - ms.rem_euclid(MINUTE)
}

/// `1h` · `30m` · `2d` · `90s`, in milliseconds.
pub(crate) fn duration(s: &str) -> Option<i64> {
    let cut = s.find(|c: char| !c.is_ascii_digit())?;
    let (num, unit) = s.split_at(cut);
    let n: i64 = num.parse().ok()?;
    let ms = match unit.trim() {
        "s" | "sec" | "secs" => 1_000,
        "m" | "min" | "mins" => MINUTE,
        "h" | "hr" | "hrs" => 60 * MINUTE,
        "d" | "day" | "days" => 24 * 60 * MINUTE,
        "w" | "week" | "weeks" => 7 * 24 * 60 * MINUTE,
        _ => return None,
    };
    Some(n * ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> i64 {
        time::from_rfc3339(s).unwrap()
    }

    #[test]
    fn specs_parse_all_three_shapes() {
        assert_eq!(Spec::parse("@every 1h"), Some(Spec::Every(3_600_000)));
        assert!(matches!(
            Spec::parse("@ts 2026-09-23T09:00:00Z"),
            Some(Spec::At(_))
        ));
        assert!(matches!(Spec::parse("30 9 * * 1-5"), Some(Spec::Cron(_))));
        assert!(matches!(Spec::parse("@daily"), Some(Spec::Cron(_))));
        assert_eq!(Spec::parse("every monday-ish"), None);
        assert_eq!(Spec::parse("30 9 * *"), None, "five fields, not four");
    }

    #[test]
    fn fields_cover_the_shapes_people_write() {
        assert_eq!(Field::parse("*", 0, 59), Some(Field::Any));
        assert_eq!(Field::parse("5", 0, 59), Some(Field::Set(vec![5])));
        assert_eq!(Field::parse("1,15", 0, 59), Some(Field::Set(vec![1, 15])));
        assert_eq!(Field::parse("1-3", 0, 59), Some(Field::Set(vec![1, 2, 3])));
        assert_eq!(
            Field::parse("*/20", 0, 59),
            Some(Field::Set(vec![0, 20, 40]))
        );
        assert_eq!(Field::parse("60", 0, 59), None, "out of range");
    }

    #[test]
    fn a_recurring_entry_catches_up_once_and_never_replays() {
        let s = Schedule {
            title: "Standup".into(),
            crontab: "30 9 * * *".into(),
            command: "true".into(),
            enabled: true,
            unit: None,
            fired_at: None,
            remind: false,
        };
        let now = at("2026-09-21T10:00:00Z") + crate::time::local_offset();

        // First sight stamps without firing, so history is never replayed.
        assert!(!s.due(None, now));
        // Last run before this morning's occurrence → one fire.
        assert!(s.due(Some(now - 48 * 3_600_000), now));
        // Already ran after it → nothing.
        assert!(!s.due(Some(now - 60_000), now));
    }

    #[test]
    fn a_one_shot_fires_once() {
        let mut s = Schedule {
            title: "Remind me".into(),
            crontab: "@ts 2026-09-21T09:00:00Z".into(),
            command: "true".into(),
            enabled: true,
            unit: None,
            fired_at: None,
            remind: false,
        };
        assert!(s.due(None, at("2026-09-21T09:00:01Z")));
        assert!(!s.due(None, at("2026-09-20T09:00:00Z")), "not yet");

        s.fired_at = Some("2026-09-21T09:00:01Z".into());
        assert!(!s.due(None, at("2026-09-22T09:00:00Z")), "and never again");
    }

    #[test]
    fn disabled_is_disabled() {
        let s = Schedule {
            title: "Off".into(),
            crontab: "@every 1m".into(),
            command: "true".into(),
            enabled: false,
            unit: None,
            fired_at: None,
            remind: false,
        };
        assert!(!s.due(Some(0), i64::MAX / 2));
        assert_eq!(s.next_run(Some(0), 0), None);
    }
}
