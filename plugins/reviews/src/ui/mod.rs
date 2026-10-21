mod list;
mod pr;

use gpui::{App, KeyBinding, Window, actions, prelude::*};
use gpui_kit::component::IconName;
use uplink_ui::{AnyScreen, Command, Page, Route, UiPlugin, ctx, navigate, report, unit_route};

use crate::api::{self, ID};
use list::ReviewsScreen;
use pr::PrScreen;

actions!(
    reviews,
    [
        OpenPr,
        ReviewAgain,
        ReviewAll,
        Approve,
        RequestChanges,
        OpenOnGitHub,
        NextComment,
        PrevComment,
        ToggleComment,
    ]
);

pub struct ReviewsUi;

fn list_route() -> Route {
    Route::new(ID, "list")
}

fn pr_route(key: &str) -> Route {
    Route::new(ID, format!("pr/{key}"))
}

impl UiPlugin for ReviewsUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        let live = api::reviewer_live(&ctx::host(cx), &ctx::workspace(cx));
        vec![
            Page {
                route: list_route(),
                title: "Reviews".into(),
                icon: IconName::Github,
                pinned: false,
                badge: None,
                live: None,
            },
            Page {
                route: unit_route(api::reviewer_slug()),
                title: "reviews".into(),
                icon: IconName::Bot,
                pinned: true,
                badge: None,
                live: Some(live),
            },
        ]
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

    fn bindings(&self) -> Vec<KeyBinding> {
        let list = Some("Reviews && !Input");
        let pr = Some("Pr && !Input");
        vec![
            KeyBinding::new("enter", OpenPr, list),
            KeyBinding::new("a", Approve, list),
            KeyBinding::new("o", OpenOnGitHub, list),
            KeyBinding::new("r", ReviewAgain, list),
            KeyBinding::new("shift-r", ReviewAll, list),
            KeyBinding::new("a", Approve, pr),
            KeyBinding::new("c", RequestChanges, pr),
            KeyBinding::new("o", OpenOnGitHub, pr),
            KeyBinding::new("r", ReviewAgain, pr),
            KeyBinding::new("space", ToggleComment, pr),
            KeyBinding::new("j", NextComment, pr),
            KeyBinding::new("k", PrevComment, pr),
            KeyBinding::new("down", NextComment, pr),
            KeyBinding::new("up", PrevComment, pr),
        ]
    }
}
