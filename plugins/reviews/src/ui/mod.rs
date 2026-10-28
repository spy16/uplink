mod list;
mod pr;

use gpui::{App, KeyBinding, Window, actions, prelude::*};
use gpui_kit::component::IconName;
use uplink_ui::{AnyScreen, Command, Page, Route, UiPlugin, ctx, navigate, prompt, report};

use crate::api::{self, ID};
use list::ReviewsScreen;
use pr::PrScreen;

actions!(
    reviews,
    [
        OpenPr,
        NewReview,
        Submit,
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
        ShowActivity,
    ]
);

pub struct ReviewsUi;

fn list_route() -> Route {
    Route::new(ID, "list")
}

fn pr_route(key: &str) -> Route {
    Route::new(ID, format!("pr/{key}"))
}

/// Hands `pr` to the reviewer, or finds it under review, and shows it.
fn start(pr: &str, window: &mut Window, cx: &mut App) {
    let host = ctx::host(cx);
    match api::review(&host, &ctx::workspace(cx), pr) {
        Ok(key) => navigate(pr_route(&key), window, cx),
        Err(e) => report(Err(e), window, cx),
    }
}

/// Asks for a PR link and reviews it.
fn new_review(window: &mut Window, cx: &mut App) {
    prompt(
        "Review a PR",
        "A PR link, or owner/repo#n",
        |pr, window, cx| start(pr.trim(), window, cx),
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
        let key = route.path.strip_prefix("pr/")?.to_string();
        Some(Box::new(cx.new(|cx| PrScreen::new(key, cx))))
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        vec![
            Command::new("Go to", "Reviews", |window, cx| {
                navigate(list_route(), window, cx)
            })
            .icon(IconName::Github),
            Command::new("Reviews", "Review a PR…", new_review).icon(IconName::Github),
            Command::new("Reviews", "Edit review rules", |window, cx| {
                let host = ctx::host(cx);
                match api::rules(&host, &ctx::workspace(cx)) {
                    Ok(path) => cx.open_url(&format!("file://{}", path.display())),
                    Err(e) => report(Err(e), window, cx),
                }
            })
            .icon(IconName::FileText),
        ]
    }

    fn fallback(&self, text: &str, _: &App) -> Vec<Command> {
        let Some(key) = api::link(text) else {
            return Vec::new();
        };
        vec![
            Command::new(
                "Reviews",
                format!("Submit {} for review", api::short(&key)),
                move |window, cx| start(&key, window, cx),
            )
            .icon(IconName::Github),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let list = Some("Reviews && !Input");
        let pr = Some("Pr && !Input");
        vec![
            KeyBinding::new("enter", OpenPr, list),
            KeyBinding::new("n", NewReview, list),
            KeyBinding::new("o", OpenOnGitHub, list),
            KeyBinding::new("r", Again, list),
            KeyBinding::new("x", Forget, list),
            KeyBinding::new("s", Submit, pr),
            KeyBinding::new("a", Approve, pr),
            KeyBinding::new("m", Amend, pr),
            KeyBinding::new("e", Edit, pr),
            KeyBinding::new("r", Again, pr),
            KeyBinding::new("x", Forget, pr),
            KeyBinding::new("o", OpenOnGitHub, pr),
            KeyBinding::new("space", ToggleComment, pr),
            KeyBinding::new("1", ShowSummary, pr),
            KeyBinding::new("2", ShowComments, pr),
            KeyBinding::new("3", ShowActivity, pr),
            KeyBinding::new("j", NextComment, pr),
            KeyBinding::new("k", PrevComment, pr),
            KeyBinding::new("down", NextComment, pr),
            KeyBinding::new("up", PrevComment, pr),
        ]
    }
}
