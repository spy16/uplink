use std::collections::BTreeSet;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, ScrollHandle,
    SharedString, Task, Window, actions, div, prelude::*, px, rgb,
};
use gpui_kit::component::{Icon, IconName};
use sha2::{Digest, Sha256};
use uplink_api::core::github::LineComment;
use uplink_api::core::review::Comment;
use uplink_api::core::time;
use uplink_ui::list::{List, Row, Section as ListSection};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, appearance, ctx, fmt, navigate,
    prompt, report, theme, toast, unit_route,
};

use crate::api::{self, ID, PrView, Section};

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

const RULE_NAME_WIDTH: f32 = 150.;
/// The PR page's children before the first comment: the summary, the rules
/// and the comments' heading.
const COMMENTS_FROM: usize = 3;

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
        let list = cx.new(List::new);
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
        let section = |title: &str, color: u32, s: Section| ListSection {
            title: title.to_string().into(),
            color: Some(gpui::rgb(color).into()),
            aside: None,
            rows: self
                .prs
                .iter()
                .filter(|p| p.section() == s)
                .cloned()
                .map(Item)
                .collect(),
        };
        let sections = vec![
            section("Ready to approve", theme::GREEN, Section::Ready),
            section("Needs you", theme::ORANGE, Section::NeedsYou),
            section("Pre-reviewing", theme::ACCENT, Section::PreReviewing),
        ];
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<&PrView> {
        let key = self.list.read(cx).selected()?;
        self.prs.iter().find(|p| &p.key == key)
    }

    fn count(&self, s: Section) -> usize {
        self.prs.iter().filter(|p| p.section() == s).count()
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.selected(cx) else { return };
        if p.section() != Section::Ready {
            return report(
                Err(anyhow::anyhow!("{} needs you: open it first", p.key)),
                window,
                cx,
            );
        }
        let key = p.key.clone();
        let host = ctx::host(cx);
        match api::approve(&host, &ctx::workspace(cx), &key, &[]) {
            Ok(()) => toast(format!("Approved {}", api::short(&key)), window, cx),
            Err(e) => report(Err(e), window, cx),
        }
        self.reload(cx);
    }

    fn review_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected(cx).map(|p| p.key.clone()) else {
            return;
        };
        let host = ctx::host(cx);
        report(api::hand(&host, &ctx::workspace(cx), &[&key]), window, cx);
        self.reload(cx);
    }

    fn review_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let keys = api::unreviewed(&self.prs);
        report(api::hand(&host, &ctx::workspace(cx), &keys), window, cx);
        self.reload(cx);
    }
}

impl Screen for ReviewsScreen {
    fn title(&self, _: &App) -> SharedString {
        "Reviews".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        if self.prs.is_empty() {
            return vec![Span::text("nothing waiting on your review")];
        }
        let lane = &appearance::get(cx).base.lane;
        vec![
            Span::dot(
                lane.ready.0,
                format!("{} ready", self.count(Section::Ready)),
            ),
            Span::dot(
                lane.needs_you.0,
                format!("{} need you", self.count(Section::NeedsYou)),
            ),
            Span::dot(
                lane.working.0,
                format!("{} pre-reviewing", self.count(Section::PreReviewing)),
            ),
        ]
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("↵", "Open"),
            Hint::new("J K", "Move"),
            Hint::new("A", "Approve"),
            Hint::new("R", "Review again"),
            Hint::new("⇧R", "Review all"),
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
                if let Some(p) = this.selected(cx) {
                    navigate(pr_route(&p.key), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Approve, w, cx| this.approve(w, cx)))
            .on_action(cx.listener(|this, _: &ReviewAgain, w, cx| this.review_again(w, cx)))
            .on_action(cx.listener(|this, _: &ReviewAll, w, cx| this.review_all(w, cx)))
            .on_action(cx.listener(|this, _: &OpenOnGitHub, _, cx| {
                if let Some(url) = this.selected(cx).map(|p| p.url.clone()) {
                    cx.open_url(&url);
                }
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
        let (good, bad) = if selected {
            (theme::TEXT_STRONG, theme::TEXT_STRONG)
        } else {
            (theme::GREEN, theme::ORANGE)
        };
        let section = p.section();
        let mut facts: Vec<AnyElement> = Vec::new();
        match (section, &p.review) {
            (Section::Ready, Some(r)) => {
                facts.extend(
                    r.rules
                        .iter()
                        .map(|rule| mark(true, &rule.name, good, muted)),
                );
            }
            (Section::NeedsYou, Some(r)) => {
                if let Some(m) = &r.manual {
                    facts.push(text(format!("always mine: {m}"), bad));
                }
                facts.extend(
                    r.rules
                        .iter()
                        .filter(|rule| !rule.ok)
                        .map(|rule| mark(false, &rule.name, bad, muted)),
                );
                let passed = r.rules.iter().filter(|rule| rule.ok).count();
                if passed > 0 {
                    facts.push(text(format!("{passed} pass"), muted));
                }
            }
            (Section::NeedsYou, None) => facts.push(text("result unreadable".into(), bad)),
            _ => facts.push(text(format!("{} · by {}", p.waiting(), p.author), muted)),
        }
        if section != Section::PreReviewing {
            let n = p.review.as_ref().map_or(0, |r| r.comments.len());
            if n > 0 {
                let noun = if n == 1 { "comment" } else { "comments" };
                facts.push(text(format!("{n} {noun}"), muted));
            }
        }
        let summary = p.summary().1;
        div()
            .size_full()
            .px(px(12.))
            .py(px(2.))
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(3.))
                    .px(px(12.))
                    .rounded(px(7.))
                    .when(selected, |el| el.bg(rgb(theme::SELECTION)))
                    .child(
                        div()
                            .flex()
                            .gap(px(16.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(rgb(title))
                                    .child(p.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(rgb(muted))
                                    .child(api::short(&p.key).to_string()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .text_size(px(11.))
                            .text_color(rgb(muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .overflow_hidden()
                                    .children(facts)
                                    .when(
                                        section != Section::PreReviewing && !summary.is_empty(),
                                        |el| {
                                            el.child(div().flex_shrink_0().child("·")).child(
                                                div().flex_1().min_w_0().truncate().child(summary),
                                            )
                                        },
                                    ),
                            )
                            .child(div().flex_shrink_0().child(p.size())),
                    ),
            )
            .into_any_element()
    }
}

// ===========================================================================
// One PR
// ===========================================================================

struct PrScreen {
    key: String,
    pr: Option<PrView>,
    error: Option<SharedString>,
    /// The highlighted comment.
    at: Option<usize>,
    /// Comments left out of your review, by index.
    dropped: BTreeSet<usize>,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
    _events: Task<()>,
}

impl PrScreen {
    fn new(key: String, cx: &mut Context<Self>) -> Self {
        let events = ctx::subscribe(cx, |this: &mut Self, event, cx| {
            if ctx::concerns(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            key,
            pr: None,
            error: None,
            at: None,
            dropped: BTreeSet::new(),
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    /// A new result for a new head resets what was kept.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        match api::pr(&host, &ctx::workspace(cx), &self.key) {
            Ok(pr) => {
                let head = |p: &PrView| p.review.as_ref().map(|r| r.head.clone());
                if self.pr.as_ref().map(head) != Some(head(&pr)) {
                    self.dropped.clear();
                    self.at = None;
                }
                self.pr = Some(pr);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    fn comments(&self) -> &[Comment] {
        self.pr
            .as_ref()
            .and_then(|p| p.review.as_ref())
            .map_or(&[], |r| &r.comments)
    }

    fn kept(&self) -> Vec<LineComment> {
        self.comments()
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.dropped.contains(i))
            .map(|(_, c)| LineComment {
                path: c.path.clone(),
                line: c.line,
                body: c.body.clone(),
            })
            .collect()
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.comments().len();
        if n == 0 {
            return;
        }
        let at = match self.at {
            Some(at) => (at as isize + delta).clamp(0, n as isize - 1) as usize,
            None => 0,
        };
        self.at = Some(at);
        self.scroll.scroll_to_item(COMMENTS_FROM + at);
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.at
            && !self.dropped.remove(&at)
        {
            self.dropped.insert(at);
        }
        cx.notify();
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let kept = self.kept();
        match api::approve(&host, &ctx::workspace(cx), &self.key, &kept) {
            Ok(()) => {
                toast(format!("Approved {}", api::short(&self.key)), window, cx);
                navigate(list_route(), window, cx);
            }
            Err(e) => report(Err(e), window, cx),
        }
    }

    fn request_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        let kept = self.kept();
        prompt(
            format!("Request changes on {}", api::short(&key)),
            "What needs to change?",
            move |body, window, cx| {
                let host = ctx::host(cx);
                match api::request_changes(&host, &ctx::workspace(cx), &key, &body, &kept) {
                    Ok(()) => {
                        toast(
                            format!("Changes requested on {}", api::short(&key)),
                            window,
                            cx,
                        );
                        navigate(list_route(), window, cx);
                    }
                    Err(e) => report(Err(e), window, cx),
                }
            },
            window,
            cx,
        );
    }

    fn review_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        report(
            api::hand(&host, &ctx::workspace(cx), &[&self.key]),
            window,
            cx,
        );
        self.reload(cx);
    }

    /// The highlighted comment's line on GitHub, else the PR.
    fn open_on_github(&mut self, cx: &mut Context<Self>) {
        let Some(pr) = &self.pr else { return };
        let url = match self.at.and_then(|at| self.comments().get(at)) {
            Some(c) => format!("{}/files#diff-{}R{}", pr.url, hex(&c.path), c.line),
            None => pr.url.clone(),
        };
        cx.open_url(&url);
    }

    fn summary(&self, pr: &PrView) -> impl IntoElement {
        let (label, text) = pr.summary();
        let files = pr.review.as_ref().map(|r| r.files).filter(|&f| f > 0);
        let mut facts: Vec<String> = files
            .map(|f| format!("{f} file{}", if f == 1 { "" } else { "s" }))
            .into_iter()
            .collect();
        facts.push(pr.size());
        facts.push(match pr.checks.as_deref() {
            Some(c) => format!("checks {c}"),
            None => "no checks".into(),
        });
        block(label, Some(facts.join(" · "))).child(div().text_color(rgb(theme::TEXT)).child(
            if text.is_empty() {
                "No description.".to_string()
            } else {
                text
            },
        ))
    }

    fn rules(&self, pr: &PrView) -> impl IntoElement {
        let review = pr.review.as_ref();
        let pending = pr.section() == Section::PreReviewing;
        let mut el = block("Rules", None);
        if pending {
            let note = match review {
                Some(r) => format!(
                    "{}… the result from {} is for an older commit",
                    capitalise(pr.waiting()),
                    &r.head[..r.head.len().min(7)]
                ),
                None => format!("{}…", capitalise(pr.waiting())),
            };
            el = el.child(div().text_color(rgb(theme::ACCENT)).child(note));
        }
        if let Some(e) = &pr.unreadable {
            el = el.child(
                div()
                    .text_color(rgb(theme::ORANGE))
                    .child(format!("The reviewer's result would not read: {e}")),
            );
        }
        let Some(r) = review else { return el };
        if let Some(m) = &r.manual {
            el = el.child(rule_line(
                Icon::new(IconName::CircleX).text_color(rgb(theme::ORANGE)),
                "Always mine",
                m,
                theme::ORANGE,
                pending,
            ));
        }
        el.children(r.rules.iter().map(|rule| {
            let (icon, color) = if rule.ok {
                (IconName::Check, theme::GREEN)
            } else {
                (IconName::Close, theme::ORANGE)
            };
            rule_line(
                Icon::new(icon).text_color(rgb(color)),
                &rule.name,
                &rule.note,
                theme::TEXT,
                pending,
            )
        }))
    }

    fn comment(&self, ix: usize, c: &Comment, cx: &mut Context<Self>) -> AnyElement {
        let kept = !self.dropped.contains(&ix);
        let at = self.at == Some(ix);
        let blocking = c.severity == "blocking";
        let head = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(checkbox(kept))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::MONO)
                    .text_xs()
                    .text_color(rgb(if kept { theme::TEXT } else { theme::TEXT_MUTED }))
                    .child(format!("{}:{}", c.path, c.line)),
            )
            .when(!kept, |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("dropped"),
                )
            })
            .child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .text_size(px(11.))
                    .bg(rgb(if blocking {
                        theme::WARNING_BG
                    } else {
                        theme::CHIP
                    }))
                    .text_color(rgb(if blocking {
                        theme::WARNING_TEXT
                    } else {
                        theme::TEXT_MUTED
                    }))
                    .child(if blocking { "blocking" } else { "nit" }),
            );
        div()
            .id(("comment", ix))
            .mt(px(10.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(rgb(theme::TOOLBAR))
            .border_1()
            .border_color(rgb(if at { theme::ACCENT } else { theme::SEPARATOR }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.at = Some(ix);
                cx.notify();
            }))
            .child(head)
            .when(kept, |el| {
                el.child(
                    div()
                        .pl(px(26.))
                        .text_color(rgb(theme::TEXT))
                        .child(c.body.clone()),
                )
                .when(!c.excerpt.is_empty(), |el| el.child(excerpt(c)))
            })
            .into_any_element()
    }
}

impl Screen for PrScreen {
    fn title(&self, _: &App) -> SharedString {
        self.pr
            .as_ref()
            .map(|p| p.title.clone().into())
            .unwrap_or_else(|| self.key.clone().into())
    }

    fn subtitle(&self, _: &App) -> Vec<Span> {
        let Some(p) = self.pr.as_ref() else {
            return Vec::new();
        };
        let mut out = vec![
            Span::mono(p.key.clone()),
            Span::text(format!("· by {}", p.author)),
        ];
        if let Some(r) = &p.review {
            let ago = time::from_rfc3339(&r.reviewed_at).map(fmt::ago);
            out.push(Span::text(format!(
                "· reviewed {} at",
                ago.map_or("".into(), |a| format!("{a} ago"))
            )));
            out.push(Span::mono(r.head[..r.head.len().min(7)].to_string()));
        }
        out
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("A", "Approve"),
            Hint::new("C", "Request changes"),
            Hint::new("J K", "Comments"),
            Hint::new("Space", "Keep/drop"),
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
            .on_action(cx.listener(|this, _: &Approve, w, cx| this.approve(w, cx)))
            .on_action(cx.listener(|this, _: &RequestChanges, w, cx| this.request_changes(w, cx)))
            .on_action(cx.listener(|this, _: &ReviewAgain, w, cx| this.review_again(w, cx)))
            .on_action(cx.listener(|this, _: &OpenOnGitHub, _, cx| this.open_on_github(cx)))
            .on_action(cx.listener(|this, _: &NextComment, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &PrevComment, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &ToggleComment, _, cx| this.toggle(cx)));
        let Some(pr) = self.pr.clone() else {
            return root.child(
                div()
                    .p_4()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(self.error.clone().unwrap_or_default()),
            );
        };
        let comments: Vec<AnyElement> = self
            .comments()
            .to_vec()
            .iter()
            .enumerate()
            .map(|(i, c)| self.comment(i, c, cx))
            .collect();
        let n = comments.len();
        let aside = (n > 0).then(|| format!("{n} · {} in your review", n - self.dropped.len()));
        let quiet = n == 0 && pr.section() != Section::PreReviewing;
        root.child(
            div()
                .id("pr")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .px(px(24.))
                .pt(px(16.))
                .pb(px(32.))
                .child(self.summary(&pr))
                .child(self.rules(&pr))
                .child(block("Comments", aside).when(quiet, |el| {
                    el.child(
                        div()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Nothing to comment on."),
                    )
                }))
                .children(comments),
        )
    }
}

// ===========================================================================
// Pieces
// ===========================================================================

/// A section of the PR page: a small heading, `aside` on its right.
fn block(label: &str, aside: Option<String>) -> gpui::Div {
    div().pt(px(18.)).flex().flex_col().gap(px(6.)).child(
        div()
            .flex()
            .items_end()
            .pb(px(6.))
            .border_b_1()
            .border_color(rgb(theme::SEPARATOR))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(label.to_string()),
            )
            .children(aside.map(|a| div().text_xs().text_color(rgb(theme::TEXT_MUTED)).child(a))),
    )
}

fn rule_line(icon: Icon, name: &str, note: &str, color: u32, faded: bool) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .py(px(2.))
        .when(faded, |el| el.opacity(0.5))
        .child(icon.size_4())
        .child(
            div()
                .w(px(RULE_NAME_WIDTH))
                .flex_shrink_0()
                .truncate()
                .text_color(rgb(color))
                .child(name.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(note.to_string()),
        )
}

fn checkbox(on: bool) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .when(on, |el| {
            el.bg(rgb(theme::ACCENT))
                .border_color(rgb(theme::ACCENT))
                .child(
                    Icon::new(IconName::Check)
                        .size_3()
                        .text_color(rgb(theme::TEXT_STRONG)),
                )
        })
        .when(!on, |el| el.border_color(rgb(theme::CONTROL_EDGE)))
}

/// The lines around a comment, numbered, its own line marked.
fn excerpt(c: &Comment) -> impl IntoElement {
    let width = (c.excerpt_from as usize + c.excerpt.len())
        .to_string()
        .len();
    div()
        .ml(px(26.))
        .py(px(6.))
        .rounded(px(6.))
        .bg(rgb(theme::TERMINAL))
        .font_family(theme::MONO)
        .text_xs()
        .children(c.excerpt.iter().enumerate().map(|(i, line)| {
            let n = c.excerpt_from as usize + i;
            let here = n == c.line as usize;
            div()
                .flex()
                .px(px(10.))
                .when(here, |el| el.bg(rgb(theme::WARNING_BG)))
                .child(
                    div()
                        .flex_shrink_0()
                        .pr(px(12.))
                        .text_color(rgb(if here {
                            theme::WARNING_TEXT
                        } else {
                            theme::GRAY
                        }))
                        .child(format!("{n:>width$}")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(0xc7c7cc))
                        .child(line.replace('\t', "    ")),
                )
        }))
}

/// A rule name with its check or cross.
fn mark(ok: bool, name: &str, color: u32, label: u32) -> AnyElement {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(3.))
        .child(
            Icon::new(if ok { IconName::Check } else { IconName::Close })
                .size_3()
                .text_color(rgb(color)),
        )
        .child(div().text_color(rgb(label)).child(name.to_string()))
        .into_any_element()
}

fn text(s: String, color: u32) -> AnyElement {
    div()
        .flex_shrink_0()
        .text_color(rgb(color))
        .child(s)
        .into_any_element()
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// GitHub anchors a file in a PR's diff by the SHA-256 of its path.
fn hex(path: &str) -> String {
    Sha256::digest(path.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
