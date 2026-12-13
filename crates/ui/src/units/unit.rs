//! One unit: a strip of where it stands, then its agent's session and a
//! shell in its folder, a tab each. Its brief shows in the side pane.

use gpui::{
    AnyElement, App, BoxShadow, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    SharedString, Task, Window, actions, div, point, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_api::{Turn, UnitPr, UnitView};

use super::commands;
use crate::appearance::{self, Appearance, Surface, TabStyle};
use crate::stream::AgentPane;
use crate::terminal::Terminal;
use crate::{Hint, Screen, ctx, fmt, widgets};

actions!(unit, [StartAgent, AgentTab, ShellTab]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Agent,
    Shell,
}

pub struct UnitScreen {
    slug: String,
    view: Option<UnitView>,
    agent: Option<Entity<AgentPane>>,
    shell: Option<Entity<Terminal>>,
    tab: Tab,
    error: Option<SharedString>,
    focus_handle: FocusHandle,
    loading: Task<()>,
    _events: Task<()>,
}

impl UnitScreen {
    pub fn new(slug: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let events = ctx::subscribe_in(window, cx, |this, event, window, cx| {
            if ctx::concerns(event, cx) && event.touches(&this.slug) {
                this.reload(window, cx);
            }
        });
        let mut screen = Self {
            slug,
            view: None,
            agent: None,
            shell: None,
            tab: Tab::Agent,
            error: None,
            focus_handle: cx.focus_handle(),
            loading: Task::ready(()),
            _events: events,
        };
        screen.reload(window, cx);
        screen.mark_seen(cx);
        cx.on_release(|this, cx| this.mark_seen(cx)).detach();
        screen
    }

    /// What changed while you were here is not new when you leave.
    fn mark_seen(&self, cx: &App) {
        let (host, ws, slug) = (ctx::host(cx), ctx::workspace(cx), self.slug.clone());
        cx.background_executor()
            .spawn(async move {
                if let Ok(units) = host.units(&ws) {
                    let _ = units.seen(&slug);
                }
            })
            .detach();
    }

    /// A newly attached agent takes the keyboard while the screen still holds it.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slug = self.slug.clone();
        self.loading = ctx::load_in(
            window,
            cx,
            move |host, ws| host.units(ws).and_then(|units| units.unit(&slug)),
            |this, view, window, cx| {
                match view {
                    Ok(view) => {
                        if view.live && this.agent.is_none() {
                            this.attach(window, cx);
                            if this.tab == Tab::Agent && this.focus_handle.is_focused(window) {
                                this.set_tab(Tab::Agent, window, cx);
                            }
                        }
                        if let Some(agent) = &this.agent {
                            let asking = view.turn == Turn::Asking;
                            agent.update(cx, |p, cx| p.set_asking(asking, cx));
                        }
                        this.view = Some(view);
                    }
                    Err(e) => this.error = Some(e.to_string().into()),
                }
                cx.notify();
            },
        );
    }

    fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let Ok(units) = host.units(&ctx::workspace(cx)) else {
            return;
        };
        let attach = units.attach(&self.slug);
        match AgentPane::spawn(&self.slug, attach, window, cx) {
            Ok(t) => {
                cx.observe(&t, |_, _, cx| cx.notify()).detach();
                self.agent = Some(t);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("attach: {e}").into()),
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slug = self.slug.clone();
        let this = cx.entity().downgrade();
        ctx::act(
            window,
            cx,
            move |host, ws| host.units(ws)?.start(&slug),
            move |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.agent = None;
                    this.reload(window, cx);
                    this.set_tab(Tab::Agent, window, cx);
                });
            },
        );
    }

    fn open_shell(&mut self, cx: &mut Context<Self>) {
        if self.shell.is_some() {
            return;
        }
        let Some(view) = &self.view else { return };
        let host = ctx::host(cx);
        let Ok(units) = host.units(&ctx::workspace(cx)) else {
            return;
        };
        let env = units.attach(&self.slug).env;
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        if let Ok(t) = Terminal::spawn("shell", &[shell, "-l".into()], &env, Some(&view.dir), cx) {
            self.shell = Some(t);
        }
    }

    fn set_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        if tab == Tab::Shell {
            self.open_shell(cx);
        }
        let focus = match tab {
            Tab::Agent => self.agent.as_ref().map(|t| t.read(cx).focus_handle(cx)),
            Tab::Shell => self.shell.as_ref().map(|t| t.read(cx).focus_handle()),
        };
        window.focus(&focus.unwrap_or_else(|| self.focus_handle.clone()), cx);
        cx.notify();
    }

    fn render_tabs(&self, view: &UnitView, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let l = &a.frame.layout;
        let hairline = a.frame.panel.hairline.0;
        let segment = l.tab_style == TabStyle::Segment;
        let tab = |id: &'static str,
                   which: Tab,
                   icon: IconName,
                   label: &'static str,
                   key: &'static str,
                   extra: Option<AnyElement>,
                   cx: &mut Context<Self>| {
            let on = self.tab == which;
            div()
                .id(id)
                .relative()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .cursor_pointer()
                .map(|el| {
                    if segment {
                        el.h_full()
                            .border_r_1()
                            .border_color(hairline)
                            .when(on, |el| el.bg(a.base.surface.well.alpha(0.6)))
                    } else {
                        el.h(px(30.))
                            .rounded(px(a.frame.radius.button))
                            .when(on, |el| el.bg(a.base.text.chrome.alpha(0.08)))
                    }
                })
                .hover(|el| el.bg(a.base.fill.hover.0))
                .when(on, |el| {
                    let line = div()
                        .absolute()
                        .left(px(10.))
                        .right(px(10.))
                        .h(px(2.))
                        .bg(a.accent.accent);
                    el.child(if segment {
                        line.top_0()
                    } else {
                        line.bottom_0()
                    })
                })
                .text_color(if on {
                    a.base.text.primary.0
                } else {
                    a.base.text.secondary.0
                })
                .child(
                    Icon::new(icon)
                        .size(px(a.base.icon.size_small))
                        .text_color(if on {
                            a.accent.accent
                        } else {
                            a.base.text.secondary.0
                        }),
                )
                .child(label)
                .children(extra)
                .child(widgets::keycap(key, cx))
                .on_click(cx.listener(move |this, _, window, cx| this.set_tab(which, window, cx)))
        };
        let agent = tab(
            "tab-agent",
            Tab::Agent,
            IconName::Terminal,
            "Agent",
            "⌃1",
            view.live
                .then(|| widgets::live_dot("tab-live", cx).into_any_element()),
            cx,
        );
        let shell = tab(
            "tab-shell",
            Tab::Shell,
            IconName::SquareTerminal,
            "Shell",
            "⌃2",
            None,
            cx,
        );
        let flip = |label: &'static str, stream: bool, on: bool, cx: &mut Context<Self>| {
            div()
                .id(label)
                .px(px(9.))
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(a.frame.radius.chip))
                .cursor_pointer()
                .text_color(if on {
                    a.base.text.primary.0
                } else {
                    a.base.text.tertiary.0
                })
                .when(on, |el| el.bg(a.base.fill.raised.0))
                .when(!on, |el| {
                    el.hover(|el| el.text_color(a.base.text.secondary.0))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(p) = &this.agent
                        && p.read(cx).on_stream() != Some(stream)
                    {
                        p.update(cx, |p, cx| p.flip(window, cx));
                    }
                }))
                .child(label)
        };
        let stream = match self.tab {
            Tab::Agent => self.agent.as_ref().and_then(|p| p.read(cx).on_stream()),
            Tab::Shell => None,
        };
        let views = stream.map(|on| {
            a.text(div(), &a.base.text_style.meta)
                .mr(px(8.))
                .p(px(2.))
                .flex()
                .items_center()
                .gap(px(2.))
                .rounded(px(a.frame.radius.button))
                .bg(a.base.surface.well.0)
                .child(flip("Stream", true, on, cx))
                .child(flip("Terminal", false, !on, cx))
                .child(div().px(px(4.)).child(widgets::keycap("⌘T", cx)))
        });
        let meta = match self.tab {
            Tab::Agent => None,
            Tab::Shell => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Icon::new(IconName::Folder)
                            .size(px(a.base.icon.size_small))
                            .text_color(a.accent.accent),
                    )
                    .child(div().min_w_0().truncate().child(home(&view.dir))),
            ),
        };
        div()
            .h(px(l.tab_bar_height))
            .flex_shrink_0()
            .flex()
            .items_center()
            .when(!segment, |el| el.px(px(8.)).gap(px(4.)))
            .border_b_1()
            .border_color(hairline)
            .child(agent)
            .child(shell)
            .child(div().flex_1().min_w(px(16.)))
            .children(meta.map(|m| {
                a.text(m, &a.base.text_style.mono_meta)
                    .min_w_0()
                    .overflow_hidden()
                    .px(px(16.))
                    .text_color(a.base.text.tertiary.0)
            }))
            .children(views)
    }

    fn render_agent(&self, view: &UnitView, a: &Appearance, cx: &mut Context<Self>) -> AnyElement {
        if let Some(agent) = &self.agent {
            return div().size_full().child(agent.clone()).into_any_element();
        }
        let button = widgets::button(
            "start",
            if view.resumable {
                "Resume agent"
            } else {
                "Start agent"
            },
            "⌘↵",
            true,
            cx,
        )
        .shadow(vec![BoxShadow {
            color: a.accent.soft,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(4.),
            inset: false,
        }])
        .on_click(cx.listener(|this, _, window, cx| this.start(window, cx)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .child(
                div()
                    .text_color(a.base.text.secondary.0)
                    .child(match &self.error {
                        Some(e) => e.clone(),
                        None if view.resumable => {
                            "The agent is not running. Its conversation can be resumed.".into()
                        }
                        None => "No agent yet.".into(),
                    }),
            )
            .child(button)
            .into_any_element()
    }
}

impl Screen for UnitScreen {
    fn title(&self, _: &App) -> SharedString {
        self.view
            .as_ref()
            .map(|v| v.title.clone().into())
            .unwrap_or_else(|| self.slug.clone().into())
    }

    fn live(&self, _: &App) -> bool {
        self.view.as_ref().is_some_and(|v| v.live)
    }

    fn status(&self, cx: &App) -> Option<AnyElement> {
        let view = self.view.as_ref()?;
        Some(status(view, &appearance::get(cx)).into_any_element())
    }

    /// None: a terminal's keys go to the program, and the tabs show their own.
    fn hints(&self) -> Vec<Hint> {
        Vec::new()
    }

    fn unit(&self, _: &App) -> Option<String> {
        Some(self.slug.clone())
    }

    /// The unit's actions, then its PRs: `pr:` narrows to them.
    fn commands(&self, _: &App) -> Vec<crate::Command> {
        let mut out = commands::for_unit(&self.slug);
        if let Some(view) = &self.view {
            out.extend(view.prs.iter().map(pr_command));
        }
        out
    }
}

impl Focusable for UnitScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let focus = match self.tab {
            Tab::Agent => self.agent.as_ref().map(|t| t.read(cx).focus_handle(cx)),
            Tab::Shell => self.shell.as_ref().map(|t| t.read(cx).focus_handle()),
        };
        focus.unwrap_or_else(|| self.focus_handle.clone())
    }
}

impl Render for UnitScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let root = div()
            .key_context("Unit")
            .track_focus(&self.focus_handle)
            .size_full()
            .on_action(cx.listener(|this, _: &StartAgent, window, cx| this.start(window, cx)))
            .on_action(cx.listener(|this, _: &AgentTab, w, cx| this.set_tab(Tab::Agent, w, cx)))
            .on_action(cx.listener(|this, _: &ShellTab, w, cx| this.set_tab(Tab::Shell, w, cx)));
        let Some(view) = self.view.clone() else {
            return root.child(
                widgets::panel(Surface::Card, cx)
                    .p(px(18.))
                    .text_color(a.base.text.secondary.0)
                    .child(self.error.clone().unwrap_or_else(|| "Loading…".into())),
            );
        };
        let body = match self.tab {
            Tab::Agent => self.render_agent(&view, &a, cx),
            Tab::Shell => div()
                .size_full()
                .children(self.shell.clone())
                .into_any_element(),
        };
        let pane = widgets::panel(Surface::Terminal, cx)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_tabs(&view, &a, cx))
            .child(div().flex_1().min_h_0().child(body));
        root.child(pane.size_full())
    }
}

/// Whose turn it is, progress, the next task and how long since the unit
/// opened, compact for the toolbar.
fn status(view: &UnitView, a: &Appearance) -> Div {
    let s = &a.base.status;
    let (status, label) = match &view.turn {
        Turn::Agent => (s.working, "Working".to_string()),
        Turn::Asking => (s.warn, "Agent is asking".to_string()),
        Turn::You => (s.warn, "Your turn".to_string()),
        Turn::Waiting(name) => (s.owed, format!("Waiting on {name}")),
        Turn::Deferred => (s.deferred, "Deferred".to_string()),
        Turn::Done => (s.deferred, "Closed".to_string()),
    };
    let (done, total) = view.progress;
    let pips = &a.base.progress_pips;
    let next = view.tasks.iter().find(|t| !t.done);
    a.text(div(), &a.base.text_style.meta)
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            div()
                .flex_shrink_0()
                .px(px(8.))
                .py(px(1.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .bg(a.tint(status))
                .text_size(px(12.))
                .text_color(status.color.0)
                .font_weight(FontWeight::MEDIUM)
                .child(div().size(px(6.)).rounded_full().bg(status.color.0))
                .child(label),
        )
        .when(total > 0, |el| {
            el.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .gap(px(pips.gap))
                            .children((0..total.min(10)).map(|i| {
                                div()
                                    .w(px(pips.width))
                                    .h(px(pips.height))
                                    .rounded_full()
                                    .bg(if i < done {
                                        a.accent.accent
                                    } else {
                                        pips.empty.0
                                    })
                            })),
                    )
                    .child(
                        a.text(div(), &a.base.text_style.mono_meta)
                            .text_color(a.base.text.secondary.0)
                            .child(format!("{done}/{total}")),
                    ),
            )
        })
        .when_some(next, |el, t| {
            el.child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(widgets::owner(&t.who, a))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(a.base.text.primary.0)
                            .child(t.what.clone()),
                    ),
            )
        })
        .when_some(view.opened, |el, opened| {
            el.child(
                a.text(div(), &a.base.text_style.mono_meta)
                    .flex_shrink_0()
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(a.frame.radius.chip))
                    .bg(a.base.fill.raised.0)
                    .text_color(a.base.text.secondary.0)
                    .child(Icon::new(IconName::Clock).size(px(a.base.icon.size_small)))
                    .child(match fmt::ago(opened).as_str() {
                        "now" => "started now".to_string(),
                        t => format!("started {t} ago"),
                    }),
            )
        })
}

/// Opens the PR on GitHub; says its state at the right.
fn pr_command(pr: &UnitPr) -> crate::Command {
    let title = match &pr.title {
        Some(t) => format!("{} · {t}", pr.label),
        None => pr.label.clone(),
    };
    let (url, label) = (pr.url.clone(), pr.label.clone());
    crate::Command::new("PR", title, move |window, cx| match &url {
        Some(url) => cx.open_url(url),
        None => crate::report(
            Err(anyhow::anyhow!(
                "no link for {label}: name its owner (owner/repo#n), or set [github] org"
            )),
            window,
            cx,
        ),
    })
    .icon(IconName::GitPullRequest)
    .aside(pr.state.clone().unwrap_or_else(|| "unknown".into()))
}

/// `path` with the home directory as `~`.
fn home(path: &std::path::Path) -> String {
    let s = path.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}
