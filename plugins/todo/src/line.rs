//! Todos and their times in the words people type.

use anyhow::Result;
use uplink_api::core::schedule::{Cron, Field, Spec};
use uplink_api::core::{time, when};

use crate::api::{DAYS, Kind, Priority, Todo};

/// A deadline that names a day and no time is the end of the working day.
const DAY_ENDS: &str = "6pm";
/// A repeat that names a day and no time is the start of it, in milliseconds.
const DAY_STARTS: i64 = 9 * 3_600_000;
/// The most words a time runs to: `friday at 9:30 am`.
const MOST_WORDS: usize = 4;
const MINUTE: i64 = 60_000;

/// A start: `5pm`, `tomorrow 9am`, `friday`, `2h`, RFC 3339; nothing for none.
pub fn start(raw: &str, now: i64) -> Result<Option<i64>> {
    when::parse(raw, now).map_err(anyhow::Error::msg)
}

/// A deadline, spelt like a start; a day alone is the end of it.
pub fn deadline(raw: &str, now: i64) -> Result<Option<i64>> {
    match when::parse(&format!("{} {DAY_ENDS}", raw.trim()), now) {
        Ok(Some(at)) if !raw.trim().is_empty() => Ok(Some(at)),
        _ => start(raw, now),
    }
}

/// When something that repeats ends; a day alone is all of it.
pub(crate) fn end(raw: &str, now: i64) -> Option<i64> {
    let whole = when::parse(&format!("{} 11:59pm", raw.trim()), now);
    whole.or_else(|_| when::parse(raw, now)).ok()?
}

/// A todo as typed on one line: `deploy mdp after 5pm before 8pm !high`.
///
/// - `after`, `at` and `on` start it, `before` and `by` end it, and `every`
///   repeats it, `until` a time if that follows; else they are words of the
///   title.
///   `today` and `tomorrow` start it by themselves.
/// - A leading `@billing` makes the rest what that unit's agent is told.
/// - What follows a `$` is a command to run, as it stands.
pub fn parse(line: &str, now: i64) -> Todo {
    let (line, run) = match line.trim() {
        l if l.starts_with("$ ") => ("", Some(l[2..].trim())),
        l => match l.split_once(" $ ") {
            Some((title, run)) => (title, Some(run.trim())),
            None => (l, None),
        },
    };
    let mut words: Vec<&str> = line.split_whitespace().collect();
    let mut todo = Todo::default();
    let agent = match words.first().and_then(|w| w.strip_prefix('@')) {
        Some(slug) if !slug.is_empty() && run.is_none() => {
            todo.unit = Some(slug.to_string());
            words.remove(0);
            true
        }
        _ => false,
    };
    let mut title = Vec::new();
    let mut every = None;
    let mut i = 0;
    while i < words.len() {
        let word = words[i].to_lowercase();
        let rest = &words[i + 1..];
        i += 1;
        let taken = match word.as_str() {
            "after" | "at" | "on" => {
                leading(rest, |s| start(s, now).ok()?).map(|(n, at)| (n, todo.after = Some(at)))
            }
            "today" | "tomorrow" => leading(&words[i - 1..], |s| start(s, now).ok()?)
                .map(|(n, at)| (n - 1, todo.after = Some(at))),
            "before" | "by" => {
                leading(rest, |s| deadline(s, now).ok()?).map(|(n, at)| (n, todo.before = Some(at)))
            }
            "every" => leading(rest, |s| cadence(s, None).map(|_| s.to_string()))
                .map(|(n, raw)| (n, every = Some(raw))),
            "until" => every.as_mut().and_then(|every: &mut String| {
                let (n, end) = leading(rest, |s| end(s, now).map(|_| s.to_string()))?;
                Some((n, every.push_str(&format!(" until {end}"))))
            }),
            w => match w.strip_prefix('!').and_then(Priority::parse) {
                Some(p) => Some((0, todo.priority = p)),
                None => None,
            },
        };
        match taken {
            Some((n, ())) => i += n,
            None => title.push(words[i - 1]),
        }
    }
    todo.kind = match title.first().map(|w| w.to_lowercase()).as_deref() {
        _ if agent || run.is_some() => Kind::Do,
        Some("review") => Kind::Review,
        Some("answer" | "reply" | "respond") => Kind::Answer,
        _ => Kind::Do,
    };
    todo.title = title.join(" ");
    todo.tell = agent.then(|| todo.title.clone());
    todo.run = run.map(str::to_string);
    if let (true, Some(run)) = (todo.title.is_empty(), run) {
        todo.title = run.to_string();
    }
    if let Some(raw) = every {
        // All that can fail is a day that never comes, or an end before it.
        todo.every(&raw, now).ok();
    }
    todo
}

/// A repeat as people say it: `every Fri 17:00`, `every weekday 09:30`,
/// `every 1h`; cron with no such words as it is.
pub fn repeats(raw: &str) -> String {
    match Spec::parse(raw) {
        Some(Spec::Every(_)) => format!("every {}", raw.trim_start_matches("@every").trim()),
        Some(Spec::Cron(Cron {
            minute: Field::Set(m),
            hour: Field::Set(h),
            day: Field::Any,
            month: Field::Any,
            weekday,
        })) if m.len() == 1 && h.len() == 1 => {
            let days = match weekday {
                Field::Any => "day".to_string(),
                Field::Set(d) if d == [1, 2, 3, 4, 5] => "weekday".to_string(),
                Field::Set(d) => {
                    let names: Vec<&str> = d.iter().map(|d| DAYS[*d as usize]).collect();
                    names.join(", ")
                }
            };
            format!("every {days} {:02}:{:02}", h[0], m[0])
        }
        _ => raw.to_string(),
    }
}

/// The stored form of a repeat: cron and `@every 1h` as they are, `2h`, and
/// `day`, `weekday`, `weekend`, `friday` or `mon,thu` with a time. Without
/// one it is the local time of `at`, or the start of the day.
pub(crate) fn cadence(raw: &str, at: Option<i64>) -> Option<String> {
    let raw = raw.trim().to_lowercase();
    let every = format!("@every {raw}");
    for spelt in [&raw, &every] {
        match Spec::parse(spelt) {
            // Under a minute it would run on every pass.
            Some(Spec::Every(ms)) => return (ms >= MINUTE).then(|| spelt.clone()),
            Some(Spec::Cron(_)) => return Some(spelt.clone()),
            _ => {}
        }
    }
    let mut words = raw.split_whitespace().filter(|w| *w != "at");
    let days = match words.next()? {
        "day" => "*".to_string(),
        "weekday" => "1-5".to_string(),
        "weekend" => "0,6".to_string(),
        list => {
            let days: Option<Vec<String>> = list.split(',').map(weekday).collect();
            days?.join(",")
        }
    };
    let clock = words.collect::<Vec<_>>().join(" ");
    let clock = match at {
        _ if !clock.is_empty() => when::time_of_day(&clock)?,
        Some(at) => at - time::day_start_local(at),
        None => DAY_STARTS,
    };
    let minutes = clock / MINUTE;
    Some(format!("{} {} * * {days}", minutes % 60, minutes / 60))
}

/// The next time of a stored repeat: the first after `now`, or from `from` on.
pub(crate) fn next(repeat: &str, from: Option<i64>, now: i64) -> Option<i64> {
    match Spec::parse(repeat)? {
        Spec::Every(ms) => Some(from.unwrap_or(now + ms)),
        Spec::Cron(cron) => cron.next(from.map_or(now, |f| f - MINUTE)),
        Spec::At(_) => None,
    }
}

/// `friday`, `fridays`, `fri` as cron's number.
fn weekday(word: &str) -> Option<String> {
    let full = [
        "sunday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ];
    let word = word.strip_suffix('s').unwrap_or(word);
    let i = full
        .iter()
        .position(|d| *d == word || (word.len() >= 3 && d.starts_with(word)))?;
    Some(i.to_string())
}

/// The longest run of leading words that `read` takes for a time, and it. A
/// bare number is not one: `on 2 pods`.
fn leading<T>(words: &[&str], read: impl Fn(&str) -> Option<T>) -> Option<(usize, T)> {
    (1..=MOST_WORDS.min(words.len())).rev().find_map(|n| {
        let raw = words[..n].join(" ");
        if raw.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        Some((n, read(&raw)?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{DAY, Owner};

    const HOUR: i64 = 3_600_000;

    /// Noon today, so nothing here crosses midnight.
    fn noon() -> i64 {
        time::day_start_local(time::now_ms()) + 12 * HOUR
    }

    #[test]
    fn a_line_reads_as_a_todo() {
        let now = noon();
        let t = parse("Deploy mdp after 5pm before 8pm !high", now);
        assert_eq!(t.title, "Deploy mdp");
        assert_eq!(
            (t.after, t.before),
            (Some(now + 5 * HOUR), Some(now + 8 * HOUR))
        );
        assert_eq!((t.priority, t.kind), (Priority::High, Kind::Do));
        assert_eq!(t.when(now), "17:00 – 20:00");

        let t = parse("review mdp#12 by tomorrow", now);
        assert_eq!((t.title.as_str(), t.kind), ("review mdp#12", Kind::Review));
        assert_eq!(t.before, Some(now + DAY + 6 * HOUR));
        assert_eq!(t.when(now), "by tomorrow 18:00");

        let t = parse("look at the graph after the release on 2 pods", now);
        assert_eq!(t.title, "look at the graph after the release on 2 pods");
        assert_eq!((t.after, t.before), (None, None));
    }

    #[test]
    fn a_line_can_repeat() {
        let now = noon();
        let t = parse("water the plants every day at 5pm", now);
        assert_eq!(t.title, "water the plants");
        assert_eq!(t.repeat.as_deref(), Some("0 17 * * *"));
        assert_eq!(t.after, Some(now + 5 * HOUR));

        let t = parse("send the report every friday after 5pm by 8pm", now);
        assert_eq!(t.repeat.as_deref(), Some("0 17 * * 5"));
        assert_eq!(t.before.unwrap() - t.after.unwrap(), 3 * HOUR);

        let t = parse("check the queue every 3h until tomorrow", now);
        assert_eq!(t.title, "check the queue");
        assert_eq!(t.until, Some(now + DAY + 12 * HOUR - 60_000));
        let t = parse("wait until friday", now);
        assert_eq!((t.title.as_str(), t.until), ("wait until friday", None));

        let t = parse("check every host", now);
        assert_eq!((t.title.as_str(), t.repeat), ("check every host", None));
    }

    #[test]
    fn a_line_can_be_for_an_agent_or_the_system() {
        let now = noon();
        let t = parse("@billing check the run at 5pm", now);
        assert_eq!(t.owner(), Owner::Agent);
        assert_eq!(t.unit.as_deref(), Some("billing"));
        assert_eq!(t.tell.as_deref(), Some("check the run"));
        assert_eq!(t.after, Some(now + 5 * HOUR));

        let t = parse("@billing check the run tomorrow 8am", now);
        assert_eq!(t.tell.as_deref(), Some("check the run"));
        assert_eq!(t.after, Some(now + DAY - 4 * HOUR));

        let t = parse("Digest every 2h $ uplink slack notify 'back at 5pm'", now);
        assert_eq!((t.owner(), t.title.as_str()), (Owner::System, "Digest"));
        assert_eq!(t.run.as_deref(), Some("uplink slack notify 'back at 5pm'"));
        assert_eq!(t.after, Some(now + 2 * HOUR));

        let t = parse("reply to @alex by 5pm", now);
        assert_eq!((t.owner(), t.kind), (Owner::You, Kind::Answer));
    }

    #[test]
    fn repeats_are_said_the_way_they_are_typed() {
        let said = |raw: &str| repeats(&cadence(raw, None).unwrap());
        assert_eq!(said("friday 5pm"), "every Fri 17:00");
        assert_eq!(said("weekday at 9:30am"), "every weekday 09:30");
        assert_eq!(said("mon,thu"), "every Mon, Thu 09:00");
        assert_eq!(said("day 7:00"), "every day 07:00");
        assert_eq!(said("2h"), "every 2h");
        assert_eq!(said("*/15 9-17 * * 1-5"), "*/15 9-17 * * 1-5");
        assert_eq!(cadence("30s", None), None, "under a minute");
        assert_eq!(cadence("someday", None), None);
    }
}
