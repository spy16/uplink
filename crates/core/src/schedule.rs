//! When something repeats: five-field cron, or `@every 1h`.
//!
//! The todo plugin keeps the timers and runs what is due; this only says when.

use crate::time;

// ===== constants =====

/// A fire later than this after its due time counts as caught up, not on time.
pub const LATE_MS: i64 = 5 * 60 * 1000;

const MINUTE: i64 = 60_000;

// ===== public types =====

/// When something is due.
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

// ===== public API =====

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

    /// The first time after `now`, searched a minute at a time. A pattern with
    /// none in a year never comes.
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

// ===== private =====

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
}
