//! Just enough calendar to store a deferral and know when it is over.
//!
//! Unix milliseconds in memory, RFC 3339 UTC on disk. No dependency, because
//! the only arithmetic uplink does is "is this instant past" and "how long was
//! that".

use std::time::{SystemTime, UNIX_EPOCH};

// ===== public API =====

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `2026-09-23T09:00:00Z`.
pub fn to_rfc3339(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        t / 3600,
        (t / 60) % 60,
        t % 60
    )
}

/// Accepts `2026-09-23`, `2026-09-23T09:00:00Z` and a trailing `±HH:MM`
/// offset. Anything else is `None` — a deferral uplink cannot read is one it
/// treats as indefinite rather than one it guesses at.
pub fn from_rfc3339(s: &str) -> Option<i64> {
    let s = s.trim();
    let (date, rest) = s.split_once(['T', ' ']).unwrap_or((s, ""));
    let mut parts = date.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }

    let (clock, offset) = split_offset(rest);
    let mut hms = clock.split(':');
    let h: i64 = hms.next().unwrap_or("0").parse().unwrap_or(0);
    let mi: i64 = hms.next().unwrap_or("0").parse().unwrap_or(0);
    let se: i64 = hms
        .next()
        .unwrap_or("0")
        .split('.')
        .next()
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);

    let secs = days(y, m, d) * 86_400 + h * 3600 + mi * 60 + se - offset;
    Some(secs * 1000)
}

// ===== private =====

/// Splits a time from its zone suffix, returning the offset in seconds.
fn split_offset(rest: &str) -> (&str, i64) {
    if let Some(clock) = rest.strip_suffix('Z') {
        return (clock, 0);
    }
    for (i, c) in rest.char_indices().skip(1) {
        if c == '+' || c == '-' {
            let (clock, zone) = rest.split_at(i);
            let sign = if c == '-' { -1 } else { 1 };
            let mut z = zone[1..].split(':');
            let h: i64 = z.next().unwrap_or("0").parse().unwrap_or(0);
            let m: i64 = z.next().unwrap_or("0").parse().unwrap_or(0);
            return (clock, sign * (h * 3600 + m * 60));
        }
    }
    (rest, 0)
}

/// Days since the epoch for a civil date, and back — Howard Hinnant's
/// algorithm, with the year starting in March so leap days land last.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// The machine's UTC offset, from `date +%z`.
///
/// Read once and cached. A timezone crate would be a dependency for one
/// question, and uplink only ever asks it to place a wall-clock time — "09:30"
/// means 09:30 where you are.
pub fn local_offset() -> i64 {
    static CACHE: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        let Ok(out) = crate::spawn::command("date", &crate::spawn::Env::new())
            .arg("+%z")
            .output()
        else {
            return 0;
        };
        let z = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let sign = if z.starts_with('-') { -1 } else { 1 };
        let digits: String = z.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() < 4 {
            return 0;
        }
        let h: i64 = digits[..2].parse().unwrap_or(0);
        let m: i64 = digits[2..4].parse().unwrap_or(0);
        sign * (h * 3_600_000 + m * 60_000)
    })
}

/// Local `(year, month, day, hour, minute)` — what a cron expression is
/// written against.
pub fn civil_local(ms: i64) -> (i64, i64, i64, i64, i64) {
    let secs = (ms + local_offset()).div_euclid(1000);
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    (y, m, d, t / 3600, (t / 60) % 60)
}

/// 0 = Sunday, which is how cron numbers weekdays.
pub fn weekday_local(ms: i64) -> i64 {
    // 1970-01-01 was a Thursday.
    ((ms + local_offset()).div_euclid(86_400_000) + 4).rem_euclid(7)
}

/// 00:00 local of the day `ms` is in.
pub fn day_start_local(ms: i64) -> i64 {
    let offset = local_offset();
    (ms + offset).div_euclid(86_400_000) * 86_400_000 - offset
}

/// Monday 00:00 local of the week `ms` is in.
pub fn week_start_local(ms: i64) -> i64 {
    week_start(ms, local_offset())
}

fn week_start(ms: i64, offset: i64) -> i64 {
    let day = (ms + offset).div_euclid(86_400_000);
    // 1970-01-01 was a Thursday: day 3 counting from Monday.
    let monday = day - (day + 3).rem_euclid(7);
    monday * 86_400_000 - offset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn week_starts_on_local_monday_midnight() {
        let ist = 19_800_000;
        let monday = from_rfc3339("2026-12-06T18:30:00Z").unwrap();
        for at in [
            "2026-12-06T18:30:00Z",
            "2026-12-10T09:00:00Z",
            "2026-12-13T18:29:59Z",
        ] {
            assert_eq!(week_start(from_rfc3339(at).unwrap(), ist), monday, "{at}");
        }
        let next = from_rfc3339("2026-12-13T18:30:00Z").unwrap();
        assert_eq!(week_start(next, ist), next);
    }
}
