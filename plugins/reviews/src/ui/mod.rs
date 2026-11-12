mod list;
mod review;

use gpui::{App, KeyBinding, Window, actions, prelude::*};
use gpui_kit::component::IconName;
use uplink_api::Event;
use uplink_ui::{AnyScreen, Command, Page, Route, UiPlugin, ctx, navigate, prompt_described};

use crate::api::{self, ID};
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
    ]
);

pub struct ReviewsUi;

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

    fn pages(&self, _: &App) -> Vec<Page> {
        vec![Page {
            route: list_route(),
            title: "Reviews".into(),
            icon: IconName::Github,
            pinned: false,
            badge: None,
            live: None,
        }]
    }

    fn open(&self, route: &Route, _: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        if route.path == "list" {
            return Some(Box::new(cx.new(ReviewsScreen::new)));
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
