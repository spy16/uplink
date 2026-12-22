use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, KeyBinding, SharedString,
    Task, WeakEntity, Window, actions, div, prelude::*, px,
};
use gpui_kit::assets::IconName as AnyIcon;
use gpui_kit::component::{Icon, IconName};
use uplink_api::{Kind, Target};
use uplink_ui::appearance::{self, Surface};
use uplink_ui::list::{List, Row, Section};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, ctx, fmt, navigate, unit_route,
    widgets,
};

use crate::api::{self, ID, REMINDERS, ScheduleView};

actions!(schedules, [Toggle, RunNow, Delete, Done, OpenUnit]);

/// The entries panel's header and padding, around its rows.
const ENTRIES_CHROME: f32 = 48.;
const ENTRIES_MAX: f32 = 380.;

pub struct SchedulesUi;

struct SchedulesScreen {
    list: Entity<List<Entry>>,
    entries: Vec<ScheduleView>,
    loading: Task<()>,
    _events: Task<()>,
}

struct Entry(ScheduleView, WeakEntity<SchedulesScreen>);

fn route() -> Route {
    Route::new(ID, "list")
}

impl UiPlugin for SchedulesUi {
    fn id(&self) -> &'static str {
        ID
    }

    /// Failed entries and reminders that rang, from the board's rows.
    fn pages(&self, cx: &App) -> Vec<Page> {
        let board = uplink_ui::board(cx);
        let ours = || {
            board
                .sections
                .iter()
                .flat_map(|s| &s.rows)
                .filter(|r| matches!(r.target, Target::Plugin { plugin, .. } if plugin == ID))
        };
        let rang = ours().filter(|r| r.kind == Kind::Reminder).count();
        let failed = ours().count() - rang;
        vec![
            Page {
                route: Route::new(ID, REMINDERS),
                title: "Reminders".into(),
                icon: gpui_kit::assets::IconName::Bell,
                pinned: false,
                badge: (rang > 0).then_some(rang),
                live: None,
                alert: rang > 0,
            },
            Page {
                route: route(),
                title: "Schedules".into(),
                icon: gpui_kit::assets::IconName::Calendar,
                pinned: false,
                badge: (failed > 0).then_some(failed),
                live: None,
                alert: failed > 0,
            },
        ]
    }

    fn open(&self, _: &Route, _: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        Some(Box::new(cx.new(SchedulesScreen::new)))
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        vec![
            Command::new("Go to", "Schedules", |window, cx| {
                navigate(route(), window, cx)
            })
            .icon(IconName::Calendar),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let keys = Some("Schedules && !Input");
        vec![
            KeyBinding::new("space", Toggle, keys),
            KeyBinding::new("r", RunNow, keys),
            KeyBinding::new("d", Done, keys),
            KeyBinding::new("enter", OpenUnit, keys),
            KeyBinding::new("cmd-backspace", Delete, keys),
        ]
    }
}

impl SchedulesScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let list = cx.new(List::new);
        let events = ctx::subscribe(cx, |this, event, cx| {
            if ctx::from_plugin(event, ID, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            list,
            entries: Vec::new(),
            loading: Task::ready(()),
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = ctx::load(
            cx,
            |host, ws| api::list(host, ws).unwrap_or_default(),
            |this, entries, cx| this.show(entries, cx),
        );
    }

    fn show(&mut self, entries: Vec<ScheduleView>, cx: &mut Context<Self>) {
        self.entries = entries;
        let screen = cx.entity().downgrade();
        let rows: Vec<Entry> = self
            .entries
            .iter()
            .map(|e| Entry(e.clone(), screen.clone()))
            .collect();
        let (rang, rest): (Vec<Entry>, Vec<Entry>) =
            rows.into_iter().partition(|e: &Entry| e.0.rang.is_some());
        let mut sections = Vec::new();
        if !rang.is_empty() {
            sections.push(Section {
                title: "Reminders".into(),
                color: Some(appearance::get(cx).base.status.warn.color.0),
                aside: None,
                foldable: false,
                rows: rang,
            });
        }
        sections.push(Section {
            title: "Entries".into(),
            color: None,
            aside: None,
            foldable: false,
            rows: rest,
        });
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<ScheduleView> {
        let key = self.list.read(cx).selected()?;
        self.entries.iter().find(|e| &e.key == key).cloned()
    }

    fn toggle(&mut self, s: ScheduleView, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        ctx::act(
            window,
            cx,
            move |host, ws| api::set_enabled(host, ws, &s.key, !s.enabled),
            move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.reload(cx));
            },
        );
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected(cx) else { return };
        let this = cx.entity().downgrade();
        ctx::act(
            window,
            cx,
            move |host, ws| api::remove(host, ws, &s.key),
            move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.reload(cx));
            },
        );
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected(cx).filter(|s| s.rang.is_some()) else {
            return;
        };
        let this = cx.entity().downgrade();
        ctx::act(
            window,
            cx,
            move |host, ws| api::done(host, ws, &s.key),
            move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.reload(cx));
            },
        );
    }

    fn open_unit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(unit) = self.selected(cx).and_then(|s| s.unit) {
            navigate(unit_route(&unit), window, cx);
        }
    }

    fn run_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected(cx) else { return };
        let this = cx.entity().downgrade();
        ctx::act(
            window,
            cx,
            move |host, ws| api::run_now(host, ws, &s.key).map(|_| ()),
            move |_, _, cx| {
                let _ = this.update(cx, |this, cx| this.reload(cx));
            },
        );
    }
}

impl Screen for SchedulesScreen {
    fn title(&self, _: &App) -> SharedString {
        "Schedules".into()
    }

    fn subtitle(&self, _: &App) -> Vec<Span> {
        let on = self.entries.iter().filter(|e| e.enabled).count();
        vec![
            Span::text(format!("{on} of {} on ·", self.entries.len())),
            Span::mono(".uplink/schedules.toml"),
        ]
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("J K", "Move"),
            Hint::new("Space", "On / off"),
            Hint::new("R", "Run now"),
            Hint::new("D", "Done"),
            Hint::new("↵", "Open unit"),
            Hint::new("⌘⌫", "Delete"),
        ]
    }
}

impl Focusable for SchedulesScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle()
    }
}

impl Render for SchedulesScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let hairline = a.frame.panel.hairline.0;
        let selected = self.selected(cx);
        let entries = (self.entries.len() as f32 * (a.base.rows.job_row.height + 2.)
            + ENTRIES_CHROME)
            .min(ENTRIES_MAX);
        let output = selected
            .as_ref()
            .map(|s| s.output.clone())
            .unwrap_or_default();
        let header = selected.as_ref().map(|s| {
            let failed = s.ok == Some(false);
            div()
                .h(px(46.))
                .flex_shrink_0()
                .px(px(18.))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_b_1()
                .border_color(hairline)
                .child(
                    Icon::new(if s.remind {
                        AnyIcon::Bell
                    } else {
                        AnyIcon::Terminal
                    })
                    .size(px(a.base.icon.size))
                    .text_color(a.base.text.secondary.0),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(s.title.clone()),
                )
                .children(s.last.map(|l| {
                    a.text(div(), &a.base.text_style.meta)
                        .text_color(a.base.text.secondary.0)
                        .child(format!("last run {}", fmt::ago(l)))
                }))
                .when(failed, |el| {
                    el.child(widgets::pill(
                        "failed",
                        a.base.status.danger.color.0,
                        a.tint(a.base.status.danger),
                        cx,
                    ))
                })
                .child(div().flex_1())
                .when(s.rang.is_some(), |el| {
                    el.child(
                        widgets::button("done", "Done", "D", true, cx)
                            .h(px(30.))
                            .on_click(cx.listener(|this, _, w, cx| this.done(w, cx))),
                    )
                })
                .child(
                    widgets::button("delete", "Delete", "⌘⌫", false, cx)
                        .h(px(30.))
                        .on_click(cx.listener(|this, _, w, cx| this.delete(w, cx))),
                )
                .child(
                    widgets::button("run-now", "Run now", "R", false, cx)
                        .h(px(30.))
                        .on_click(cx.listener(|this, _, w, cx| this.run_now(w, cx))),
                )
        });
        let reminder = selected.as_ref().filter(|s| s.remind).map(|s| {
            let types = &a.base.text_style;
            let fact = |label: &str, value: String| {
                div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        a.text(div(), &types.label)
                            .w(px(56.))
                            .text_color(a.base.text.tertiary.0)
                            .child(types.label.case(label)),
                    )
                    .child(a.text(div(), &types.mono_meta).child(value))
            };
            div()
                .id("reminder")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(18.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(16.))
                        .line_height(px(24.))
                        .child(s.title.clone()),
                )
                .child(fact(
                    "Unit",
                    s.unit
                        .as_ref()
                        .map_or("—".into(), |u| format!("{u}   ↵ opens it")),
                ))
                .child(fact("When", s.when.clone()))
                .children(s.rang.map(|r| fact("Rang", fmt::ago(r))))
        });
        let lines: Vec<String> = if output.is_empty() {
            vec!["No output yet.".into()]
        } else {
            output.lines().map(str::to_string).collect()
        };
        div()
            .key_context("Schedules")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(a.frame.layout.panel_gap))
            .on_action(cx.listener(|this, _: &Toggle, w, cx| {
                if let Some(s) = this.selected(cx) {
                    this.toggle(s, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &RunNow, w, cx| this.run_now(w, cx)))
            .on_action(cx.listener(|this, _: &Done, w, cx| this.done(w, cx)))
            .on_action(cx.listener(|this, _: &OpenUnit, w, cx| this.open_unit(w, cx)))
            .on_action(cx.listener(|this, _: &Delete, w, cx| this.delete(w, cx)))
            .map(|el| {
                if self.entries.is_empty() {
                    el.child(
                        widgets::panel(Surface::Card, cx)
                            .p(px(18.))
                            .text_color(a.base.text.secondary.0)
                            .child("No schedules. Add entries to .uplink/schedules.toml in the workspace."),
                    )
                } else {
                    el.child(div().h(px(entries)).flex_shrink_0().child(self.list.clone()))
                }
            })
            .child(
                widgets::panel(Surface::Terminal, cx)
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .when(a.hairline(), |el| el.border_t_1().border_color(hairline))
                    .children(header)
                    .children(reminder)
                    .when(!selected.as_ref().is_some_and(|s| s.remind), |el| el.child(
                        a.text(div(), &a.base.text_style.terminal)
                            .id("output")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .py(px(10.))
                            .px(px(18.))
                            .line_height(px(22.))
                            .text_color(a.base.syntax.plain.0)
                            .children(lines.into_iter().map(|l| div().child(l))),
                    )),
            )
    }
}

impl Row for Entry {
    type Id = String;

    fn id(&self) -> String {
        self.0.key.clone()
    }

    fn render(&self, _: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        let a = appearance::get(cx);
        let s = &self.0;
        let st = &a.base.status;
        let status = match (s.enabled, s.inert, s.ok) {
            _ if s.rang.is_some() => ("Rang", st.warn),
            (false, _, _) => ("Off", st.deferred),
            (true, true, _) => ("Inert", st.deferred),
            (true, false, Some(false)) => ("Failed", st.danger),
            (true, false, Some(true)) => ("OK", st.ok),
            (true, false, None) => ("Waiting", st.working),
        };
        let types = &a.base.text_style;
        let when = |label: &str, value: Option<String>, width: f32| {
            div()
                .w(px(width))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    a.text(div(), &types.label)
                        .text_size(px(10.))
                        .text_color(a.base.text.tertiary.0)
                        .child(types.label.case(label)),
                )
                .child(
                    a.text(div(), &types.mono_meta)
                        .text_color(a.base.text.secondary.0)
                        .child(value.unwrap_or_else(|| "—".into())),
                )
        };
        div()
            .h(px(a.base.rows.job_row.height))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child({
                let (entry, screen) = (s.clone(), self.1.clone());
                div()
                    .id(SharedString::from(format!("switch-{}", s.key)))
                    .w(px(36.))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        let entry = entry.clone();
                        let _ = screen.update(cx, |this, cx| this.toggle(entry, window, cx));
                    })
                    .child(widgets::switch(s.enabled, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(s.title.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                a.text(div(), &types.mono_meta)
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .px(px(6.))
                                    .rounded(px(a.frame.radius.chip))
                                    .bg(a.base.fill.raised.0)
                                    .child(s.when.clone()),
                            )
                            .child(
                                a.text(div(), &types.mono_meta)
                                    .min_w_0()
                                    .truncate()
                                    .text_color(a.base.text.secondary.0)
                                    .child(match (s.remind, &s.unit) {
                                        (true, Some(u)) => format!("reminder · {u}"),
                                        (true, None) => "reminder".into(),
                                        (false, _) => s.command.clone(),
                                    }),
                            ),
                    ),
            )
            .child(
                div().w(px(96.)).flex().child(
                    a.text(div(), &types.meta)
                        .text_size(px(11.5))
                        .px(px(8.))
                        .py(px(1.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded_full()
                        .bg(a.tint(status.1))
                        .text_color(status.1.color.0)
                        .child(div().size(px(6.)).rounded_full().bg(status.1.color.0))
                        .child(status.0),
                ),
            )
            .child(when("Next", s.next.map(fmt::ago), 110.))
            .child(when("Ran", s.last.map(fmt::ago), 90.))
            .into_any_element()
    }
}
