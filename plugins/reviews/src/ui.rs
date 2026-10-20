use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, SharedString, Task,
    Window, actions, div, prelude::*, px, rgb,
};
use gpui_kit::component::IconName;
use uplink_ui::list::{List, Row, Section};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, UiPlugin, ctx, navigate, prompt, report, theme,
    unit_route,
};

use crate::api::{self, ID, PrView, Stage};

actions!(
    reviews,
    [OpenPr, Hand, HandAll, Approve, RequestChanges, OpenOnGitHub]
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

    fn pages(&self, _: &App) -> Vec<Page> {
        vec![
            Page {
                route: list_route(),
                title: "Reviews".into(),
                icon: IconName::Github,
                pinned: false,
            },
            Page {
                route: unit_route(api::reviewer_slug()),
                title: "reviews".into(),
                icon: IconName::Bot,
                pinned: true,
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
            }),
            Command::new(
                "Reviews",
                "Hand every new PR to the reviewer",
                |window, cx| {
                    let host = ctx::host(cx);
                    report(api::hand(&host, &ctx::workspace(cx), &[]), window, cx);
                },
            ),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let list = Some("Reviews && !Input");
        let pr = Some("Pr && !Input");
        vec![
            KeyBinding::new("enter", OpenPr, list),
            KeyBinding::new("r", Hand, list),
            KeyBinding::new("shift-r", HandAll, list),
            KeyBinding::new("a", Approve, pr),
            KeyBinding::new("c", RequestChanges, pr),
            KeyBinding::new("o", OpenOnGitHub, pr),
        ]
    }
}

// ===========================================================================
// The list
// ===========================================================================

struct ReviewsScreen {
    list: Entity<List<Item>>,
    prs: Vec<PrView>,
    _events: Task<()>,
}

struct Item(PrView);

impl ReviewsScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| List::new(px(52.), cx));
        let events = ctx::subscribe(cx, |this, event, cx| {
            if ctx::concerns(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            list,
            prs: Vec::new(),
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        self.prs = api::list(&host, &ctx::workspace(cx)).unwrap_or_default();
        let section = |title: &str, color: u32, stage: Stage| Section {
            title: title.to_string().into(),
            color: Some(color),
            rows: self
                .prs
                .iter()
                .filter(|p| p.stage == stage)
                .cloned()
                .map(Item)
                .collect(),
        };
        let sections = vec![
            section("Needs you", theme::ORANGE, Stage::NeedsYou),
            section("New", theme::ORANGE, Stage::New),
            section("Reviewing", theme::ACCENT, Stage::Reviewing),
            section("Done", theme::GRAY, Stage::Done),
        ];
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<String> {
        self.list.read(cx).selected().cloned()
    }
}

impl Screen for ReviewsScreen {
    fn title(&self, _: &App) -> SharedString {
        "Reviews".into()
    }

    fn subtitle(&self, _: &App) -> Option<SharedString> {
        let waiting = self.prs.iter().filter(|p| p.stage != Stage::Done).count();
        Some(format!("{waiting} waiting on your review").into())
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("↵", "Open"),
            Hint::new("J K", "Move"),
            Hint::new("R", "Hand to reviewer"),
            Hint::new("⇧R", "Hand all new"),
        ]
    }
}

impl Focusable for ReviewsScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle()
    }
}

impl Render for ReviewsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Reviews")
            .size_full()
            .pt_2()
            .on_action(cx.listener(|this, _: &OpenPr, window, cx| {
                if let Some(key) = this.selected(cx) {
                    navigate(pr_route(&key), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Hand, window, cx| {
                if let Some(key) = this.selected(cx) {
                    let host = ctx::host(cx);
                    report(api::hand(&host, &ctx::workspace(cx), &[&key]), window, cx);
                    this.reload(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &HandAll, window, cx| {
                let host = ctx::host(cx);
                report(api::hand(&host, &ctx::workspace(cx), &[]), window, cx);
                this.reload(cx);
            }))
            .when(self.prs.is_empty(), |el| {
                el.child(
                    div().p_4().text_color(rgb(theme::TEXT_MUTED)).child(
                        "Nothing waiting on your review. GitHub is asked every few minutes.",
                    ),
                )
            })
            .child(self.list.clone())
    }
}

impl Row for Item {
    type Id = String;

    fn id(&self) -> String {
        self.0.key.clone()
    }

    fn render(&self, selected: bool, _: &mut Window, _: &mut App) -> AnyElement {
        let p = &self.0;
        let (title, muted) = if selected {
            (theme::TEXT_STRONG, theme::TEXT_ON_SELECTION)
        } else {
            (theme::TEXT, theme::TEXT_MUTED)
        };
        let context = p
            .verdict
            .clone()
            .unwrap_or_else(|| format!("by {}", p.author));
        div()
            .size_full()
            .px(px(12.))
            .py(px(2.))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .px(px(12.))
                    .rounded(px(7.))
                    .when(selected, |el| el.bg(rgb(theme::SELECTION)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(title))
                                    .child(p.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(muted))
                                    .child(context),
                            ),
                    )
                    .child(
                        div()
                            .w(px(200.))
                            .truncate()
                            .text_xs()
                            .text_color(rgb(muted))
                            .child(p.key.clone()),
                    )
                    .child(
                        div()
                            .w(px(70.))
                            .text_xs()
                            .text_color(rgb(checks_color(p.checks.as_deref(), muted)))
                            .children(p.checks.clone()),
                    ),
            )
            .into_any_element()
    }
}

fn checks_color(checks: Option<&str>, otherwise: u32) -> u32 {
    match checks {
        Some("passing") => theme::GREEN,
        Some("failing") => theme::ORANGE,
        _ => otherwise,
    }
}

// ===========================================================================
// One PR
// ===========================================================================

struct PrScreen {
    key: String,
    pr: Option<PrView>,
    diff: Option<String>,
    error: Option<SharedString>,
    focus_handle: FocusHandle,
}

impl PrScreen {
    fn new(key: String, cx: &mut Context<Self>) -> Self {
        let host = ctx::host(cx);
        let ws = ctx::workspace(cx);
        let mut screen = Self {
            pr: None,
            diff: None,
            error: None,
            focus_handle: cx.focus_handle(),
            key,
        };
        match api::pr(&host, &ws, &screen.key) {
            Ok(pr) => screen.pr = Some(pr),
            Err(e) => screen.error = Some(format!("{e:#}").into()),
        }
        // gh is slow next to a frame; the diff arrives when it arrives.
        let key = screen.key.clone();
        let ws = ws.to_string();
        cx.spawn(async move |this, cx| {
            let diff = cx
                .background_executor()
                .spawn(async move { api::diff(&host, &ws, &key) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match diff {
                    Ok(d) => this.diff = Some(d),
                    Err(e) => this.diff = Some(format!("No diff: {e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
        screen
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        report(
            api::approve(&host, &ctx::workspace(cx), &self.key),
            window,
            cx,
        );
    }

    fn request_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        prompt(
            format!("Request changes on {key}"),
            "What needs to change?",
            move |body, window, cx| {
                let host = ctx::host(cx);
                report(
                    api::request_changes(&host, &ctx::workspace(cx), &key, &body),
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn open_on_github(&mut self, cx: &mut Context<Self>) {
        if let Some(pr) = &self.pr {
            cx.open_url(&pr.url);
        }
    }
}

impl Screen for PrScreen {
    fn title(&self, _: &App) -> SharedString {
        self.pr
            .as_ref()
            .map(|p| p.title.clone().into())
            .unwrap_or_else(|| self.key.clone().into())
    }

    fn subtitle(&self, _: &App) -> Option<SharedString> {
        self.pr
            .as_ref()
            .map(|p| format!("{} · by {} · {}", p.key, p.author, p.state).into())
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("A", "Approve"),
            Hint::new("C", "Request changes"),
            Hint::new("O", "Open on GitHub"),
            Hint::new("⌘[", "Back"),
        ]
    }
}

impl Focusable for PrScreen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PrScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .key_context("Pr")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &Approve, w, cx| this.approve(w, cx)))
            .on_action(cx.listener(|this, _: &RequestChanges, w, cx| this.request_changes(w, cx)))
            .on_action(cx.listener(|this, _: &OpenOnGitHub, _, cx| this.open_on_github(cx)));
        let Some(pr) = self.pr.clone() else {
            return root.child(
                div()
                    .p_4()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(self.error.clone().unwrap_or_default()),
            );
        };
        let card = |label: &str, value: String, color: u32| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded(px(8.))
                .bg(rgb(theme::TOOLBAR))
                .border_1()
                .border_color(rgb(theme::SEPARATOR))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(label.to_string()),
                )
                .child(div().text_color(rgb(color)).child(value))
        };
        let verdict = pr.verdict.clone().unwrap_or_else(|| match pr.stage {
            Stage::New => "Not handed to the reviewer yet".into(),
            Stage::Reviewing => "Reviewer is on it".into(),
            _ => String::new(),
        });
        let verdict_color = if pr.stage == Stage::NeedsYou {
            theme::ORANGE
        } else {
            theme::TEXT
        };
        let checks = pr.checks.clone().unwrap_or_else(|| "no checks".into());
        let review = pr.review.clone().unwrap_or_else(|| "no reviews yet".into());
        let diff = self
            .diff
            .clone()
            .unwrap_or_else(|| "Loading the diff…".into());
        root.child(
            div()
                .flex()
                .gap_3()
                .p_4()
                .border_b_1()
                .border_color(rgb(theme::SEPARATOR))
                .child(card("Reviewer", verdict, verdict_color))
                .child(card(
                    "Checks",
                    checks.clone(),
                    checks_color(Some(&checks), theme::TEXT),
                ))
                .child(card("Review", review, theme::TEXT)),
        )
        .child(
            div()
                .id("diff")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .bg(rgb(theme::TERMINAL))
                .p_3()
                .font_family(theme::MONO)
                .text_xs()
                .children(diff.lines().map(|line| {
                    let (bg, fg) = match line.chars().next() {
                        Some('+') if !line.starts_with("+++") => (Some(0x14301c), 0xd7f5df),
                        Some('-') if !line.starts_with("---") => (Some(0x3a1619), 0xffd9db),
                        Some('@') => (None, theme::ACCENT),
                        _ if line.starts_with("diff ") => (None, theme::TEXT_STRONG),
                        _ => (None, 0xc7c7cc),
                    };
                    div()
                        .px_2()
                        .when_some(bg, |el, bg| el.bg(rgb(bg)))
                        .text_color(rgb(fg))
                        .child(if line.is_empty() {
                            " ".to_string()
                        } else {
                            line.to_string()
                        })
                })),
        )
    }
}
