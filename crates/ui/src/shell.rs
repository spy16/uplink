//! The window: sidebar, toolbar, the screen on show, the status bar, and
//! an overlay slot (palette, prompts). It knows plugins only through
//! [`UiPlugin`].

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    Action, AnyElement, AnyView, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    Global, IntoElement, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit,
    Pixels, SharedString, Stateful, Subscription, Task, WeakEntity, Window, actions, div, img,
    linear_color_stop, linear_gradient, point, prelude::*, px, relative,
};
use gpui_kit::component::{Icon, IconName};
use uplink_api::core::{control, store, time, workspace};
use uplink_api::{Lane, Row};

use crate::appearance::{
    self, Band, Mode, NavActive, Position, Side, SidebarStyle, Surface, TitleLayout, ToolbarMode,
};
use crate::browser::Browser;
use crate::help::Help;
use crate::tabs::{Standing, Tabs};
use crate::{AnyScreen, Page, Route, Status, UiPlugin, boards, ctx, unit_route, units, widgets};

actions!(
    shell,
    [
        OpenPalette,
        ToggleSidebar,
        Back,
        Forward,
        NextTab,
        PrevTab,
        CloseTab,
        ReopenTab,
        NextWorkspace,
        Dismiss,
        ToggleBrowser,
        ToggleMode,
        Page1,
        Page2,
        Page3,
        Page4,
        Page5,
        Page6
    ]
);

/// Shows the tab at this place, from 0.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = shell, no_json)]
struct ShowTab(usize);

/// The traffic lights' row at the top of the sidebar.
const TRAFFIC_LIGHTS_ROW: f32 = 26.;
/// The traffic lights' own height.
const TRAFFIC_LIGHTS_HEIGHT: f32 = 14.;
/// Room the traffic lights take when the sidebar is hidden.
const TRAFFIC_LIGHTS_WIDTH: f32 = 84.;
/// An icon's hit area in the rail.
const RAIL_BUTTON: f32 = 34.;
/// The browser pane's share of the window's width, at first and at most.
const BROWSER_WIDTH: f32 = 0.42;
const BROWSER_MAX: f32 = 0.8;
/// The narrowest the browser pane drags to.
const BROWSER_MIN: f32 = 320.;
/// The width of the grip on the browser pane's left edge.
const GRIP: f32 = 8.;
/// The open units, in the workspace's folder of machine state.
const TABS: &str = "tabs.state.json";
/// A tab, the widest it gets, and the least: its sign alone.
const TAB_HEIGHT: f32 = 28.;
const TAB_WIDTH: f32 = 200.;
const TAB_LEAST: f32 = 40.;

pub struct Shell {
    plugins: Rc<Vec<Rc<dyn UiPlugin>>>,
    /// The sidebar's entries, asked of the plugins when something changes.
    pages: Vec<Page>,
    screen: Option<Rc<dyn AnyScreen>>,
    route: Option<Route>,
    history: Vec<Route>,
    /// Where ⌘[ came back from, for ⌘].
    ahead: Vec<Route>,
    /// Each workspace's open units, by its name.
    tabs: HashMap<String, Tabs<Rc<dyn AnyScreen>>>,
    /// The tabs being written, one write after another.
    keeping: Option<Task<()>>,
    /// Where you left each workspace, by name.
    left: HashMap<String, Route>,
    sidebar: bool,
    overlay: Option<AnyView>,
    /// Each workspace's browser pane, from when it is first opened.
    panes: HashMap<SharedString, Entity<Browser>>,
    /// The workspaces whose pane is open. It shows on a unit, and on another
    /// screen only for a page opened there, until the screen changes.
    browsing: HashSet<SharedString>,
    loose: Option<SharedString>,
    /// The browser pane's share of the window's width.
    browser_width: f32,
    /// While the pane's edge is dragged: where the drag began, and the
    /// pane's width then.
    resizing: Option<(Pixels, Pixels)>,
    focus_handle: FocusHandle,
    _front: Subscription,
    _system: Subscription,
}

/// The shell, for helpers called from anywhere in the app.
struct Nav(WeakEntity<Shell>);

impl Global for Nav {}

/// Every plugin, the core first.
#[derive(Clone)]
pub struct Plugins(pub Rc<Vec<Rc<dyn UiPlugin>>>);

impl Global for Plugins {}

impl Shell {
    pub fn new(
        plugins: Rc<Vec<Rc<dyn UiPlugin>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.set_global(Nav(cx.entity().downgrade()));
        cx.set_global(Plugins(plugins.clone()));
        cx.set_global(widgets::Front(window.is_window_active()));
        let front = cx.observe_window_activation(window, |_, window, cx| {
            cx.set_global(widgets::Front(window.is_window_active()));
            window.refresh();
        });
        let system = cx.observe_window_appearance(window, |_, _, cx| {
            appearance::follow_system(cx);
        });
        let mut shell = Self {
            pages: plugins
                .iter()
                .filter(|p| ctx::on(p.id(), cx))
                .flat_map(|p| p.pages(cx))
                .collect(),
            plugins,
            screen: None,
            route: None,
            history: Vec::new(),
            ahead: Vec::new(),
            tabs: HashMap::new(),
            keeping: None,
            left: HashMap::new(),
            sidebar: true,
            overlay: None,
            panes: HashMap::new(),
            browsing: HashSet::new(),
            loose: None,
            browser_width: BROWSER_WIDTH,
            resizing: None,
            focus_handle: cx.focus_handle(),
            _front: front,
            _system: system,
        };
        if let Some(first) = shell.pages.first().cloned() {
            shell.open(first.route, false, window, cx);
        }
        shell
    }

    pub fn bindings() -> Vec<KeyBinding> {
        vec![
            KeyBinding::new("cmd-k", OpenPalette, None),
            KeyBinding::new("cmd-b", ToggleSidebar, None),
            KeyBinding::new("cmd-[", Back, None),
            KeyBinding::new("cmd-]", Forward, None),
            KeyBinding::new("cmd-{", PrevTab, None),
            KeyBinding::new("cmd-}", NextTab, None),
            KeyBinding::new("cmd-w", CloseTab, None),
            KeyBinding::new("cmd-shift-t", ReopenTab, None),
            KeyBinding::new("cmd-shift-w", NextWorkspace, None),
            KeyBinding::new("cmd-shift-b", ToggleBrowser, None),
            KeyBinding::new("cmd-shift-l", ToggleMode, None),
            KeyBinding::new("escape", Dismiss, Some("Overlay")),
            KeyBinding::new("escape", Dismiss, Some("Overlay > Input")),
            KeyBinding::new("cmd-1", Page1, None),
            KeyBinding::new("cmd-2", Page2, None),
            KeyBinding::new("cmd-3", Page3, None),
            KeyBinding::new("cmd-4", Page4, None),
            KeyBinding::new("cmd-5", Page5, None),
            KeyBinding::new("cmd-6", Page6, None),
        ]
        .into_iter()
        .chain((0..8).map(|i| KeyBinding::new(&format!("cmd-alt-{}", i + 1), ShowTab(i), None)))
        .collect()
    }

    fn refresh_pages(&mut self, cx: &mut Context<Self>) {
        self.pages = self
            .plugins
            .iter()
            .filter(|p| ctx::on(p.id(), cx))
            .flat_map(|p| p.pages(cx))
            .collect();
        // Control leads the pinned ones.
        let control = unit_route(control::NAME);
        self.pages.sort_by_key(|p| p.pinned && p.route != control);
        self.sweep(cx);
        cx.notify();
    }

    fn open(&mut self, route: Route, remember: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = self.page(&route, window, cx) else {
            return;
        };
        self.leave(window, cx);
        if let Some(previous) = self.route.take().filter(|r| remember && *r != route) {
            self.history.push(previous);
            self.ahead.clear();
        }
        screen.shown(true, window, cx);
        screen.focus(window, cx);
        self.screen = Some(screen.clone());
        if let Some(slug) = units::slug_of(&route) {
            self.tabs(cx).show(slug, screen, time::now_ms());
        }
        self.route = Some(route);
        self.loose = None;
        self.sweep(cx);
        self.keep_tabs(cx);
        self.follow(window, cx);
        cx.notify();
    }

    /// The screen of `route`: a unit's as you left it, if it has a tab.
    fn page(
        &mut self,
        route: &Route,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Rc<dyn AnyScreen>> {
        if let Some(slug) = units::slug_of(route)
            && let Some(page) = self.tabs(cx).page(slug)
        {
            return Some(page.clone());
        }
        let plugin = self.plugins.iter().find(|p| p.id() == route.plugin)?;
        plugin.clone().open(route, window, cx).map(Rc::from)
    }

    /// The screen on show goes out of sight.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(screen) = self.screen.take() {
            screen.shown(false, window, cx);
            if let Some(slug) = self.route.as_ref().and_then(units::slug_of) {
                let slug = slug.to_string();
                self.tabs(cx).show(&slug, screen, time::now_ms());
            }
        }
    }

    /// The tabs of the workspace on show.
    fn tabs(&mut self, cx: &App) -> &mut Tabs<Rc<dyn AnyScreen>> {
        let path = tabs_path(cx);
        self.tabs
            .entry(ctx::workspace(cx).to_string())
            .or_insert_with(|| path.map_or_else(Tabs::default, |p| Tabs::load(&p)))
    }

    fn keep_tabs(&mut self, cx: &mut Context<Self>) {
        let (Some(path), body) = (tabs_path(cx), self.tabs(cx).json()) else {
            return;
        };
        let before = self.keeping.take();
        self.keeping = Some(cx.background_executor().spawn(async move {
            if let Some(before) = before {
                before.await;
            }
            if let Err(e) = store::write(&path, &body) {
                eprintln!("uplink: {e}");
            }
        }));
    }

    /// Lets go of the tabs that are over.
    fn sweep(&mut self, cx: &mut Context<Self>) {
        let board = boards::get(cx);
        if board.sections.is_empty() {
            return;
        }
        let here = self.route.as_ref().and_then(units::slug_of);
        let here = here.map(str::to_string);
        let swept = self.tabs(cx).sweep(time::now_ms(), |t| {
            if here.as_ref() == Some(&t.slug) {
                return Standing::Busy;
            }
            let row = row_of(&board, &t.slug);
            match row {
                _ if t.slug == control::NAME => Standing::Pinned,
                None => Standing::Gone,
                Some(r) if r.pinned => Standing::Pinned,
                Some(r) if r.lane == Lane::Deferred => Standing::Gone,
                Some(r) if r.working || r.asking => Standing::Busy,
                Some(_) if t.page.as_ref().is_some_and(|p| p.busy(cx)) => Standing::Busy,
                Some(_) => Standing::Idle,
            }
        });
        if swept {
            self.keep_tabs(cx);
        }
    }

    /// The units in the strip, left to right: a pinned one has its place in
    /// the sidebar.
    fn strip(&self, cx: &App) -> Vec<String> {
        let board = boards::get(cx);
        let pinned =
            |slug: &str| slug == control::NAME || row_of(&board, slug).is_some_and(|r| r.pinned);
        self.tabs
            .get(&*ctx::workspace(cx))
            .into_iter()
            .flat_map(|t| t.iter())
            .filter(|t| !pinned(&t.slug))
            .map(|t| t.slug.clone())
            .collect()
    }

    fn show_tab(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(slug) = self.strip(cx).get(n) {
            self.open(unit_route(slug), true, window, cx);
        }
    }

    /// The tab beside the one on show, around the ends.
    fn step_tab(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let strip = self.strip(cx);
        let here = self.route.as_ref().and_then(units::slug_of);
        let at = here.and_then(|h| strip.iter().position(|s| s == h));
        let n = strip.len() as isize;
        if n > 0 {
            let from = at.map_or(if by > 0 { -1 } else { n }, |i| i as isize);
            self.show_tab((from + by).rem_euclid(n) as usize, window, cx);
        }
    }

    /// Closes a unit's tab. Its agent goes on; what ran in its shell ends.
    fn close_tab(&mut self, slug: &str, window: &mut Window, cx: &mut Context<Self>) {
        let strip = self.strip(cx);
        let Some(at) = strip.iter().position(|s| s == slug) else {
            return;
        };
        if self.route.as_ref().and_then(units::slug_of) == Some(slug) {
            let beside = strip.get(at + 1).or(at.checked_sub(1).map(|i| &strip[i]));
            let next = match beside {
                Some(slug) => Some(unit_route(slug)),
                None => self.pages.first().map(|p| p.route.clone()),
            };
            if let Some(next) = next {
                self.open(next, false, window, cx);
            }
        }
        self.tabs(cx).close(slug);
        self.keep_tabs(cx);
        cx.notify();
    }

    /// Whether the workspace's pane shows on the screen on show.
    fn showing(&self, cx: &App) -> bool {
        let workspace = ctx::workspace(cx);
        self.browsing.contains(&workspace)
            && (self.loose.as_ref() == Some(&workspace)
                || self.screen.as_ref().is_some_and(|s| s.unit(cx).is_some()))
    }

    /// Shows the brief of the unit on show in the workspace's open pane,
    /// unless the pane shows a page of its own.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = ctx::workspace(cx);
        if !self.browsing.contains(&workspace) {
            return;
        }
        let Some(slug) = self.screen.as_ref().and_then(|s| s.unit(cx)) else {
            return;
        };
        let Some(root) = ctx::host(cx)
            .workspaces()
            .into_iter()
            .find(|w| *w.name == *workspace)
            .map(|w| w.root)
        else {
            return;
        };
        let brief = root.join("units").join(slug).join("README.md");
        self.pane(window, cx)
            .update(cx, |b, cx| b.brief(&brief, window, cx));
    }

    fn open_page(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let main: Vec<Page> = self.pages.iter().filter(|p| !p.pinned).cloned().collect();
        if let Some(page) = main.into_iter().nth(n) {
            self.open(page.route, true, window, cx);
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(route) = self.history.pop() {
            self.ahead.extend(self.route.clone());
            self.open(route, false, window, cx);
        }
    }

    fn forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(route) = self.ahead.pop() {
            self.history.extend(self.route.clone());
            self.open(route, false, window, cx);
        }
    }

    fn set_overlay(&mut self, view: Option<AnyView>, window: &mut Window, cx: &mut Context<Self>) {
        let closing = view.is_none();
        self.overlay = view;
        if closing && let Some(screen) = &self.screen {
            screen.focus(window, cx);
        }
        cx.notify();
    }

    /// The keys overlay, for the screen on show.
    fn keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hints = self
            .screen
            .as_ref()
            .map(|s| s.hints(cx))
            .unwrap_or_default();
        let help = cx.new(|cx| Help::new(hints, cx));
        let focus = help.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.set_overlay(Some(help.into()), window, cx);
    }

    fn next_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = ctx::host(cx).workspaces();
        let current = ctx::workspace(cx);
        let at = all.iter().position(|w| *w.name == *current).unwrap_or(0);
        if let Some(next) = all.get((at + 1) % all.len().max(1)) {
            self.switch_to(next.name.clone().into(), window, cx);
        }
    }

    /// The workspace's browser pane, made on first use.
    fn pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Browser> {
        let workspace = ctx::workspace(cx);
        self.panes
            .entry(workspace.clone())
            .or_insert_with(|| cx.new(|cx| Browser::new(workspace, window, cx)))
            .clone()
    }

    /// Shows workspace `name` on the screen you last left it on; else the
    /// page on show, if it has one; else its first page.
    fn switch_to(&mut self, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(window, cx);
        let was = self.route.take();
        if let Some(route) = was.clone() {
            self.left.insert(ctx::workspace(cx).to_string(), route);
        }
        ctx::set_workspace(name.clone(), cx);
        self.refresh_pages(cx);
        self.history.clear();
        self.ahead.clear();
        let page = |r: &Route| self.pages.iter().any(|p| p.route == *r);
        let route = self
            .left
            .get(&*name)
            .cloned()
            .or_else(|| was.filter(page))
            .or_else(|| self.pages.first().map(|p| p.route.clone()));
        if let Some(route) = route {
            self.open(route, false, window, cx);
        }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let l = &a.frame.layout;
        let [top, right, bottom, left] = l.sidebar_padding;
        // A flush sidebar runs its rows edge to edge and pads inside them.
        let inner = if left == 0. { l.panel_padding_x } else { 10. };
        let margin = left.max(right).max(12.);
        let pages = self.pages.clone();
        let workspace = ctx::workspace(cx);
        let current = self.route.clone();
        let entry = |page: Page, shortcut: Option<String>, cx: &mut Context<Self>| {
            let selected = current
                .as_ref()
                .is_some_and(|r| r.plugin == page.route.plugin && r.path == page.route.path);
            let route = page.route.clone();
            let rows = &a.base.rows;
            let height = if page.pinned {
                rows.pinned_item.height
            } else {
                rows.nav_item.height
            };
            let edge_bar = a.frame.layout.nav_active == NavActive::EdgeBar;
            div()
                .id(SharedString::from(format!(
                    "page-{}-{}",
                    page.route.plugin, page.route.path
                )))
                .relative()
                .h(px(height))
                .px(px(inner))
                .flex()
                .items_center()
                .gap(px(10.))
                .when(!edge_bar, |el| el.rounded(px(a.frame.radius.control)))
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(a.base.text.secondary.alpha(0.74))
                .cursor_pointer()
                .hover(|el| el.bg(a.base.fill.hover.0))
                .when(selected, |el| {
                    el.bg(a.base.fill.raised.0)
                        .text_color(a.base.text.primary.0)
                        .when(edge_bar, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .bottom_0()
                                    .w(px(2.))
                                    .bg(a.accent.accent),
                            )
                        })
                })
                .child(page_icon(&page, a.base.icon.size, selected, &a))
                .when(page.live == Some(true), |el| {
                    let id = format!("live-{}-{}", page.route.plugin, page.route.path);
                    el.child(widgets::live_dot(SharedString::from(id), cx))
                })
                .child(div().flex_1().min_w_0().truncate().child(
                    match widgets::split_emoji(&page.title) {
                        Some((_, name)) => name.to_string().into(),
                        None => page.title.clone(),
                    },
                ))
                .when_some(page.badge.filter(|&n| n > 0 || page.alert), |el, n| {
                    el.child(
                        div()
                            .px(px(6.))
                            .rounded_full()
                            .map(|el| match page.alert {
                                true => el
                                    .bg(a.base.status.danger.color.0)
                                    .text_color(gpui::white()),
                                false => el.bg(a.accent.accent).text_color(a.accent.ink),
                            })
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(n.to_string()),
                    )
                })
                .when_some(shortcut, |el, k| el.child(widgets::keycap(&k, cx)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open(route.clone(), true, window, cx)
                }))
        };
        let (pinned, main): (Vec<Page>, Vec<Page>) = pages.into_iter().partition(|p| p.pinned);
        let main: Vec<_> = main
            .into_iter()
            .enumerate()
            .map(|(i, p)| entry(p, (i < 6).then(|| format!("⌘{}", i + 1)), cx))
            .collect();
        let pinned: Vec<_> = pinned.into_iter().map(|p| entry(p, None, cx)).collect();
        let rows = |children: Vec<Stateful<Div>>| {
            div()
                .px(px(left.min(right)))
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(children)
        };
        let label = &a.base.text_style.label;
        if l.sidebar_panel {
            widgets::panel(Surface::Sidebar, cx)
        } else {
            div()
        }
        .w(px(l.sidebar_width))
        .h_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .pt(px(top))
        .pb(px(bottom))
        .when(a.hairline(), |el| {
            el.border_r_1().border_color(a.frame.panel.hairline.0)
        })
        .when(l.sidebar_side == Side::Left, |el| {
            el.child(drag_area(
                div()
                    .h(px(TRAFFIC_LIGHTS_ROW))
                    .flex_shrink_0()
                    .pl(px(margin + TRAFFIC_LIGHTS_WIDTH - 14.))
                    .child(brand(cx)),
            ))
        })
        .child(
            div().px(px(margin)).pb(px(10.)).child(
                div()
                    .id("workspace")
                    .h(px(40.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(a.frame.radius.button))
                    .bg(a.base.fill.raised.0)
                    .border_1()
                    .border_color(a.base.fill.raised.0)
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(24.))
                            .flex_shrink_0()
                            .rounded(px(a.frame.radius.chip + 2.))
                            .bg(a.accent.accent)
                            .text_color(a.accent.ink)
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                workspace
                                    .chars()
                                    .next()
                                    .unwrap_or('?')
                                    .to_uppercase()
                                    .to_string(),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(workspace.clone()),
                    )
                    .child(
                        Icon::new(IconName::ChevronsUpDown)
                            .size(px(a.base.icon.size_small))
                            .text_color(a.base.text.tertiary.0),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.next_workspace(window, cx))),
            ),
        )
        .child(rows(main))
        .when(!pinned.is_empty(), |el| {
            el.child(
                a.text(div(), label)
                    .px(px(left.min(right) + inner))
                    .pt(px(16. + 8.))
                    .pb(px(6.))
                    .text_color(a.base.text.tertiary.0)
                    .child(label.case("Pinned")),
            )
            .child(rows(pinned))
        })
        .child(div().flex_1())
        .when(!a.themed(), |el| {
            el.child(div().px(px(margin)).flex().child(mode_button("mode", &a)))
        })
    }

    /// The sidebar, the bars, the screen and the browser, where the layout
    /// puts them. A rail runs under a toolbar and over a status bar that span
    /// the window; a full sidebar runs the window's height beside them.
    fn render_frame(
        &self,
        content: Option<AnyView>,
        window: Pixels,
        cx: &mut Context<Self>,
    ) -> Div {
        let a = appearance::get(cx);
        let l = &a.frame.layout;
        let rail = l.sidebar != SidebarStyle::Full;
        let docked = l.sidebar == SidebarStyle::Float && l.sidebar_side == Side::Bottom;
        let sidebar = (self.sidebar && !docked).then(|| {
            if rail {
                self.render_rail(false, cx).into_any_element()
            } else {
                self.render_sidebar(cx).into_any_element()
            }
        });
        let (side_left, side_right) = match l.sidebar_side {
            Side::Right => (None, sidebar),
            Side::Left | Side::Bottom => (sidebar, None),
        };
        let toolbar = self.render_bar(Which::Toolbar, cx);
        let status = self.render_bar(Which::Status, cx);
        let (status_top, status_bottom) = match l.status_bar.position {
            Position::Top => (status, None),
            Position::Bottom => (None, status),
        };
        let workspace = ctx::workspace(cx);
        let pane = self.panes.get(&workspace).filter(|_| self.showing(cx));
        let browser = pane.map(|pane| {
            let width = window * self.browser_width;
            div()
                .relative()
                .w(width)
                .flex_shrink_0()
                .h_full()
                .child(pane.clone())
                .child(
                    div()
                        .id("browser-grip")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(-(l.panel_gap + GRIP) / 2.))
                        .w(px(GRIP))
                        .cursor_col_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                this.resizing = Some((e.position.x, width));
                                cx.stop_propagation();
                            }),
                        ),
                )
        });
        let tabs = self.render_tabs(cx);
        let column = |el: Div| el.flex().flex_col().gap(px(l.panel_gap));
        let screen = div().flex_1().min_h_0().children(content);
        let frame = div().absolute().inset_0().p(px(l.window_inset));
        if rail {
            column(frame)
                .children(toolbar)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .gap(px(l.panel_gap))
                        .children(side_left)
                        .child(
                            column(div().flex_1().min_w_0())
                                .children(status_top)
                                .children(tabs)
                                .child(screen),
                        )
                        .children(browser)
                        .children(side_right),
                )
                .children(status_bottom)
        } else {
            frame
                .flex()
                .gap(px(l.panel_gap))
                .children(side_left)
                .child(
                    column(div().flex_1().min_w_0())
                        .children(toolbar)
                        .children(status_top)
                        .children(tabs)
                        .child(screen)
                        .children(status_bottom),
                )
                .children(browser)
                .children(side_right)
        }
    }

    /// The units that are open, a tab each.
    fn render_tabs(&self, cx: &mut Context<Self>) -> Option<Div> {
        let a = appearance::get(cx);
        let l = &a.frame.layout;
        let board = boards::get(cx);
        let here = self.route.as_ref().and_then(units::slug_of);
        let tabs: Vec<_> = self
            .strip(cx)
            .into_iter()
            .map(|slug| {
                let on = here == Some(&slug);
                self.render_tab(slug.clone(), row_of(&board, &slug), on, cx)
            })
            .collect();
        if tabs.is_empty() {
            return None;
        }
        let strip = match l.toolbar_mode == ToolbarMode::Panel {
            true => widgets::panel(Surface::Toolbar, cx).p(px(4.)),
            false => div(),
        };
        Some(
            strip
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.))
                .overflow_hidden()
                .when(a.hairline(), |el| {
                    el.border_b_1().border_color(a.frame.panel.hairline.0)
                })
                .children(tabs),
        )
    }

    /// A unit's tab: its sign, its title, and at the end how it stands, with
    /// the cross over that while the pointer is there.
    fn render_tab(
        &self,
        slug: String,
        row: Option<&Row>,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let a = appearance::get(cx);
        let s = &a.base.status;
        let id = |what: &str| SharedString::from(format!("{what}-{slug}"));
        let title = row.map_or(slug.clone(), |r| r.title.clone());
        let title = widgets::split_emoji(&title).map_or(title.clone(), |(_, t)| t.to_string());
        let (working, asking, fresh) =
            row.map_or((false, false, false), |r| (r.working, r.asking, r.fresh));
        let dot = |color| {
            div()
                .size(px(7.))
                .rounded_full()
                .bg(color)
                .into_any_element()
        };
        let state = match (asking, working, fresh && !on) {
            (true, ..) => Some(dot(s.warn.color.0)),
            (_, true, _) => Some(widgets::spinner(id("tab-spin"), s.working.color.0, 12., cx)),
            (.., true) => Some(dot(a.accent.accent)),
            _ => None,
        };
        let fill = match on {
            true => a.base.fill.raised.0,
            false => a.base.fill.hover.0,
        };
        let (open, close, middle) = (slug.clone(), slug.clone(), slug.clone());
        a.text(div(), &a.base.text_style.meta)
            .id(id("tab"))
            .group(id("tab"))
            .relative()
            .h(px(TAB_HEIGHT))
            .flex_1()
            .min_w(px(TAB_LEAST))
            .max_w(px(TAB_WIDTH))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(7.))
            .overflow_hidden()
            .rounded(px(a.frame.radius.button))
            .cursor_pointer()
            .text_color(match on || asking || fresh {
                true => a.base.text.primary.0,
                false => a.base.text.secondary.0,
            })
            .when(on, |el| el.bg(fill))
            .hover(|el| el.bg(fill))
            .child(units::blip(&slug, 16., cx))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .children(state.map(|s| div().flex_shrink_0().child(s)))
            .child(
                div()
                    .id(id("tab-close"))
                    .absolute()
                    .right(px(5.))
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(a.frame.radius.chip))
                    .bg(a.surface(Surface::Card))
                    .text_color(a.base.text.secondary.0)
                    .invisible()
                    .group_hover(id("tab"), |el| el.visible())
                    .hover(|el| el.text_color(a.base.text.primary.0))
                    .child(Icon::new(gpui_kit::assets::IconName::X).size(px(12.)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_tab(&close, window, cx);
                    })),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tab(&middle, window, cx)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open(unit_route(&open), true, window, cx)
            }))
    }

    /// A bar from its slots, or None when the layout hides it.
    fn render_bar(&self, which: Which, cx: &mut Context<Self>) -> Option<Div> {
        let a = appearance::get(cx);
        let l = &a.frame.layout;
        let bar = match which {
            Which::Toolbar => &l.toolbar,
            Which::Status => &l.status_bar,
        };
        if !bar.show {
            return None;
        }
        let defaults: &[&str] = match which {
            Which::Toolbar => &["title", "spacer", "status"],
            Which::Status => &["workspace", "spacer", "plugins", "palette"],
        };
        let names: Vec<String> = bar
            .items
            .clone()
            .unwrap_or_else(|| defaults.iter().map(|s| s.to_string()).collect());
        let panel = match which {
            Which::Toolbar => l.toolbar_mode == ToolbarMode::Panel && bar.panel,
            Which::Status => bar.panel,
        };
        let slots: Vec<AnyElement> = names
            .iter()
            .enumerate()
            .flat_map(|(i, name)| self.slot(name, (which, i), cx))
            .collect();
        let lights = which == Which::Toolbar
            && !(self.sidebar && l.sidebar == SidebarStyle::Full && l.sidebar_side == Side::Left);
        let el = match which {
            Which::Toolbar => if panel {
                widgets::panel(Surface::Toolbar, cx)
            } else {
                div()
            }
            .h(px(l.toolbar_height))
            .gap(px(12.))
            .when(a.hairline(), |el| {
                el.border_b_1().border_color(a.frame.panel.hairline.0)
            }),
            Which::Status => if panel {
                widgets::panel(Surface::HintBar, cx)
            } else {
                div()
            }
            .h(px(l.hint_bar_height))
            .gap(px(20.))
            .when(a.hairline(), |el| {
                el.border_t_1().border_color(a.frame.panel.hairline.0)
            }),
        };
        let docked = which == Which::Status
            && self.sidebar
            && l.sidebar == SidebarStyle::Float
            && l.sidebar_side == Side::Bottom;
        Some(
            el.flex_shrink_0()
                .relative()
                .flex()
                .items_center()
                .px(px(l.panel_padding_x))
                .when(lights, |el| {
                    el.pl(px(TRAFFIC_LIGHTS_WIDTH)).child(brand(cx))
                })
                .overflow_hidden()
                .children(slots)
                .when(docked, |el| {
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .justify_center()
                            .items_center()
                            .child(self.render_rail(true, cx)),
                    )
                }),
        )
    }

    /// One slot of a bar; None for a name it does not know, or nothing to show.
    fn slot(&self, name: &str, at: (Which, usize), cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = appearance::get(cx);
        let id = |what: &str| SharedString::from(format!("{what}-{:?}-{}", at.0, at.1));
        let el = match name {
            "title" => drag_area(self.title(cx)).into_any_element(),
            "status" => div()
                .flex_shrink_0()
                .max_w(relative(0.62))
                .overflow_hidden()
                .children(self.screen.as_ref().and_then(|s| s.status(cx)))
                .into_any_element(),
            "hints" => div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(20.))
                .overflow_hidden()
                .children(
                    self.screen
                        .as_ref()
                        .map(|s| s.hints(cx))
                        .unwrap_or_default()
                        .into_iter()
                        .map(|h| widgets::hint(h.key, &h.label, cx)),
                )
                .into_any_element(),
            "plugins" => self.statuses(None, &id("status"), cx),
            "palette" => widgets::hint("⌘K", "Commands", cx).into_any_element(),
            "spacer" => drag_area(div().flex_1().h_full()).into_any_element(),
            "workspace" => a
                .text(div(), &a.base.text_style.meta)
                .id(id("workspace"))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(a.frame.radius.control))
                .text_color(a.base.text.secondary.0)
                .cursor_pointer()
                .hover(|el| el.bg(a.base.fill.hover.0))
                .child(Icon::new(IconName::Folder).size(px(a.base.icon.size_small)))
                .child(ctx::workspace(cx).to_string())
                .on_click(cx.listener(|this, _, window, cx| this.next_workspace(window, cx)))
                .into_any_element(),
            "mode" if !a.themed() => mode_button(id("mode"), &a).into_any_element(),
            _ => match name.strip_prefix("plugin:") {
                Some(plugin) => self.statuses(Some(plugin), &id("status"), cx),
                None => {
                    let (plugin, slot) = name.split_once('.')?;
                    let plugin = self
                        .plugins
                        .iter()
                        .find(|p| p.id() == plugin && ctx::on(plugin, cx))?;
                    plugin.slot(slot, cx)?
                }
            },
        };
        Some(el)
    }

    /// The screen's title, live dot and subtitle.
    fn title(&self, cx: &mut Context<Self>) -> Div {
        let a = appearance::get(cx);
        let l = &a.frame.layout;
        let (title, subtitle, live, color) = match &self.screen {
            Some(s) => (s.title(cx), s.subtitle(cx), s.live(cx), s.dot(cx)),
            None => Default::default(),
        };
        let dot = match color {
            Some(c) => Some(widgets::dot("toolbar-live", c, live, cx)),
            None => live.then(|| widgets::live_dot("toolbar-live", cx)),
        };
        let floating = l.toolbar_mode == ToolbarMode::Floating;
        div()
            .min_w_0()
            .h_full()
            .flex()
            .overflow_hidden()
            .map(|el| match l.toolbar_title_layout {
                TitleLayout::Stacked => el.flex_col().justify_center(),
                TitleLayout::Inline => el.items_center().gap(px(10.)),
            })
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(dot)
                    .child(
                        a.text(div(), &a.base.text_style.title)
                            .text_size(px(l.toolbar_title_size))
                            .text_color(if floating && !a.backdrops.is_empty() {
                                a.base.text.chrome.0
                            } else {
                                a.base.text.primary.0
                            })
                            .min_w_0()
                            .truncate()
                            .child(title),
                    ),
            )
            .when(!subtitle.is_empty(), |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(a.base.text.secondary.0)
                        .whitespace_nowrap()
                        .children(subtitle.into_iter().map(|s| {
                            let style = if s.mono {
                                &a.base.text_style.mono_meta
                            } else {
                                &a.base.text_style.meta
                            };
                            a.text(div(), style)
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .when_some(s.dot, |el, c| {
                                    el.child(div().size(px(8.)).rounded_full().bg(c))
                                })
                                .child(s.text)
                        })),
                )
            })
    }

    /// What the plugins, or one of them, have under way or waiting on you.
    fn statuses(&self, plugin: Option<&str>, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let a = appearance::get(cx);
        let statuses: Vec<Status> = self
            .plugins
            .iter()
            .filter(|p| plugin.is_none_or(|id| p.id() == id) && ctx::on(p.id(), cx))
            .flat_map(|p| p.status(cx))
            .collect();
        let chips = statuses.into_iter().enumerate().map(|(i, s)| {
            let route = s.route.clone();
            a.text(div(), &a.base.text_style.meta)
                .id(SharedString::from(format!("{id}-{i}")))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(a.frame.radius.control))
                .text_color(a.base.text.primary.0)
                .cursor_pointer()
                .hover(|el| el.bg(a.base.fill.hover.0))
                .child(if s.working {
                    widgets::spinner(
                        SharedString::from(format!("{id}-spin-{i}")),
                        s.color,
                        13.,
                        cx,
                    )
                } else {
                    div()
                        .size(px(7.))
                        .rounded_full()
                        .bg(s.color)
                        .into_any_element()
                })
                .child(s.text)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open(route.clone(), true, window, cx)
                }))
        });
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .children(chips)
            .into_any_element()
    }

    /// The sidebar as a column of icons, or a row of them for a pill at the
    /// bottom.
    fn render_rail(&self, row: bool, cx: &mut Context<Self>) -> Div {
        let a = appearance::get(cx);
        let l = &a.frame.layout;
        let current = self.route.clone();
        let entry = |page: Page, cx: &mut Context<Self>| {
            let selected = current
                .as_ref()
                .is_some_and(|r| r.plugin == page.route.plugin && r.path == page.route.path);
            let route = page.route.clone();
            div()
                .id(SharedString::from(format!(
                    "rail-{}-{}",
                    page.route.plugin, page.route.path
                )))
                .relative()
                .size(px(RAIL_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(a.frame.radius.button))
                .cursor_pointer()
                .hover(|el| el.bg(a.base.fill.hover.0))
                .when(selected, |el| el.bg(a.base.fill.raised.0))
                .child(page_icon(&page, a.base.icon.size + 2., selected, &a))
                .when(
                    page.badge.is_some_and(|n| n > 0) || page.live == Some(true) || page.alert,
                    |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(5.))
                                .right(px(5.))
                                .size(px(7.))
                                .rounded_full()
                                .bg(match page.alert {
                                    true => a.base.status.danger.color.0,
                                    false => a.accent.accent,
                                }),
                        )
                    },
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open(route.clone(), true, window, cx)
                }))
        };
        let (pinned, main): (Vec<Page>, Vec<Page>) =
            self.pages.clone().into_iter().partition(|p| p.pinned);
        let main: Vec<_> = main.into_iter().map(|p| entry(p, cx)).collect();
        let pinned: Vec<_> = pinned.into_iter().map(|p| entry(p, cx)).collect();
        let workspace = ctx::workspace(cx);
        let column = |el: Div| {
            el.flex()
                .map(|el| if row { el.flex_row() } else { el.flex_col() })
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .id("rail-workspace")
                        .size(px(RAIL_BUTTON - 6.))
                        .map(|el| if row { el.mr(px(6.)) } else { el.mb(px(6.)) })
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(a.frame.radius.button))
                        .bg(a.accent.accent)
                        .text_color(a.accent.ink)
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .child(
                            workspace
                                .chars()
                                .next()
                                .unwrap_or('?')
                                .to_uppercase()
                                .to_string(),
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.next_workspace(window, cx)),
                        ),
                )
                .children(main)
                .when(!pinned.is_empty(), |el| {
                    let rule = div().bg(a.frame.panel.hairline.0);
                    el.child(match row {
                        true => rule.h(px(RAIL_BUTTON - 12.)).w(px(1.)).mx(px(6.)),
                        false => rule.w(px(RAIL_BUTTON - 12.)).h(px(1.)).my(px(6.)),
                    })
                    .children(pinned)
                })
        };
        let mode = (!a.themed()).then(|| mode_button("rail-mode", &a));
        let slot = div().w(px(l.rail_width)).h_full().flex_shrink_0();
        if l.sidebar == SidebarStyle::Float {
            let pill = column(widgets::panel(Surface::Sidebar, cx))
                .p(px(6.))
                .rounded(px(RAIL_BUTTON / 2. + 6.))
                .children(mode);
            return match row {
                true => pill,
                false => slot.flex().items_center().justify_center().child(pill),
            };
        }
        column(if l.sidebar_panel {
            widgets::panel(Surface::Sidebar, cx)
                .w(px(l.rail_width))
                .h_full()
                .flex_shrink_0()
        } else {
            slot
        })
        .py(px(8.))
        .child(div().flex_1())
        .children(mode)
    }
}

fn tabs_path(cx: &App) -> Option<PathBuf> {
    let host = ctx::host(cx);
    let ws = host.core(&ctx::workspace(cx)).ok()?;
    Some(ws.root().join(workspace::INTERNAL).join(TABS))
}

fn row_of<'a>(board: &'a uplink_api::Board, slug: &str) -> Option<&'a Row> {
    let mut rows = board.sections.iter().flat_map(|s| &s.rows);
    rows.find(|r| r.id.strip_prefix("unit:") == Some(slug))
}

/// Which bar a slot is in.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Which {
    Toolbar,
    Status,
}

/// A page's icon, or the emoji its title starts with.
fn page_icon(page: &Page, size: f32, selected: bool, a: &appearance::Appearance) -> AnyElement {
    if let Some((sign, _)) = widgets::split_emoji(&page.title) {
        return widgets::emoji(sign, size).into_any_element();
    }
    let color = match selected {
        true => a.accent.accent,
        false => a.base.text.secondary.0,
    };
    let icon = Icon::new(page.icon).size(px(size)).text_color(color);
    icon.into_any_element()
}

/// The rings and the name, beside the traffic lights.
fn brand(cx: &App) -> Div {
    let a = appearance::get(cx);
    div()
        .h(px(TRAFFIC_LIGHTS_HEIGHT + 4.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(7.))
        .child(widgets::logo(16., cx))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(a.base.text.secondary.0)
                .child("Uplink"),
        )
}

/// Light or dark, flipped until restart.
fn mode_button(id: impl Into<SharedString>, a: &appearance::Appearance) -> Stateful<Div> {
    div()
        .id(id.into())
        .size(px(30.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(a.frame.radius.button))
        .cursor_pointer()
        .hover(|el| el.bg(a.base.fill.hover.0))
        .child(
            Icon::new(match a.mode {
                Mode::Dark => IconName::Sun,
                Mode::Light => IconName::Moon,
            })
            .size(px(a.base.icon.size))
            .text_color(a.base.text.secondary.0),
        )
        .on_click(|_, _, cx| appearance::toggle_mode(cx))
}

/// Opens `route`, remembering where you were for ⌘[. Not before the caller is
/// done: it may be the screen on show, which is told that it goes.
pub fn navigate(route: Route, window: &mut Window, cx: &mut App) {
    window.defer(cx, |window, cx| {
        if let Some(shell) = cx.global::<Nav>().0.upgrade() {
            shell.update(cx, |shell, cx| shell.open(route, true, window, cx));
        }
    });
}

/// Shows `url` in the browser pane, opening the pane.
pub fn browse(url: &str, window: &mut Window, cx: &mut App) {
    if !url.starts_with("file://") {
        cx.open_url(url);
        return;
    }
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| {
            shell
                .pane(window, cx)
                .update(cx, |b, cx| b.open(url, window, cx));
            let workspace = ctx::workspace(cx);
            shell.browsing.insert(workspace.clone());
            shell.loose = Some(workspace);
            cx.notify();
        });
    }
}

/// Asks the plugins for the sidebar's entries again.
pub fn refresh_pages(cx: &mut App) {
    if let Some(shell) = cx.try_global::<Nav>().and_then(|n| n.0.upgrade()) {
        shell.update(cx, |shell, cx| shell.refresh_pages(cx));
    }
}

/// Shows `view` over the window until [`dismiss`].
pub fn overlay(view: AnyView, window: &mut Window, cx: &mut App) {
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| shell.set_overlay(Some(view), window, cx));
    }
}

/// The keys overlay, for the screen on show.
pub fn keys(window: &mut Window, cx: &mut App) {
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| shell.keys(window, cx));
    }
}

pub fn dismiss(window: &mut Window, cx: &mut App) {
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| shell.set_overlay(None, window, cx));
    }
}

/// Shows another workspace, reopening the current screen in it; as
/// [`navigate`], once the caller is done.
pub fn switch_workspace(name: SharedString, window: &mut Window, cx: &mut App) {
    window.defer(cx, |window, cx| {
        if let Some(shell) = cx.global::<Nav>().0.upgrade() {
            shell.update(cx, |shell, cx| shell.switch_to(name, window, cx));
        }
    });
}

/// The unit the screen on show is about, for the palette's `@`.
pub fn current_unit(cx: &App) -> Option<String> {
    let shell = cx.global::<Nav>().0.upgrade()?;
    shell.read(cx).screen.as_ref()?.unit(cx)
}

/// The screen on show, for the palette.
pub fn current_screen_commands(cx: &App) -> Vec<crate::Command> {
    cx.global::<Nav>()
        .0
        .upgrade()
        .and_then(|shell| shell.read(cx).screen.as_ref().map(|s| s.commands(cx)))
        .unwrap_or_default()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let content = self.screen.as_ref().map(|s| s.view());
        let workspace = ctx::workspace(cx);
        let open = self.showing(cx) && self.overlay.is_none();
        for (name, pane) in &self.panes {
            pane.update(cx, |b, _| b.show(open && *name == workspace));
        }
        let scrim = a.base.surface.scrim;
        let band = |angle: f32, b: &Band| {
            div().absolute().bg(linear_gradient(
                angle,
                linear_color_stop(scrim.alpha(b.alpha), 0.),
                linear_color_stop(scrim.alpha(0.), 1.),
            ))
        };
        let s = &a.frame.scrim;
        div()
            .key_context("Shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .text_color(a.base.text.primary.0)
            .font_family(a.font.clone())
            .text_size(px(a.base.text_style.body.size))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                for pane in this.panes.values() {
                    pane.read(cx).release();
                }
            }))
            .when(self.resizing.is_some(), |el| {
                el.cursor_col_resize()
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                        let Some((from, width)) = this.resizing else {
                            return;
                        };
                        let full = window.viewport_size().width;
                        let width = (width + from - e.position.x)
                            .clamp(px(BROWSER_MIN), full * BROWSER_MAX);
                        this.browser_width = width / full;
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.resizing = None;
                            cx.notify();
                        }),
                    )
            })
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar = !this.sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Back, window, cx| this.back(window, cx)))
            .on_action(cx.listener(|this, _: &Forward, window, cx| this.forward(window, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.step_tab(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| this.step_tab(-1, window, cx)))
            .on_action(cx.listener(|this, n: &ShowTab, window, cx| this.show_tab(n.0, window, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if let Some(slug) = this.route.clone().as_ref().and_then(units::slug_of) {
                    this.close_tab(slug, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ReopenTab, window, cx| {
                if let Some(slug) = this.tabs(cx).reopen() {
                    this.open(unit_route(&slug), true, window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &NextWorkspace, window, cx| this.next_workspace(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &Dismiss, window, cx| this.set_overlay(None, window, cx)),
            )
            .on_action(|_: &ToggleMode, _, cx| appearance::toggle_mode(cx))
            .on_action(cx.listener(|this, _: &ToggleBrowser, window, cx| {
                this.pane(window, cx);
                let workspace = ctx::workspace(cx);
                if !this.browsing.remove(&workspace) {
                    this.browsing.insert(workspace);
                    this.follow(window, cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Page1, window, cx| this.open_page(0, window, cx)))
            .on_action(cx.listener(|this, _: &Page2, window, cx| this.open_page(1, window, cx)))
            .on_action(cx.listener(|this, _: &Page3, window, cx| this.open_page(2, window, cx)))
            .on_action(cx.listener(|this, _: &Page4, window, cx| this.open_page(3, window, cx)))
            .on_action(cx.listener(|this, _: &Page5, window, cx| this.open_page(4, window, cx)))
            .on_action(cx.listener(|this, _: &Page6, window, cx| this.open_page(5, window, cx)))
            .map(|el| {
                if a.backdrops.is_empty() {
                    return el.bg(a.fill.unwrap_or(a.base.surface.scrim.0));
                }
                el.child(
                    img(a.backdrop())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(scrim.alpha((s.base_alpha + a.scrim_boost).clamp(0., 1.))),
                )
            })
            .when(s.bands && !a.backdrops.is_empty(), |el| {
                el.child(
                    band(180., &s.band_top)
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(s.band_top.length)),
                )
                .child(
                    band(0., &s.band_bottom)
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(s.band_bottom.length)),
                )
                .child(
                    band(90., &s.band_left)
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(s.band_left.length)),
                )
            })
            .child(self.render_frame(content, window.viewport_size().width, cx))
            .when_some(self.overlay.clone(), |el, view| {
                el.child(
                    div()
                        .key_context("Overlay")
                        .absolute()
                        .inset_0()
                        .bg(a.base.surface.veil.0)
                        .child(view),
                )
            })
    }
}

/// Where the traffic lights sit in the window, so they line up with the
/// sidebar's first row.
pub fn traffic_lights(cx: &App) -> gpui::Point<Pixels> {
    let a = appearance::get(cx);
    let l = &a.frame.layout;
    let [top, right, _, left] = l.sidebar_padding;
    if l.sidebar == SidebarStyle::Full && l.sidebar_side == Side::Left {
        return point(
            px(l.window_inset + left.max(right).max(12.) + 2.),
            px(l.window_inset + top + 2.),
        );
    }
    point(
        px(l.window_inset + 14.),
        px(l.window_inset + (l.toolbar_height - TRAFFIC_LIGHTS_HEIGHT) / 2.),
    )
}

/// Empty space the window can be dragged by; the title bar is drawn by us.
fn drag_area(el: gpui::Div) -> gpui::Div {
    el.on_mouse_down(MouseButton::Left, |event, window, _| {
        if event.click_count == 2 {
            window.titlebar_double_click();
        } else {
            window.start_window_move();
        }
    })
}
