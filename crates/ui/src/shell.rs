//! The window: sidebar, toolbar, the screen on show, the footer of keys, and
//! an overlay slot (palette, prompts). It knows plugins only through
//! [`UiPlugin`].

use std::rc::Rc;

use gpui::{
    AnyView, App, Context, FocusHandle, Global, IntoElement, KeyBinding, MouseButton, SharedString,
    Task, WeakEntity, Window, actions, div, prelude::*, px, rgb,
};
use gpui_kit::component::{Icon, IconName};

use crate::{AnyScreen, Page, Route, UiPlugin, ctx, theme};

actions!(
    shell,
    [
        OpenPalette,
        ToggleSidebar,
        Back,
        NextWorkspace,
        Dismiss,
        Page1,
        Page2,
        Page3,
        Page4,
        Page5,
        Page6
    ]
);

pub struct Shell {
    plugins: Rc<Vec<Rc<dyn UiPlugin>>>,
    screen: Option<Box<dyn AnyScreen>>,
    route: Option<Route>,
    history: Vec<Route>,
    sidebar: bool,
    overlay: Option<AnyView>,
    focus_handle: FocusHandle,
    _events: Task<()>,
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
        let events = ctx::subscribe(cx, |_, _, cx| cx.notify());
        let mut shell = Self {
            plugins,
            screen: None,
            route: None,
            history: Vec::new(),
            sidebar: true,
            overlay: None,
            focus_handle: cx.focus_handle(),
            _events: events,
        };
        if let Some(first) = shell.pages(cx).into_iter().next() {
            shell.open(first.route, false, window, cx);
        }
        shell
    }

    pub fn bindings() -> Vec<KeyBinding> {
        vec![
            KeyBinding::new("cmd-k", OpenPalette, None),
            KeyBinding::new("cmd-\\", ToggleSidebar, None),
            KeyBinding::new("cmd-[", Back, None),
            KeyBinding::new("cmd-shift-w", NextWorkspace, None),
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

    fn pages(&self, cx: &App) -> Vec<Page> {
        self.plugins.iter().flat_map(|p| p.pages(cx)).collect()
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
        cx.notify();
    }

    fn open_page(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let main: Vec<Page> = self.pages(cx).into_iter().filter(|p| !p.pinned).collect();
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

    fn next_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = ctx::host(cx).workspaces();
        let current = ctx::workspace(cx);
        let at = all.iter().position(|w| *w.name == *current).unwrap_or(0);
        if let Some(next) = all.get((at + 1) % all.len().max(1)) {
            ctx::set_workspace(next.name.clone().into(), cx);
            self.reopen(window, cx);
        }
    }

    /// The current route again, for another workspace.
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(route) = self.route.clone() {
            self.history.clear();
            self.open(route, false, window, cx);
        }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pages = self.pages(cx);
        let workspace = ctx::workspace(cx);
        let current = self.route.clone();
        let entry = |page: Page, shortcut: Option<String>, cx: &mut Context<Self>| {
            let selected = current
                .as_ref()
                .is_some_and(|r| r.plugin == page.route.plugin && r.path == page.route.path);
            let route = page.route.clone();
            div()
                .id(SharedString::from(format!(
                    "page-{}-{}",
                    page.route.plugin, page.route.path
                )))
                .h(px(28.))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .cursor_pointer()
                .when(selected, |el| {
                    el.bg(rgb(theme::SIDEBAR_SELECTED))
                        .text_color(rgb(theme::TEXT_STRONG))
                })
                .hover(|el| el.bg(rgb(theme::HOVER)))
                .child(
                    Icon::new(page.icon)
                        .size_4()
                        .text_color(rgb(if page.pinned {
                            theme::TEXT_MUTED
                        } else {
                            theme::ACCENT
                        })),
                )
                .child(div().flex_1().child(page.title.clone()))
                .when_some(shortcut, |el, k| {
                    el.child(div().text_xs().text_color(rgb(theme::TEXT_MUTED)).child(k))
                })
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
        div()
            .w(px(theme::SIDEBAR_WIDTH))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(theme::SIDEBAR))
            .border_r_1()
            .border_color(rgb(theme::EDGE))
            .child(drag_area(
                div().h(px(theme::TOOLBAR_HEIGHT)).flex_shrink_0(),
            ))
            .child(
                div().px(px(10.)).pb(px(10.)).child(
                    div()
                        .id("workspace")
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py(px(6.))
                        .rounded_md()
                        .bg(rgb(theme::CHIP))
                        .border_1()
                        .border_color(rgb(theme::CONTROL_EDGE))
                        .cursor_pointer()
                        .child(
                            div()
                                .size(px(20.))
                                .rounded(px(5.))
                                .bg(rgb(theme::ACCENT))
                                .text_color(rgb(theme::TEXT_STRONG))
                                .text_xs()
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
                        .child(div().flex_1().child(workspace.clone()))
                        .child(
                            Icon::new(IconName::ChevronsUpDown)
                                .size_3()
                                .text_color(rgb(theme::TEXT_MUTED)),
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.next_workspace(window, cx)),
                        ),
                ),
            )
            .child(
                div()
                    .px(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .children(main),
            )
            .when(!pinned.is_empty(), |el| {
                el.child(
                    div()
                        .px(px(18.))
                        .pt(px(18.))
                        .pb(px(6.))
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Pinned"),
                )
                .child(
                    div()
                        .px(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .children(pinned),
                )
            })
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, subtitle) = self
            .screen
            .as_ref()
            .map(|s| (s.title(cx), s.subtitle(cx)))
            .unwrap_or_default();
        div()
            .h(px(theme::TOOLBAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_3()
            .pr_4()
            .pl(px(if self.sidebar {
                12.
            } else {
                theme::TRAFFIC_LIGHTS
            }))
            .bg(rgb(theme::TOOLBAR))
            .border_b_1()
            .border_color(rgb(theme::EDGE))
            .child(icon_button(
                "toggle-sidebar",
                IconName::PanelLeft,
                cx.listener(|this, _, _, cx| {
                    this.sidebar = !this.sidebar;
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(15.))
                            .text_color(rgb(theme::TEXT_STRONG))
                            .child(title),
                    )
                    .when_some(subtitle, |el, s| {
                        el.child(div().text_xs().text_color(rgb(theme::TEXT_MUTED)).child(s))
                    }),
            )
            .child(drag_area(div().flex_1().h_full()))
            .child(
                div()
                    .id("search")
                    .w(px(240.))
                    .h(px(28.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(7.))
                    .bg(rgb(theme::CONTROL))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .cursor_pointer()
                    .child(Icon::new(IconName::Search).size_4())
                    .child(div().flex_1().child("Search or run…"))
                    .child(div().text_xs().child("⌘K"))
                    .on_click(cx.listener(|_, _, window, cx| {
                        window.dispatch_action(Box::new(OpenPalette), cx)
                    })),
            )
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hints = self
            .screen
            .as_ref()
            .map(|s| s.hints(cx))
            .unwrap_or_default();
        div()
            .h(px(theme::FOOTER_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(18.))
            .px(px(20.))
            .bg(rgb(theme::FOOTER))
            .border_t_1()
            .border_color(rgb(theme::SEPARATOR))
            .text_xs()
            .text_color(rgb(theme::TEXT_MUTED))
            .children(hints.into_iter().map(|h| hint(h.key, h.label)))
            .child(div().flex_1())
            .child(hint("⌘K", "Commands"))
    }
}

/// Opens `route`, remembering where you were for ⌘[.
pub fn navigate(route: Route, window: &mut Window, cx: &mut App) {
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| shell.open(route, true, window, cx));
    }
}

/// Shows `view` over the window until [`dismiss`].
pub fn overlay(view: AnyView, window: &mut Window, cx: &mut App) {
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| shell.set_overlay(Some(view), window, cx));
    }
}

pub fn dismiss(window: &mut Window, cx: &mut App) {
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| shell.set_overlay(None, window, cx));
    }
}

/// Shows another workspace, reopening the current screen in it.
pub fn switch_workspace(name: SharedString, window: &mut Window, cx: &mut App) {
    ctx::set_workspace(name, cx);
    if let Some(shell) = cx.global::<Nav>().0.upgrade() {
        shell.update(cx, |shell, cx| shell.reopen(window, cx));
    }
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.screen.as_ref().map(|s| s.view());
        div()
            .key_context("Shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .bg(rgb(theme::WINDOW))
            .text_color(rgb(theme::TEXT))
            .font_family(theme::FONT)
            .text_size(px(theme::TEXT_SIZE))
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
            .on_action(cx.listener(|this, _: &Page1, window, cx| this.open_page(0, window, cx)))
            .on_action(cx.listener(|this, _: &Page2, window, cx| this.open_page(1, window, cx)))
            .on_action(cx.listener(|this, _: &Page3, window, cx| this.open_page(2, window, cx)))
            .on_action(cx.listener(|this, _: &Page4, window, cx| this.open_page(3, window, cx)))
            .on_action(cx.listener(|this, _: &Page5, window, cx| this.open_page(4, window, cx)))
            .on_action(cx.listener(|this, _: &Page6, window, cx| this.open_page(5, window, cx)))
            .when(self.sidebar, |el| el.child(self.render_sidebar(cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.render_toolbar(cx))
                    .child(div().flex_1().min_h_0().children(content))
                    .child(self.render_footer(cx)),
            )
            .when_some(self.overlay.clone(), |el, view| {
                el.child(
                    div()
                        .key_context("Overlay")
                        .absolute()
                        .inset_0()
                        .bg(gpui::rgba(theme::SCRIM))
                        .child(view),
                )
            })
    }
}

fn hint(key: &str, label: &str) -> impl IntoElement {
    div()
        .flex()
        .gap_1()
        .child(div().text_color(rgb(theme::TEXT)).child(key.to_string()))
        .child(label.to_string())
}

fn icon_button(
    id: &'static str,
    icon: IconName,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|el| el.bg(rgb(theme::HOVER)))
        .child(Icon::new(icon).size_4().text_color(rgb(theme::TEXT_MUTED)))
        .on_click(on_click)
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
