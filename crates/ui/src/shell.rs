//! The window: sidebar, toolbar, the screen on show, the status bar, and
//! an overlay slot (palette, prompts). It knows plugins only through
//! [`UiPlugin`].

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, AnyView, App, BoxShadow, Context, Div, Entity,
    FocusHandle, Focusable, FontWeight, Global, IntoElement, KeyBinding, MouseButton,
    MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, SharedString, Stateful, Subscription,
    WeakEntity, Window, actions, div, img, linear_color_stop, linear_gradient, point, prelude::*,
    pulsating_between, px, relative,
};
use gpui_kit::component::{Icon, IconName};

use crate::appearance::{
    self, Band, Mode, NavActive, Position, Side, SidebarStyle, Surface, TitleLayout, ToolbarMode,
};
use crate::browser::Browser;
use crate::help::Help;
use crate::{AnyScreen, Page, Route, Status, UiPlugin, boards, ctx, widgets};

actions!(
    shell,
    [
        OpenPalette,
        ToggleSidebar,
        Back,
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
/// One beat of a ringing reminder's banner.
const PULSE: Duration = Duration::from_millis(1400);

pub struct Shell {
    plugins: Rc<Vec<Rc<dyn UiPlugin>>>,
    /// The sidebar's entries, asked of the plugins when something changes.
    pages: Vec<Page>,
    screen: Option<Box<dyn AnyScreen>>,
    route: Option<Route>,
    history: Vec<Route>,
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
    }

    fn refresh_pages(&mut self, cx: &mut Context<Self>) {
        self.pages = self
            .plugins
            .iter()
            .filter(|p| ctx::on(p.id(), cx))
            .flat_map(|p| p.pages(cx))
            .collect();
        cx.notify();
    }

    fn open(&mut self, route: Route, remember: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plugin) = self
            .plugins
            .iter()
            .find(|p| p.id() == route.plugin)
            .cloned()
        else {
            return;
        };
        let Some(screen) = plugin.open(&route, window, cx) else {
            return;
        };
        if remember && let Some(previous) = self.route.take() {
            self.history.push(previous);
        }
        screen.focus(window, cx);
        self.screen = Some(screen);
        self.route = Some(route);
        self.loose = None;
        self.follow(window, cx);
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

    /// Shows workspace `name` on the screen you last left it on; else the
    /// page on show, if it has one; else its first page.
    /// The workspace's browser pane, made on first use.
    fn pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Browser> {
        let workspace = ctx::workspace(cx);
        self.panes
            .entry(workspace.clone())
            .or_insert_with(|| cx.new(|cx| Browser::new(workspace, window, cx)))
            .clone()
    }

    fn switch_to(&mut self, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(route) = self.route.clone() {
            self.left.insert(ctx::workspace(cx).to_string(), route);
        }
        ctx::set_workspace(name.clone(), cx);
        self.refresh_pages(cx);
        self.history.clear();
        let page = |r: &Route| self.pages.iter().any(|p| p.route == *r);
        let route = self
            .left
            .get(&*name)
            .cloned()
            .or_else(|| self.route.clone().filter(page))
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
        let entry =
            |page: Page, shortcut: Option<String>, cx: &mut Context<Self>| {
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
                    .child(Icon::new(page.icon).size(px(a.base.icon.size)).text_color(
                        if selected {
                            a.accent.accent
                        } else {
                            a.base.text.secondary.0
                        },
                    ))
                    .when(page.live == Some(true), |el| {
                        let id = format!("live-{}-{}", page.route.plugin, page.route.path);
                        el.child(widgets::live_dot(SharedString::from(id), cx))
                    })
                    .child(div().flex_1().child(page.title.clone()))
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
                        .child(screen)
                        .children(status_bottom),
                )
                .children(browser)
                .children(side_right)
        }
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
                .child(
                    Icon::new(page.icon)
                        .size(px(a.base.icon.size + 2.))
                        .text_color(if selected {
                            a.accent.accent
                        } else {
                            a.base.text.secondary.0
                        }),
                )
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

/// Which bar a slot is in.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Which {
    Toolbar,
    Status,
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

/// Opens `route`, remembering where you were for ⌘[.
pub fn navigate(route: Route, window: &mut Window, cx: &mut App) {
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| shell.open(route, true, window, cx));
    }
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

/// Shows another workspace, reopening the current screen in it.
pub fn switch_workspace(name: SharedString, window: &mut Window, cx: &mut App) {
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| shell.switch_to(name, window, cx));
    }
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

impl Shell {
    /// The oldest reminder that rang, across the top of the window until it
    /// is done.
    fn render_reminder(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let all = boards::reminders(cx);
        let (ws, row) = all.first().cloned()?;
        let a = appearance::get(cx);
        let l = &a.frame.layout;
        let danger = a.base.status.danger.color.0;
        let mut context = row.context.clone();
        if ws != *ctx::workspace(cx) {
            context.push_str(&format!(" · {ws}"));
        }
        if all.len() > 1 {
            context.push_str(&format!(" · {} more", all.len() - 1));
        }
        let title = row.title.clone();
        let (open_ws, open_row) = (ws.clone(), row.clone());
        let done = div()
            .id("reminder-done")
            .px(px(12.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(gpui::white().alpha(0.2))
            .hover(|el| el.bg(gpui::white().alpha(0.32)))
            .font_weight(FontWeight::SEMIBOLD)
            .child("Done")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                boards::done(ws.clone(), &row, cx);
            });
        let banner = div()
            .id("reminder")
            .occlude()
            .cursor_pointer()
            .max_w(px(720.))
            .mx(px(16.))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .py(px(10.))
            .rounded(px(10.))
            .text_color(gpui::white())
            .on_click(move |_, _, cx| boards::open(open_ws.clone(), &open_row, cx))
            .child(Icon::new(IconName::Bell).size(px(18.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .opacity(0.85)
                            .child(context),
                    ),
            )
            .child(done)
            .with_animation(
                "reminder-pulse",
                Animation::new(PULSE)
                    .repeat()
                    .with_easing(pulsating_between(0.55, 1.)),
                move |el, d| {
                    el.bg(danger.opacity(0.7 + 0.3 * d)).shadow(vec![BoxShadow {
                        color: danger.opacity(d),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(8. + 20. * d),
                        spread_radius: px(2. * d),
                        inset: false,
                    }])
                },
            );
        Some(
            div()
                .absolute()
                .top(px(l.window_inset + l.toolbar_height + 8.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(banner),
        )
    }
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
            .children(self.render_reminder(cx))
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
