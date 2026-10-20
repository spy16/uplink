//! One unit: its agent's own terminal in the centre, a strip of where it
//! stands above, and an inspector with the brief and a shell beside.

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, SharedString, Task, Window, actions, div,
    prelude::*, px, rgb,
};
use gpui_kit::component::text::TextView;
use uplink_api::{Turn, UnitView};

use crate::terminal::Terminal;
use crate::{Hint, Screen, ctx, theme};

actions!(unit, [ToggleInspector, NextTab, StartAgent]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Brief,
    Shell,
}

pub struct UnitScreen {
    slug: String,
    view: Option<UnitView>,
    agent: Option<Entity<Terminal>>,
    shell: Option<Entity<Terminal>>,
    inspector: bool,
    tab: Tab,
    error: Option<SharedString>,
    focus_handle: FocusHandle,
    _events: Task<()>,
}

impl UnitScreen {
    pub fn new(slug: String, cx: &mut Context<Self>) -> Self {
        let events = ctx::subscribe(cx, |this, event, cx| {
            if ctx::concerns(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            slug,
            view: None,
            agent: None,
            shell: None,
            inspector: true,
            tab: Tab::Brief,
            error: None,
            focus_handle: cx.focus_handle(),
            _events: events,
        };
        screen.reload(cx);
        let host = ctx::host(cx);
        if let Ok(units) = host.units(&ctx::workspace(cx)) {
            let _ = units.seen(&screen.slug);
        }
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let view = host
            .units(&ctx::workspace(cx))
            .and_then(|units| units.unit(&self.slug));
        match view {
            Ok(view) => {
                if view.live && self.agent.is_none() {
                    self.attach(cx);
                }
                self.view = Some(view);
            }
            Err(e) => self.error = Some(e.to_string().into()),
        }
        cx.notify();
    }

    fn attach(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let Ok(units) = host.units(&ctx::workspace(cx)) else {
            return;
        };
        let attach = units.attach(&self.slug);
        match Terminal::spawn(&self.slug, &attach.argv, &attach.env, None, cx) {
            Ok(t) => self.agent = Some(t),
            Err(e) => self.error = Some(format!("attach: {e}").into()),
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let started = ctx::host(cx)
            .units(&ctx::workspace(cx))
            .and_then(|units| units.start(&self.slug));
        if let Err(e) = started {
            self.error = Some(e.to_string().into());
        }
        self.agent = None;
        self.reload(cx);
        if let Some(agent) = &self.agent {
            window.focus(&agent.read(cx).focus_handle(), cx);
        }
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
        self.inspector = true;
        if tab == Tab::Shell {
            self.open_shell(cx);
            if let Some(shell) = &self.shell {
                window.focus(&shell.read(cx).focus_handle(), cx);
            }
        }
        cx.notify();
    }

    fn render_strip(&self, view: &UnitView) -> impl IntoElement {
        let (dot, label) = match &view.turn {
            Turn::Agent => (theme::ACCENT, "Working".to_string()),
            Turn::Asking => (theme::ORANGE, "Asking".to_string()),
            Turn::You => (theme::ORANGE, "Your turn".to_string()),
            Turn::Waiting(name) => (theme::PURPLE, format!("Waiting on {name}")),
            Turn::Deferred => (theme::GRAY, "Deferred".to_string()),
            Turn::Done => (theme::GRAY, "Closed".to_string()),
        };
        div()
            .h(px(38.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(18.))
            .px(px(18.))
            .bg(rgb(theme::FOOTER))
            .border_b_1()
            .border_color(rgb(theme::SEPARATOR))
            .text_xs()
            .text_color(rgb(theme::TEXT_MUTED))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().size(px(7.)).rounded_full().bg(rgb(dot)))
                    .child(div().text_color(rgb(theme::TEXT)).child(label)),
            )
            .child(
                div()
                    .text_color(rgb(theme::TEXT))
                    .child(format!("{} of {}", view.progress.0, view.progress.1)),
            )
            .when_some(view.next.clone(), |el, next| {
                el.child(
                    div()
                        .flex()
                        .gap_1()
                        .child("Next:")
                        .child(div().text_color(rgb(theme::TEXT)).child(next)),
                )
            })
            .child(div().flex_1())
            .children(view.prs.iter().map(|pr| chip(pr.clone())))
            .children(
                view.checkouts
                    .iter()
                    .map(|c| div().child(format!("{} @ {}", c.repo, c.branch))),
            )
    }

    fn render_agent(&self, view: &UnitView, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.agent {
            Some(agent) => div()
                .size_full()
                .rounded(px(8.))
                .overflow_hidden()
                .border_1()
                .border_color(rgb(0x2c2c2f))
                .child(agent.clone())
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .rounded(px(8.))
                .bg(rgb(theme::TERMINAL))
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(if view.resumable {
                            "The agent is not running. Its conversation can be resumed."
                        } else {
                            "No agent yet."
                        }),
                )
                .child(
                    div()
                        .id("start")
                        .px_3()
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(rgb(theme::ACCENT))
                        .text_color(rgb(theme::TEXT_STRONG))
                        .cursor_pointer()
                        .child(if view.resumable {
                            "Resume agent  ⌘↵"
                        } else {
                            "Start agent  ⌘↵"
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
                )
                .into_any_element(),
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .when(view.turn == Turn::Asking, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(8.))
                        .bg(rgb(theme::WARNING_BG))
                        .border_1()
                        .border_color(rgb(theme::WARNING_EDGE))
                        .child(
                            div()
                                .text_color(rgb(theme::TEXT_STRONG))
                                .child("The agent is asking"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::WARNING_TEXT))
                                .child("Answer in the terminal below"),
                        ),
                )
            })
            .child(div().flex_1().min_h_0().child(body))
    }

    fn render_inspector(&self, view: &UnitView, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |id: &'static str, label: &'static str, which: Tab, cx: &mut Context<Self>| {
            let on = self.tab == which;
            div()
                .id(id)
                .h(px(22.))
                .px_4()
                .flex()
                .items_center()
                .rounded(px(5.))
                .text_xs()
                .cursor_pointer()
                .when(on, |el| {
                    el.bg(rgb(theme::CONTROL_EDGE))
                        .text_color(rgb(theme::TEXT_STRONG))
                })
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| this.set_tab(which, window, cx)))
        };
        let content = match self.tab {
            Tab::Brief => div()
                .id("brief")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(20.))
                .pb(px(20.))
                .child(TextView::markdown("brief-md", view.body.clone()))
                .into_any_element(),
            Tab::Shell => div()
                .flex_1()
                .min_h_0()
                .children(self.shell.clone())
                .into_any_element(),
        };
        div()
            .w(px(380.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(theme::SIDEBAR))
            .border_l_1()
            .border_color(rgb(theme::EDGE))
            .child(
                div().p_3().flex().justify_center().child(
                    div()
                        .flex()
                        .p(px(2.))
                        .rounded(px(7.))
                        .bg(rgb(0x1c1c1e))
                        .border_1()
                        .border_color(rgb(theme::SEPARATOR))
                        .child(tab("tab-brief", "Brief", Tab::Brief, cx))
                        .child(tab("tab-shell", "Shell", Tab::Shell, cx)),
                ),
            )
            .child(content)
    }
}

fn chip(label: String) -> impl IntoElement {
    div()
        .px_2()
        .py(px(2.))
        .rounded(px(6.))
        .bg(rgb(theme::CHIP))
        .border_1()
        .border_color(rgb(0x3d3d40))
        .text_color(rgb(theme::TEXT))
        .child(label)
}

impl Screen for UnitScreen {
    fn title(&self, _: &App) -> SharedString {
        self.view
            .as_ref()
            .map(|v| v.title.clone().into())
            .unwrap_or_else(|| self.slug.clone().into())
    }

    fn subtitle(&self, cx: &App) -> Option<SharedString> {
        Some(format!("{} · {}", self.slug, ctx::workspace(cx)).into())
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint {
                key: "",
                label: "Typing goes to the agent",
            },
            Hint {
                key: "⌘]",
                label: "Inspector",
            },
            Hint {
                key: "⌘⇧]",
                label: "Next tab",
            },
            Hint {
                key: "⌘↵",
                label: "Start",
            },
            Hint {
                key: "⌘[",
                label: "Back",
            },
        ]
    }
}

impl Focusable for UnitScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.agent {
            Some(agent) => agent.read(cx).focus_handle(),
            None => self.focus_handle.clone(),
        }
    }
}

impl Render for UnitScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .key_context("Unit")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| {
                this.inspector = !this.inspector;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                let next = match this.tab {
                    Tab::Brief => Tab::Shell,
                    Tab::Shell => Tab::Brief,
                };
                this.set_tab(next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &StartAgent, window, cx| this.start(window, cx)));
        let Some(view) = self.view.clone() else {
            return root.child(
                div()
                    .p_4()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(self.error.clone().unwrap_or_else(|| "Loading…".into())),
            );
        };
        root.child(self.render_strip(&view)).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(self.render_agent(&view, cx))
                .when(self.inspector, |el| {
                    el.child(self.render_inspector(&view, cx))
                }),
        )
    }
}
