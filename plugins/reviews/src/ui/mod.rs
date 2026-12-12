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
        Submit,
        SubmitAll,
        Approve,
        Amend,
        Edit,
        Again,
        Forget,
        OpenOnGitHub,
        NextComment,
        PrevComment,
        ToggleComment,
        ShowSummary,
        ShowComments,
        ShowSession,
        NextPr,
        PrevPr,
        Search,
        ClearSearch,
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
    /// Drafts whose reviewer raised something to you.
    raised: usize,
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

impl UiPlugin for ReviewsUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        vec![Page {
            route: list_route(),
            title: "Reviews".into(),
            icon: IconName::Github,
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
            "tiles" => tiles(cx),
            _ => None,
        }
    }

    fn install(&self, cx: &mut App) {
        watch(cx);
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
            KeyBinding::new("enter", OpenPr, list),
            KeyBinding::new("n", NewReview, list),
            KeyBinding::new("o", OpenOnGitHub, list),
            KeyBinding::new("r", Again, list),
            KeyBinding::new("x", Forget, list),
            KeyBinding::new("/", Search, list),
            KeyBinding::new("escape", ClearSearch, Some("ReviewsSearch > Input")),
            KeyBinding::new("s", Submit, pr),
            KeyBinding::new("shift-s", SubmitAll, pr),
            KeyBinding::new("a", Approve, pr),
            KeyBinding::new("m", Amend, pr),
            KeyBinding::new("e", Edit, pr),
            KeyBinding::new("r", Again, pr),
            KeyBinding::new("x", Forget, pr),
            KeyBinding::new("o", OpenOnGitHub, pr),
            KeyBinding::new("space", ToggleComment, pr),
            KeyBinding::new("1", ShowSummary, pr),
            KeyBinding::new("2", ShowComments, pr),
            KeyBinding::new("3", ShowSession, pr),
            KeyBinding::new("t", ShowSession, pr),
            KeyBinding::new("ctrl-1", ShowSummary, Some("Review")),
            KeyBinding::new("ctrl-2", ShowComments, Some("Review")),
            KeyBinding::new("ctrl-3", ShowSession, Some("Review")),
            KeyBinding::new("]", NextPr, pr),
            KeyBinding::new("[", PrevPr, pr),
            KeyBinding::new("j", NextComment, pr),
            KeyBinding::new("k", PrevComment, pr),
            KeyBinding::new("down", NextComment, pr),
            KeyBinding::new("up", PrevComment, pr),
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
            Section::Draft => {
                c.waiting += 1;
                c.raised += usize::from(p.raised.is_some());
            }
            Section::Submitted => c.submitted += 1,
        }
    }
    c
}

/// The `tiles` slot: the same counts as `stats`, as large numbers for a
/// screen to hold.
fn tiles(cx: &App) -> Option<AnyElement> {
    let c = counts(cx)?;
    let a = appearance::get(cx);
    let s = &a.base.status;
    let loop_state = c.auto.then(|| match (c.full, c.auto_live) {
        (true, _) => ("backlog full".to_string(), s.danger.color.0),
        (false, 0) => ("auto".to_string(), s.ok.color.0),
        (false, n) => (format!("auto · {n}"), s.working.color.0),
    });
    let tile = |n: usize, label: &'static str, color: gpui::Hsla| {
        div()
            .flex_1()
            .min_w(px(96.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(a.frame.radius.control))
            .bg(a.base.fill.raised.0)
            .child(
                a.text(div(), &a.base.text_style.title)
                    .text_color(if n == 0 {
                        a.base.text.tertiary.0
                    } else {
                        color
                    })
                    .child(n.to_string()),
            )
            .child(
                a.text(div(), &a.base.text_style.meta)
                    .text_color(a.base.text.secondary.0)
                    .child(label),
            )
    };
    Some(
        div()
            .id("reviews-tiles")
            .flex()
            .flex_col()
            .gap(px(10.))
            .cursor_pointer()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        a.text(div(), &a.base.text_style.heading)
                            .text_color(a.base.text.primary.0)
                            .child("Reviews"),
                    )
                    .children(loop_state.map(|(text, color)| {
                        a.text(div(), &a.base.text_style.meta)
                            .text_color(color)
                            .child(text)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(tile(c.raised, "Urgent", s.danger.color.0))
                    .child(tile(c.waiting, "Drafts on you", a.base.lane.needs_you.0))
                    .child(tile(c.submitted, "With authors", s.owed.color.0))
                    .child(tile(c.working.len(), "Reviewing", s.working.color.0)),
            )
            .on_click(|_, window, cx| navigate(list_route(), window, cx))
            .into_any_element(),
    )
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
