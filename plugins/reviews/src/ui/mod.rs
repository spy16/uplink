mod list;
mod review;

use std::collections::HashMap;

use gpui::{AnyElement, App, Global, KeyBinding, Window, actions, div, prelude::*, px};
use gpui_kit::component::{Icon, IconName};
use uplink_api::Event;
use uplink_ui::{
    AnyScreen, Command, Page, Route, Status, UiPlugin, ctx, navigate, prompt_described,
};
use uplink_ui::{appearance, widgets};

use crate::api::{self, ID, ReviewView, Section};
use list::ReviewsScreen;
use review::ReviewScreen;

actions!(
    reviews,
    [
        OpenPr,
        NewReview,
        Send,
        Approve,
        ApproveRest,
        Decline,
        Undo,
        Ask,
        Amend,
        Edit,
        Again,
        ForceAgain,
        Forget,
        OpenOnGitHub,
        NextChange,
        PrevChange,
        ToggleCode,
        CloseCode,
        NextStep,
        PrevStep,
        ShowChanges,
        ShowSession,
        NextPr,
        PrevPr,
        Search,
        ClearSearch,
        Group,
        Pause,
    ]
);

pub struct ReviewsUi;

/// Each workspace's PRs under way and drafts waiting on you, for the sidebar
/// and the status bar.
#[derive(Default)]
struct Pulse(HashMap<String, Counts>);

#[derive(Default, PartialEq)]
struct Counts {
    /// Keys of the PRs a session is drafting for.
    working: Vec<String>,
    /// Drafts you have not submitted.
    waiting: usize,
    /// Submitted, waiting on the author.
    submitted: usize,
    /// The review loop is on.
    auto: bool,
    /// Reviews the loop picked up whose session is up.
    auto_live: usize,
    /// The loop stopped picking up PRs: too many drafts wait on you.
    full: bool,
}

impl Global for Pulse {}

/// Whether an event changes what the reviews screens show.
fn shows(event: &Event, cx: &App) -> bool {
    ctx::from_plugin(event, ID, cx)
        || (ctx::concerns(event, cx) && matches!(event, Event::Prs { .. }))
}

fn list_route() -> Route {
    Route::new(ID, "list")
}

/// Review `id`, focused on PR `key`, else its first.
fn review_route(id: &str, key: Option<&str>) -> Route {
    match key {
        Some(key) => Route::new(ID, format!("review/{id}/{key}")),
        None => Route::new(ID, format!("review/{id}")),
    }
}

/// Hands `prs` to one reviewer session with `note`, or finds them under
/// review, and shows the review.
fn start(prs: Vec<String>, note: String, window: &mut Window, cx: &mut App) {
    ctx::act(
        window,
        cx,
        move |host, ws| api::review(host, ws, &prs, &note),
        |(r, _), window, cx| navigate(review_route(&r.id, None), window, cx),
    );
}

/// Asks for PRs and a note for the reviewer, and reviews them together.
fn new_review(window: &mut Window, cx: &mut App) {
    prompt_described(
        "Review PRs",
        "PR links, or owner/repo#n, separated by spaces",
        "What the reviewer should know (optional)",
        |prs, note, window, cx| {
            let prs: Vec<String> = prs.split_whitespace().map(str::to_string).collect();
            start(prs, note, window, cx);
        },
        window,
        cx,
    );
}

/// Opens the file that names the card's rows.
fn edit_card(window: &mut Window, cx: &mut App) {
    ctx::act(window, cx, api::card, |path, _, cx| {
        cx.open_url(&format!("file://{}", path.display()))
    });
}

impl UiPlugin for ReviewsUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        vec![Page {
            route: list_route(),
            title: "Reviews".into(),
            icon: gpui_kit::assets::IconName::Github,
            pinned: false,
            badge: counts(cx).map(|c| c.waiting),
            live: counts(cx).map(|c| !c.working.is_empty()),
            alert: counts(cx).is_some_and(|c| c.full),
        }]
    }

    fn status(&self, cx: &App) -> Vec<Status> {
        let Some(c) = counts(cx) else {
            return Vec::new();
        };
        let a = appearance::get(cx);
        let mut out = Vec::new();
        match c.working.as_slice() {
            [] => {}
            [key] => out.push(Status {
                text: format!("Reviewing {}", api::short(key)).into(),
                color: a.base.status.working.color.0,
                working: true,
                route: list_route(),
            }),
            keys => out.push(Status {
                text: format!("Reviewing {} PRs", keys.len()).into(),
                color: a.base.status.working.color.0,
                working: true,
                route: list_route(),
            }),
        }
        if c.full {
            out.push(Status {
                text: "Review backlog full".into(),
                color: a.base.status.danger.color.0,
                working: false,
                route: list_route(),
            });
        } else if c.waiting > 0 {
            out.push(Status {
                text: match c.waiting {
                    1 => "1 draft needs you".into(),
                    n => format!("{n} drafts need you").into(),
                },
                color: a.base.lane.needs_you.0,
                working: false,
                route: list_route(),
            });
        }
        out
    }

    fn slot(&self, name: &str, cx: &App) -> Option<AnyElement> {
        match name {
            "stats" => stats(cx),
            _ => None,
        }
    }

    fn install(&self, cx: &mut App) {
        watch(cx);
        cx.on_action(|_: &NewReview, cx| uplink_ui::in_window(cx, new_review));
    }

    fn open(&self, route: &Route, window: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        if route.path == "list" {
            return Some(Box::new(cx.new(|cx| ReviewsScreen::new(window, cx))));
        }
        let rest = route.path.strip_prefix("review/")?;
        let (id, key) = rest.split_once('/').unwrap_or((rest, ""));
        let (id, key) = (id.to_string(), key.to_string());
        Some(Box::new(cx.new(|cx| ReviewScreen::new(id, key, cx))))
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        vec![
            Command::new("Go to", "Reviews", |window, cx| {
                navigate(list_route(), window, cx)
            })
            .icon(IconName::Github),
            Command::new("Reviews", "Review PRs…", new_review).icon(IconName::Github),
            Command::new("Reviews", "Edit review rules", |window, cx| {
                ctx::act(window, cx, api::rules, |path, _, cx| {
                    cx.open_url(&format!("file://{}", path.display()))
                });
            })
            .icon(IconName::FileText),
            Command::new("Reviews", "Edit the PR card's rows", edit_card).icon(IconName::FileText),
        ]
    }

    /// One PR link, or several separated by whitespace: all of them, or
    /// nothing.
    fn fallback(&self, text: &str, _: &App) -> Vec<Command> {
        let Some(keys) = text
            .split_whitespace()
            .map(api::link)
            .collect::<Option<Vec<String>>>()
            .filter(|k| !k.is_empty())
        else {
            return Vec::new();
        };
        let title = match keys.as_slice() {
            [key] => format!("Submit {} for review", api::short(key)),
            keys => format!("Review {} PRs together", keys.len()),
        };
        vec![
            Command::new("Reviews", title, move |window, cx| {
                start(keys.clone(), String::new(), window, cx)
            })
            .icon(IconName::Github),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let list = Some("Reviews && !Input");
        let pr = Some("Review && !Input && !Terminal");
        vec![
            KeyBinding::new("cmd-n", NewReview, Some("Reviews")),
            KeyBinding::new("cmd-n", NewReview, Some("Review")),
            KeyBinding::new("cmd-f", Search, Some("Reviews")),
            KeyBinding::new("enter", OpenPr, list),
            KeyBinding::new("o", OpenOnGitHub, list),
            KeyBinding::new("r", Again, list),
            KeyBinding::new("shift-r", ForceAgain, list),
            KeyBinding::new("x", Forget, list),
            KeyBinding::new("g", Group, list),
            KeyBinding::new("p", Pause, list),
            KeyBinding::new("/", Search, list),
            KeyBinding::new("escape", ClearSearch, list),
            KeyBinding::new("s", Send, pr),
            KeyBinding::new("a", Approve, pr),
            KeyBinding::new("shift-a", ApproveRest, pr),
            KeyBinding::new("d", Decline, pr),
            KeyBinding::new("u", Undo, pr),
            KeyBinding::new("enter", ToggleCode, pr),
            KeyBinding::new("escape", CloseCode, pr),
            KeyBinding::new("right", NextStep, pr),
            KeyBinding::new("left", PrevStep, pr),
            KeyBinding::new("q", Ask, pr),
            KeyBinding::new("t", ShowSession, pr),
            KeyBinding::new("m", Amend, pr),
            KeyBinding::new("e", Edit, pr),
            KeyBinding::new("r", Again, pr),
            KeyBinding::new("shift-r", ForceAgain, pr),
            KeyBinding::new("x", Forget, pr),
            KeyBinding::new("p", Pause, pr),
            KeyBinding::new("o", OpenOnGitHub, pr),
            KeyBinding::new("ctrl-1", ShowChanges, Some("Review")),
            KeyBinding::new("ctrl-2", ShowSession, Some("Review")),
            KeyBinding::new("]", NextPr, pr),
            KeyBinding::new("[", PrevPr, pr),
            KeyBinding::new("j", NextChange, pr),
            KeyBinding::new("k", PrevChange, pr),
            KeyBinding::new("down", NextChange, pr),
            KeyBinding::new("up", PrevChange, pr),
        ]
    }
}

fn counts(cx: &App) -> Option<&Counts> {
    cx.try_global::<Pulse>()?.0.get(&*ctx::workspace(cx))
}

/// Counts each workspace's reviews again after each burst of its events, off
/// the main thread, and redraws the sidebar when they change.
fn watch(cx: &mut App) {
    cx.set_global(Pulse::default());
    let host = ctx::host(cx);
    let rx = host.subscribe();
    cx.spawn(async move |cx| {
        let mut due: Vec<String> = host.workspaces().into_iter().map(|w| w.name).collect();
        loop {
            for ws in std::mem::take(&mut due) {
                let (h, name) = (host.clone(), ws.clone());
                let counted = cx
                    .background_executor()
                    .spawn(async move {
                        api::list(&h, &name).map(|r| Counts {
                            full: api::backlog_full(&h, &name),
                            ..count(&r, api::auto_on(&h, &name))
                        })
                    })
                    .await;
                let Ok(counted) = counted else { continue };
                cx.update(|cx| {
                    let pulse = &mut cx.global_mut::<Pulse>().0;
                    if pulse.get(&ws) != Some(&counted) {
                        pulse.insert(ws, counted);
                        uplink_ui::refresh_pages(cx);
                    }
                });
            }
            let Ok(event) = rx.recv().await else { break };
            due.push(event.workspace().to_string());
            while let Ok(event) = rx.try_recv() {
                due.push(event.workspace().to_string());
            }
            due.sort();
            due.dedup();
        }
    })
    .detach();
}

fn count(reviews: &[ReviewView], auto: bool) -> Counts {
    let prs = reviews.iter().flat_map(|r| &r.prs);
    let mut c = Counts {
        auto,
        auto_live: reviews.iter().filter(|r| r.auto && r.live).count(),
        ..Counts::default()
    };
    for p in prs {
        match p.section() {
            _ if p.redraft().is_some() => c.working.push(p.key.clone()),
            Section::Reviewing => c.working.push(p.key.clone()),
            Section::Draft => c.waiting += 1,
            Section::Submitted => c.submitted += 1,
        }
    }
    c
}

/// The `stats` slot: drafts on you, PRs being reviewed, PRs with their
/// authors, and the review loop.
fn stats(cx: &App) -> Option<AnyElement> {
    let c = counts(cx)?;
    let a = appearance::get(cx);
    let part = |dot: Option<gpui::Hsla>, text: String| {
        div()
            .flex()
            .items_center()
            .gap(px(5.))
            .when_some(dot, |el, color| {
                el.child(div().size(px(7.)).rounded_full().bg(color))
            })
            .child(text)
    };
    let working = a.base.status.working.color.0;
    let parts = [
        (c.waiting > 0).then(|| {
            part(
                Some(a.base.lane.needs_you.0),
                format!("{} on you", c.waiting),
            )
        }),
        (!c.working.is_empty()).then(|| {
            part(None, format!("{} reviewing", c.working.len())).child(widgets::spinner(
                "reviews-stats-spin",
                working,
                12.,
                cx,
            ))
        }),
        (c.submitted > 0).then(|| part(None, format!("{} with authors", c.submitted))),
        c.auto.then(|| match (c.full, c.auto_live) {
            (true, _) => part(Some(a.base.status.danger.color.0), "backlog full".into())
                .text_color(a.base.status.danger.color.0),
            (false, 0) => part(Some(a.base.status.ok.color.0), "auto".into()),
            (false, n) => part(Some(working), format!("auto · {n}")),
        }),
    ];
    let mut parts: Vec<_> = parts.into_iter().flatten().collect();
    if parts.is_empty() {
        parts.push(part(None, "clear".into()));
    }
    Some(
        a.text(div(), &a.base.text_style.meta)
            .id("reviews-stats")
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(a.frame.radius.control))
            .text_color(a.base.text.secondary.0)
            .cursor_pointer()
            .hover(|el| el.bg(a.base.fill.hover.0))
            .child(
                Icon::new(IconName::Github)
                    .size(px(a.base.icon.size_small))
                    .text_color(a.base.text.tertiary.0),
            )
            .children(parts)
            .on_click(|_, window, cx| navigate(list_route(), window, cx))
            .into_any_element(),
    )
}
