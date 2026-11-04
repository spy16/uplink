mod list;
mod pr;

use gpui::{App, KeyBinding, Window, actions, prelude::*};
use gpui_kit::component::IconName;
use uplink_api::Event;
use uplink_ui::{
    AnyScreen, Command, Page, Route, UiPlugin, ctx, navigate, prompt_described, report,
};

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

fn pr_route(key: &str) -> Route {
    Route::new(ID, format!("pr/{key}"))
}

/// Hands `prs` to one reviewer session with `note`, or finds them under
/// review, and shows the first.
fn start(prs: &[String], note: &str, window: &mut Window, cx: &mut App) {
    let host = ctx::host(cx);
    match api::review(&host, &ctx::workspace(cx), prs, note) {
        Ok((r, _)) => {
            if let Some(p) = r.prs.first() {
                navigate(pr_route(&p.key), window, cx);
            }
        }
        Err(e) => report(Err(e), window, cx),
    }
}

/// Asks for PRs and a note for the reviewer, and reviews them together.
fn new_review(window: &mut Window, cx: &mut App) {
    prompt_described(
        "Review PRs",
        "PR links, or owner/repo#n, separated by spaces",
        "What the reviewer should know (optional)",
        |prs, note, window, cx| {
            let prs: Vec<String> = prs.split_whitespace().map(str::to_string).collect();
            start(&prs, &note, window, cx);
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
        let key = route.path.strip_prefix("pr/")?.to_string();
        Some(Box::new(cx.new(|cx| PrScreen::new(key, cx))))
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        vec![
            Command::new("Go to", "Reviews", |window, cx| {
                navigate(list_route(), window, cx)
            })
            .icon(IconName::Github),
            Command::new("Reviews", "Review PRs…", new_review).icon(IconName::Github),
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
                move |window, cx| start(std::slice::from_ref(&key), "", window, cx),
            )
            .icon(IconName::Github),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let list = Some("Reviews && !Input");
        let pr = Some("Pr && !Input && !Terminal");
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
            KeyBinding::new("3", ShowSession, pr),
            KeyBinding::new("t", ShowSession, pr),
            KeyBinding::new("ctrl-1", ShowSummary, Some("Pr")),
            KeyBinding::new("ctrl-2", ShowComments, Some("Pr")),
            KeyBinding::new("ctrl-3", ShowSession, Some("Pr")),
            KeyBinding::new("]", NextPr, pr),
            KeyBinding::new("[", PrevPr, pr),
            KeyBinding::new("j", NextComment, pr),
            KeyBinding::new("k", PrevComment, pr),
            KeyBinding::new("down", NextComment, pr),
            KeyBinding::new("up", PrevComment, pr),
        ]
    }
}
