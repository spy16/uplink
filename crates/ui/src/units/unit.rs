//! One unit: a strip of where it stands, then its agent's terminal, its
//! brief and tasks, and a shell in its folder, a tab each.

use crate::px;
use gpui::{
    AnyElement, App, BoxShadow, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Hsla,
    SharedString, Task, Window, actions, div, point, prelude::*, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::text::TextView;
use uplink_api::{TaskView, Turn, UnitView};

use super::commands;
use crate::appearance::{self, Appearance, Surface, TabStyle};
use crate::terminal::Terminal;
use crate::{Hint, Screen, Span, ctx, widgets};

actions!(
    unit,
    [
        StartAgent, AgentTab, BriefTab, ShellTab, NextTask, PrevTask, ToggleTask, AddTask
    ]
);

/// The brief's column.
const MEASURE: f32 = 680.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Agent,
    Brief,
    Shell,
}

pub struct UnitScreen {
    slug: String,
    view: Option<UnitView>,
    agent: Option<Entity<Terminal>>,
    shell: Option<Entity<Terminal>>,
    tab: Tab,
    /// The highlighted task on the brief, by index.
    task: Option<usize>,
    error: Option<SharedString>,
    focus_handle: FocusHandle,
    brief_focus: FocusHandle,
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
            tab: Tab::Agent,
            task: None,
            error: None,
            focus_handle: cx.focus_handle(),
            brief_focus: cx.focus_handle(),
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
        self.set_tab(Tab::Agent, window, cx);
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
            Tab::Agent => self.agent.as_ref().map(|t| t.read(cx).focus_handle()),
            Tab::Shell => self.shell.as_ref().map(|t| t.read(cx).focus_handle()),
            Tab::Brief => Some(self.brief_focus.clone()),
        };
        window.focus(&focus.unwrap_or_else(|| self.focus_handle.clone()), cx);
        cx.notify();
    }

    fn step_task(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.view.as_ref().map_or(0, |v| v.tasks.len());
        if n == 0 {
            return;
        }
        self.task = Some(match self.task {
            Some(at) => (at as isize + delta).clamp(0, n as isize - 1) as usize,
            None => 0,
        });
        cx.notify();
    }

    fn toggle_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self
            .task
            .and_then(|at| self.view.as_ref()?.tasks.get(at).cloned())
        else {
            return;
        };
        let result = ctx::host(cx)
            .units(&ctx::workspace(cx))
            .and_then(|u| u.set_done(&self.slug, task.index, !task.done));
        crate::report(result, window, cx);
        self.reload(cx);
    }

    fn render_strip(&self, view: &UnitView, a: &Appearance, cx: &App) -> Div {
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
        let (live, live_label) = if view.live {
            (s.working.color.0, "agent running")
        } else {
            (a.base.text.chrome.alpha(0.3), "agent offline")
        };
        widgets::panel(Surface::Card, cx)
            .h(px(a.frame.layout.status_strip_height))
            .flex_shrink_0()
            .px(px(a.frame.layout.panel_padding_x))
            .flex()
            .items_center()
            .gap(px(18.))
            .child(
                a.text(div(), &a.base.text_style.meta)
                    .px(px(10.))
                    .py(px(3.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded_full()
                    .bg(a.tint(status))
                    .text_color(status.color.0)
                    .font_weight(FontWeight::MEDIUM)
                    .child(glow_dot(status.color.0, 7.))
                    .child(label),
            )
            .when(total > 0, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex()
                                .gap(px(pips.gap))
                                .children((0..total.min(10)).map(|i| {
                                    div().w(px(16.)).h(px(5.)).rounded_full().bg(if i < done {
                                        a.accent.accent
                                    } else {
                                        pips.empty.0
                                    })
                                })),
                        )
                        .child(
                            a.text(div(), &a.base.text_style.mono_meta)
                                .text_color(a.base.text.secondary.0)
                                .child(format!("{done} of {total}")),
                        ),
                )
            })
            .when_some(next, |el, t| {
                el.child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(a.base.text.tertiary.0)
                                .child("Next"),
                        )
                        .child(owner(&t.who, a))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(t.what.clone()),
                        ),
                )
            })
            .child(div().flex_1())
            .children(view.prs.iter().map(|pr| {
                a.text(div(), &a.base.text_style.mono_meta)
                    .flex_shrink_0()
                    .px(px(7.))
                    .rounded(px(a.frame.radius.chip))
                    .bg(a.base.fill.raised.0)
                    .text_color(a.base.text.secondary.0)
                    .child(pr.clone())
            }))
            .child(
                a.text(div(), &a.base.text_style.meta)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(a.base.text.secondary.0)
                    .child(div().size(px(7.)).rounded_full().bg(live))
                    .child(live_label),
            )
    }

    fn render_tabs(&self, view: &UnitView, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let l = &a.frame.layout;
        let hairline = a.frame.panel.hairline.0;
        let segment = l.tab_style == TabStyle::Segment;
        let (done, total) = view.progress;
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
                            .when(on, |el| el.bg(a.base.surface.terminal.alpha(0.6)))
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
        let live = if view.live {
            a.base.status.working.color.0
        } else {
            a.base.text.chrome.alpha(0.3)
        };
        let agent = tab(
            "tab-agent",
            Tab::Agent,
            IconName::Terminal,
            "Agent",
            "⌃1",
            Some(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .bg(live)
                    .into_any_element(),
            ),
            cx,
        );
        let brief = tab(
            "tab-brief",
            Tab::Brief,
            IconName::FileText,
            "Brief",
            "⌃2",
            (total > 0).then(|| {
                a.text(div(), &a.base.text_style.mono_meta)
                    .text_color(a.base.text.tertiary.0)
                    .child(format!("{done}/{total}"))
                    .into_any_element()
            }),
            cx,
        );
        let shell = tab(
            "tab-shell",
            Tab::Shell,
            IconName::SquareTerminal,
            "Shell",
            "⌃3",
            None,
            cx,
        );
        let meta = match self.tab {
            Tab::Agent => Some(div().child(if view.live {
                "agent running"
            } else {
                "agent stopped"
            })),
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
            Tab::Brief => None,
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
            .child(brief)
            .child(shell)
            .child(div().flex_1().min_w(px(16.)))
            .children(meta.map(|m| {
                a.text(m, &a.base.text_style.mono_meta)
                    .min_w_0()
                    .overflow_hidden()
                    .px(px(16.))
                    .text_color(a.base.text.tertiary.0)
            }))
    }

    fn render_agent(&self, view: &UnitView, a: &Appearance, cx: &mut Context<Self>) -> AnyElement {
        if let Some(agent) = &self.agent {
            return div()
                .size_full()
                .py(px(14.))
                .px(px(18.))
                .child(agent.clone())
                .into_any_element();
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
                    .child(if view.resumable {
                        "The agent is not running. Its conversation can be resumed."
                    } else {
                        "No agent yet."
                    }),
            )
            .child(button)
            .into_any_element()
    }

    fn render_brief(&self, view: &UnitView, a: &Appearance, cx: &mut Context<Self>) -> AnyElement {
        let label = &a.base.text_style.label;
        let (done, total) = view.progress;
        let next = view.tasks.iter().find(|t| !t.done);
        let yours = next.is_some_and(|t| t.who == "you");
        let progress = match next {
            Some(t) => format!(
                "{done} of {total} done · next is {}",
                if yours {
                    "yours".into()
                } else {
                    format!("@{}", t.who)
                }
            ),
            None => format!("{done} of {total} done"),
        };
        let rows = view.tasks.iter().enumerate().map(|(i, t)| {
            let is_next = next.is_some_and(|n| n.index == t.index);
            task_row(t, is_next && t.who == "you", self.task == Some(i), a, cx)
        });
        div()
            .id("brief")
            .key_context("UnitBrief")
            .track_focus(&self.brief_focus)
            .size_full()
            .overflow_y_scroll()
            .bg(a.surface(Surface::Reading))
            .on_action(cx.listener(|this, _: &NextTask, _, cx| this.step_task(1, cx)))
            .on_action(cx.listener(|this, _: &PrevTask, _, cx| this.step_task(-1, cx)))
            .on_action(cx.listener(|this, _: &ToggleTask, w, cx| this.toggle_task(w, cx)))
            .on_action(
                cx.listener(|this, _: &AddTask, w, cx| {
                    commands::add_task(this.slug.clone(), w, cx)
                }),
            )
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(MEASURE))
                    .px(px(24.))
                    .pt(px(36.))
                    .pb(px(32.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        a.text(div(), &a.base.text_style.display)
                            .text_size(px(28.))
                            .child(view.title.clone()),
                    )
                    .when(total > 0, |el| {
                        el.child(
                            a.text(div(), &a.base.text_style.mono_meta)
                                .text_color(a.base.text.secondary.0)
                                .child(progress),
                        )
                    })
                    .when(!view.brief.is_empty(), |el| {
                        el.child(
                            a.text(div(), &a.base.text_style.prose)
                                .pt(px(8.))
                                .child(TextView::markdown("brief-md", view.brief.clone())),
                        )
                    })
                    .child(
                        a.text(div(), label)
                            .pt(px(18.))
                            .text_color(a.base.text.tertiary.0)
                            .child(label.case("Tasks")),
                    )
                    .child(div().flex().flex_col().gap(px(2.)).children(rows))
                    .child(div().pt(px(6.)).child(widgets::hint("T", "Add task", cx))),
            )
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

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        vec![Span::mono(format!(
            "{} · {}",
            self.slug,
            ctx::workspace(cx)
        ))]
    }

    fn hints(&self) -> Vec<Hint> {
        match self.tab {
            Tab::Agent => vec![
                Hint::new("", "Typing goes to the agent"),
                Hint::new("⌘↵", "Start"),
                Hint::new("⌃1 ⌃2 ⌃3", "Agent · Brief · Shell"),
            ],
            Tab::Shell => vec![
                Hint::new("", "Typing goes to the shell"),
                Hint::new("⌃1 ⌃2 ⌃3", "Agent · Brief · Shell"),
            ],
            Tab::Brief => vec![
                Hint::new("J K", "Move"),
                Hint::new("Space", "Done"),
                Hint::new("T", "Add task"),
                Hint::new("⌃1 ⌃2 ⌃3", "Agent · Brief · Shell"),
            ],
        }
    }

    fn commands(&self, _: &App) -> Vec<crate::Command> {
        commands::for_unit(&self.slug)
    }
}

impl Focusable for UnitScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let terminal = match self.tab {
            Tab::Agent => &self.agent,
            Tab::Shell => &self.shell,
            Tab::Brief => return self.brief_focus.clone(),
        };
        terminal
            .as_ref()
            .map_or_else(|| self.focus_handle.clone(), |t| t.read(cx).focus_handle())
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
            .on_action(cx.listener(|this, _: &BriefTab, w, cx| this.set_tab(Tab::Brief, w, cx)))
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
            Tab::Brief => self.render_brief(&view, &a, cx),
            Tab::Shell => div()
                .size_full()
                .py(px(14.))
                .px(px(18.))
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
        root.child(widgets::stack([self.render_strip(&view, &a, cx), pane], cx).size_full())
    }
}

/// `@who`, yours in the accent.
fn owner(who: &str, a: &Appearance) -> Div {
    let (fill, text) = match who {
        "you" => (a.accent.soft, a.accent.accent),
        "agent" => (
            a.base
                .owner_tag
                .agent
                .tint
                .0
                .alpha(a.base.owner_tag.agent.tint_alpha),
            a.base.owner_tag.agent.color.0,
        ),
        _ => (
            a.base
                .owner_tag
                .other
                .tint
                .0
                .alpha(a.base.owner_tag.other.tint_alpha),
            a.base.owner_tag.other.color.0,
        ),
    };
    a.text(div(), &a.base.text_style.mono_meta)
        .flex_shrink_0()
        .px(px(6.))
        .rounded(px(a.frame.radius.chip))
        .bg(fill)
        .text_color(text)
        .child(format!("@{who}"))
}

fn task_row(t: &TaskView, mine: bool, at: bool, a: &Appearance, cx: &App) -> Div {
    div()
        .py(px(a.base.rows.task_row.padding_y))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(12.))
        .rounded(px(a.frame.radius.control))
        .border_1()
        .border_color(gpui::transparent_black())
        .when(mine, |el| el.bg(a.accent.soft).border_color(a.accent.line))
        .when(at, |el| {
            el.border_color(a.accent.line).shadow(vec![BoxShadow {
                color: a.accent.glow,
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }])
        })
        .child(widgets::checkbox(t.done, 17., cx))
        .child(owner(&t.who, a))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(15.))
                .line_height(relative(1.5))
                .when(t.done, |el| {
                    el.line_through().text_color(a.base.text.tertiary.0)
                })
                .child(t.what.clone()),
        )
}

/// A dot with a soft halo of its own colour.
fn glow_dot(color: Hsla, size: f32) -> Div {
    div()
        .size(px(size))
        .rounded_full()
        .bg(color)
        .shadow(vec![BoxShadow {
            color: color.alpha(0.6),
            offset: point(px(0.), px(0.)),
            blur_radius: px(8.),
            spread_radius: px(0.),
            inset: false,
        }])
}

/// `path` with the home directory as `~`.
fn home(path: &std::path::Path) -> String {
    let s = path.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}
