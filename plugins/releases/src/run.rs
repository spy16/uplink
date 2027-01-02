//! What uplink does by itself on its tick: takes merges from GitHub, and asks
//! units' agents for the checks that are due.

use anyhow::Result;
use uplink_api::core::{Actor, Workspace, time};

use crate::api::{self, Check, MINUTE, Release};

/// How long an agent has for a check.
const PATIENCE: i64 = 30 * MINUTE;
/// How many checks in a row may go without an answer.
const SILENCE: u32 = 2;

/// Returns whether anything changed.
pub(crate) fn pass(ws: &Workspace) -> Result<bool> {
    let (changed, asks, silent) = {
        let _lock = api::lock(ws)?;
        let mut all = api::read(ws)?;
        if all.is_empty() {
            return Ok(false);
        }
        let now = time::now_ms();
        let settled = api::settle(ws, &mut all);
        let (asks, silent) = turn(&mut all, now);
        let changed = settled || !asks.is_empty() || !silent.is_empty();
        if changed {
            api::write(ws, &all)?;
        }
        (changed, asks, silent)
    };
    // One that cannot be told counts as not answered.
    for (release, text) in &asks {
        let told = match api::open_unit(ws, release) {
            Some(slug) => ws.prompt(slug, text),
            None => ws.tell_control(text),
        };
        if let Err(e) = told {
            eprintln!("uplink: releases: {}: {e:#}", release.label());
        }
    }
    for release in &silent {
        tell_person(ws, release)?;
    }
    Ok(changed)
}

/// Adds the person's task to the release's unit. One with no open unit is a
/// row on the board instead.
pub(crate) fn tell_person(ws: &Workspace, release: &Release) -> Result<()> {
    let Some(slug) = api::open_unit(ws, release) else {
        return Ok(());
    };
    let why = release.watch.checks.last().map_or("", |c| c.note.as_str());
    let does = format!("look at {}: {why}", release.label());
    let does = does.split_whitespace().collect::<Vec<_>>().join(" ");
    let unit = ws.unit(slug)?;
    let asked = unit.tasks().iter().any(|t| !t.done && t.text == does);
    if !asked {
        ws.add_task(
            slug,
            Actor::You,
            Some(uplink_api::core::Mark::Urgent),
            &does,
        )?;
    }
    Ok(())
}

/// The checks to ask for now, each marked as asked, and the releases whose
/// agents have stopped answering, each marked as bad.
fn turn(all: &mut [Release], now: i64) -> (Vec<(Release, String)>, Vec<Release>) {
    let (mut asks, mut silent) = (Vec::new(), Vec::new());
    for r in all.iter_mut().filter(|r| !r.watch.bad()) {
        let late = r.watch.unanswered > 0 && r.watch.asked.is_some_and(|at| at + PATIENCE < now);
        if late && r.watch.unanswered >= SILENCE {
            r.watch.unanswered = 0;
            r.watch.checks.push(Check {
                at: now,
                ok: false,
                note: "its agent did not answer the last checks".into(),
            });
            silent.push(r.clone());
            continue;
        }
        let over = r.watch.until().is_some_and(|at| at <= now);
        let due = r.watch.due(now);
        // After the end there is no later check to ask at, so it asks again.
        let Some(n) = due.or((late && over).then(|| r.watch.times().len())) else {
            continue;
        };
        r.watch.asked = Some(now);
        r.watch.unanswered += 1;
        asks.push((r.clone(), message(r, n, now)));
    }
    (asks, silent)
}

fn message(r: &Release, n: usize, now: i64) -> String {
    let of = r.watch.times().len();
    let left = match r.watch.until() {
        Some(at) if at > now => format!("{} of monitoring left", api::span(at - now)),
        _ => "the last one".into(),
    };
    format!(
        "[release · {}] check {n} of {of} · {left}\nLook at: {}\nThen: uplink release check {} ok|bad <what you saw>",
        r.label(),
        r.watch.look,
        r.id
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Stage, State, Step, Watch};

    const HOUR: i64 = 60 * MINUTE;

    fn release(hours: i64) -> Release {
        let step = |name: &str| Step {
            name: name.into(),
            ..Step::default()
        };
        Release {
            id: 7,
            name: "feed".into(),
            version: "2.14.0".into(),
            steps: ["merged", "prod", "ticket"].map(step).to_vec(),
            watch: Watch {
                length: hours * HOUR,
                look: "lag".into(),
                ..Watch::default()
            },
            ..Release::default()
        }
    }

    fn answer(r: &mut Release, at: i64, ok: bool) {
        r.watch.unanswered = 0;
        let note = String::new();
        r.watch.checks.push(Check { at, ok, note });
    }

    #[test]
    fn checks_come_soon_then_spread_and_end_with_the_monitoring() {
        let times = |hours| release(hours).watch.times();
        let of = |mins: &[i64]| mins.iter().map(|m| m * MINUTE).collect::<Vec<_>>();
        assert_eq!(times(1), of(&[10, 40, 60]));
        assert_eq!(times(4), of(&[10, 40, 160, 240]));
        assert_eq!(times(24), of(&[10, 40, 160, 640, 1440]));
        assert_eq!(times(72), of(&[10, 40, 160, 640, 2560, 4320]));
    }

    #[test]
    fn it_monitors_from_prod_and_arrives_after_the_last_good_check() {
        let mut all = [release(1)];
        all[0].report("prod", State::Done, "prod", 0).unwrap();
        assert_eq!(all[0].stage(), Stage::Step(2), "the ticket is left");
        assert_eq!(all[0].steps[0].state, State::Done, "it must have merged");
        assert_eq!(all[0].watch.since, Some(0));

        assert!(turn(&mut all, 9 * MINUTE).0.is_empty());
        let (asks, _) = turn(&mut all, 10 * MINUTE);
        assert!(
            asks[0]
                .1
                .starts_with("[release · feed 2.14.0] check 1 of 3 · 50m of")
        );
        assert!(turn(&mut all, 11 * MINUTE).0.is_empty(), "asked once");
        answer(&mut all[0], 12 * MINUTE, true);

        // The app was shut: the two that were missed are one.
        let (asks, _) = turn(&mut all, 2 * HOUR);
        assert_eq!(asks.len(), 1);
        assert!(asks[0].1.contains("check 3 of 3 · the last one"));
        answer(&mut all[0], 2 * HOUR, true);
        assert!(!all[0].arrived(), "the ticket is still left");
        all[0].report("ticket", State::Done, "prod", 0).unwrap();
        assert!(all[0].arrived());
    }

    #[test]
    fn a_bad_check_stops_the_asking_until_a_good_one() {
        let mut all = [release(1)];
        all[0].report("ticket", State::Done, "prod", 0).unwrap();
        answer(&mut all[0], 12 * MINUTE, false);
        assert_eq!(all[0].stage(), Stage::Bad);
        assert!(turn(&mut all, 2 * HOUR).0.is_empty());
        answer(&mut all[0], 2 * HOUR, true);
        assert!(all[0].arrived());
    }

    #[test]
    fn an_agent_that_stops_answering_is_the_persons() {
        let mut all = [release(1)];
        all[0].report("ticket", State::Done, "prod", 0).unwrap();
        assert_eq!(turn(&mut all, HOUR).0.len(), 1);
        assert!(turn(&mut all, HOUR + PATIENCE).0.is_empty());
        assert_eq!(turn(&mut all, HOUR + PATIENCE + 1).0.len(), 1, "again");
        let (asks, silent) = turn(&mut all, 3 * HOUR);
        assert!(asks.is_empty());
        assert_eq!(silent.len(), 1);
        assert_eq!(all[0].stage(), Stage::Bad);
    }
}
