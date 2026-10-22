//! What you can do to a unit, shared by the board's keys, the unit page and
//! the palette.

use gpui::{App, Window};
use gpui_kit::assets::IconName;
use uplink_api::units::Units;

use uplink_api::core::{time, when};

use super::{board_route, unit_route};
use crate::{Command, ctx, fmt, navigate, prompt, prompt_described, prompt_previewed, report};

/// Runs `f` on the workspace on show, toasting any error.
fn with_units(window: &mut Window, cx: &mut App, f: impl FnOnce(&Units) -> anyhow::Result<()>) {
    let host = ctx::host(cx);
    let result = host.units(&ctx::workspace(cx)).and_then(|u| f(&u));
    report(result, window, cx);
}

pub fn new_unit(window: &mut Window, cx: &mut App) {
    prompt_described(
        "New unit",
        "What needs doing?",
        "What it needs to do, and anything the agent should know",
        |title, brief, window, cx| {
            let host = ctx::host(cx);
            match host
                .units(&ctx::workspace(cx))
                .and_then(|u| u.create(&title, &brief))
            {
                Ok(slug) => navigate(unit_route(&slug), window, cx),
                Err(e) => report(Err(e), window, cx),
            }
        },
        window,
        cx,
    );
}

pub fn defer(slug: String, window: &mut Window, cx: &mut App) {
    prompt_previewed(
        format!("Defer {slug}"),
        "When, then why: 2d after the release · monday 9am · not sure",
        |answer| {
            let now = time::now_ms();
            let (when, why) = when::split(answer, now);
            let back = match when::parse(&when, now) {
                Ok(Some(at)) => format!("Back {} ({})", fmt::at(at), fmt::ago(at)),
                Ok(None) => "No date: back when you bring it back".to_string(),
                Err(e) => return (e, false),
            };
            if why.is_empty() {
                (back, true)
            } else {
                (format!("{back} · because {why}"), true)
            }
        },
        move |answer, window, cx| {
            let (when, why) = when::split(&answer, time::now_ms());
            with_units(window, cx, |u| u.defer(&slug, &when, &why));
        },
        window,
        cx,
    );
}

pub fn add_task(slug: String, window: &mut Window, cx: &mut App) {
    prompt(
        "Add task",
        "@who what — who is you, agent or a name; you if left out",
        move |answer, window, cx| {
            let (who, what) = match answer.strip_prefix('@') {
                Some(rest) => rest.split_once(' ').unwrap_or((rest, "")),
                None => ("you", answer.as_str()),
            };
            with_units(window, cx, |u| u.add_task(&slug, who, what.trim()));
        },
        window,
        cx,
    );
}

pub fn close(slug: String, window: &mut Window, cx: &mut App) {
    prompt(
        format!("Close {slug}"),
        "What came of it?",
        move |conclusion, window, cx| {
            let host = ctx::host(cx);
            let result = host
                .units(&ctx::workspace(cx))
                .and_then(|u| u.close(&slug, &conclusion));
            if result.is_ok() {
                navigate(board_route(), window, cx);
            }
            report(result, window, cx);
        },
        window,
        cx,
    );
}

pub fn start(slug: &str, window: &mut Window, cx: &mut App) {
    with_units(window, cx, |u| u.start(slug).map(|_| ()));
}

pub fn stop(slug: &str, window: &mut Window, cx: &mut App) {
    with_units(window, cx, |u| u.kill(slug));
}

pub fn surface(slug: &str, window: &mut Window, cx: &mut App) {
    with_units(window, cx, |u| u.surface(slug));
}

/// The palette's entries for one unit.
pub fn for_unit(slug: &str) -> Vec<Command> {
    let s = |slug: &str| slug.to_string();
    let (a, b, c, d, e, f) = (s(slug), s(slug), s(slug), s(slug), s(slug), s(slug));
    vec![
        Command::new("This unit", "Start or resume agent", move |w, cx| {
            start(&a, w, cx)
        })
        .key("⌘↵")
        .icon(IconName::Play),
        Command::new("This unit", "Add task…", move |w, cx| {
            add_task(b.clone(), w, cx)
        })
        .key("T")
        .icon(IconName::Plus),
        Command::new("This unit", "Defer…", move |w, cx| {
            defer(c.clone(), w, cx)
        })
        .key("D")
        .icon(IconName::Moon),
        Command::new("This unit", "Bring back now", move |w, cx| {
            surface(&d, w, cx)
        })
        .icon(IconName::Undo2),
        Command::new("This unit", "Stop agent", move |w, cx| stop(&e, w, cx))
            .icon(IconName::Square),
        Command::new("This unit", "Close…", move |w, cx| {
            close(f.clone(), w, cx)
        })
        .key("X")
        .icon(IconName::Close),
    ]
}
