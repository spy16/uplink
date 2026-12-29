//! Human time, for a deferral's `when`.
//!
//! `2d` · `3h` · `30m` · `1w` · `monday` · `tomorrow` · `tomorrow 9am` ·
//! `9am` · `16:00` · an RFC 3339 instant. A leading `+` is tolerated for
//! muscle memory. `indef`, `not sure` and the like mean no date.
//!
//! Durations need no calendar, so they are plain arithmetic. Anything naming
//! a time of day does, and the local offset comes from `date +%z` — one exec
//! in a command that is already going to write a file, and the alternative is
//! a timezone dependency for this one question.

use crate::time;

// ===== constants =====

const DAY: i64 = 86_400_000;
/// What a deferral without a date is said as.
const INDEFINITE: &[&str] = &[
    "manual",
    "indefinitely",
    "indefinite",
    "indef",
    "someday",
    "not sure",
    "unsure",
    "no idea",
];
/// The most words a `when` runs to: `tomorrow 9:30 am`.
const MOST_WORDS: usize = 3;
const WEEKDAYS: &[&str] = &[
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];

// ===== public API =====

/// `None` means indefinitely — `manual`, or nothing at all. `Err` is a string
/// uplink could not place, which is never treated as a guess.
pub fn parse(raw: &str, now: i64) -> Result<Option<i64>, String> {
    let s = raw.trim().trim_start_matches('+').trim().to_lowercase();
    if s.is_empty() || INDEFINITE.contains(&s.as_str()) {
        return Ok(None);
    }
    if let Some(ms) = time::from_rfc3339(&s) {
        return Ok(Some(ms));
    }
    if let Some(ms) = duration(&s) {
        return Ok(Some(now + ms));
    }

    let (word, rest) = s.split_once(' ').unwrap_or((s.as_str(), ""));
    let clock = time_of_day(rest.trim());
    if !rest.trim().is_empty() && clock.is_none() {
        return Err(format!("cannot place {raw:?}"));
    }
    let midnight = |days: i64| start_of_day(now) + days * DAY;

    let at = match word {
        "today" => midnight(0) + clock.unwrap_or(9 * 3_600_000),
        "tomorrow" => midnight(1) + clock.unwrap_or(9 * 3_600_000),
        w if WEEKDAYS.contains(&w) => {
            let target = WEEKDAYS.iter().position(|d| *d == w).unwrap() as i64;
            // The next one, never today — "monday" said on a Monday means the
            // Monday you are not already in.
            let ahead = (target - weekday(now) + 7 - 1).rem_euclid(7) + 1;
            midnight(ahead) + clock.unwrap_or(9 * 3_600_000)
        }
        _ => {
            let t = time_of_day(&s).ok_or_else(|| format!("cannot place {raw:?}"))?;
            let today = midnight(0) + t;
            // A time already past rolls to tomorrow rather than into history.
            if today > now { today } else { today + DAY }
        }
    };
    Ok(Some(at))
}

/// Splits `when, then why` — `2d after the release`, `not sure waiting on
/// infra` — at the longest run of leading words [`parse`] places. Without
/// one, the first word is the `when`, for [`parse`] to say what is wrong.
pub fn split(answer: &str, now: i64) -> (String, String) {
    let words: Vec<&str> = answer.split_whitespace().collect();
    let n = (1..=MOST_WORDS.min(words.len()))
        .rev()
        .find(|&n| parse(&words[..n].join(" "), now).is_ok())
        .unwrap_or(1.min(words.len()));
    (words[..n].join(" "), words[n..].join(" "))
}

/// `9am` · `9:30pm` · `16:00`, as milliseconds into a local day.
pub fn time_of_day(s: &str) -> Option<i64> {
    if s.is_empty() {
        return None;
    }
    let (body, shift) = match () {
        _ if s.ends_with("am") => (s.trim_end_matches("am"), 0),
        _ if s.ends_with("pm") => (s.trim_end_matches("pm"), 12),
        _ => (s, -1),
    };
    let body = body.trim();
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?),
        None => (body.parse::<i64>().ok()?, 0),
    };
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) {
        return None;
    }
    let h = match shift {
        // 12am is midnight, 12pm is noon; every other pm hour adds twelve.
        0 if h == 12 => 0,
        12 if h < 12 => h + 12,
        _ => h,
    };
    Some(h * 3_600_000 + m * 60_000)
}

// ===== private =====

/// `2d` · `3h` · `30m` · `90s` · `1w`.
fn duration(s: &str) -> Option<i64> {
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit())?);
    let n: i64 = num.parse().ok()?;
    let ms = match unit.trim() {
        "m" | "min" | "mins" => 60_000,
        "h" | "hr" | "hrs" => 3_600_000,
        "d" | "day" | "days" => DAY,
        "w" | "week" | "weeks" => 7 * DAY,
        "s" | "sec" | "secs" => 1_000,
        _ => return None,
    };
    Some(n * ms)
}

fn offset_ms() -> i64 {
    time::local_offset()
}

/// Local midnight of the day `now` falls in.
fn start_of_day(now: i64) -> i64 {
    let local = now + offset_ms();
    local - local.rem_euclid(DAY) - offset_ms()
}

/// 0 = Sunday, matching [`WEEKDAYS`].
fn weekday(now: i64) -> i64 {
    // 1970-01-01 was a Thursday.
    ((now + offset_ms()).div_euclid(DAY) + 4).rem_euclid(7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_need_no_calendar() {
        let now = 1_700_000_000_000;
        assert_eq!(parse("2d", now), Ok(Some(now + 2 * DAY)));
        assert_eq!(parse("+3h", now), Ok(Some(now + 3 * 3_600_000)));
        assert_eq!(parse("30m", now), Ok(Some(now + 30 * 60_000)));
        assert_eq!(parse("1w", now), Ok(Some(now + 7 * DAY)));
    }

    #[test]
    fn indefinite_is_not_a_failure() {
        assert_eq!(parse("manual", 0), Ok(None));
        assert_eq!(parse("  ", 0), Ok(None));
        assert!(parse("next thursdayish", 0).is_err());
    }

    #[test]
    fn the_when_is_the_longest_time_the_answer_starts_with() {
        let now = 1_700_000_000_000;
        let split = |a: &str| split(a, now);
        assert_eq!(
            split("2d after the release"),
            ("2d".into(), "after the release".into())
        );
        assert_eq!(
            split("not sure waiting on infra"),
            ("not sure".into(), "waiting on infra".into())
        );
        assert_eq!(
            split("tomorrow 9am fix the redirect"),
            ("tomorrow 9am".into(), "fix the redirect".into())
        );
        assert_eq!(split("soonish maybe"), ("soonish".into(), "maybe".into()));
        assert_eq!(split(""), (String::new(), String::new()));
        assert!(
            parse("monday after standup", now).is_err(),
            "trailing words are not a time"
        );
    }

    #[test]
    fn a_time_already_past_rolls_forward() {
        let now = start_of_day(1_700_000_000_000) + 14 * 3_600_000; // 14:00 local
        let nine = parse("9am", now).unwrap().unwrap();
        assert!(nine > now, "9am said at 2pm means tomorrow");
        assert!(nine - now < DAY);
        let six = parse("6pm", now).unwrap().unwrap();
        assert_eq!(six, start_of_day(now) + 18 * 3_600_000);
    }

    #[test]
    fn a_weekday_is_never_today() {
        let now = 1_700_000_000_000;
        let today = WEEKDAYS[weekday(now) as usize];
        let next = parse(today, now).unwrap().unwrap();
        assert!(next - now >= 6 * DAY, "the one you are not already in");
    }
}
