use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, SharedString, Task,
    Window, actions, div, prelude::*, px, rgb,
};
use gpui_kit::component::IconName;
use uplink_ui::list::{List, Row, Section};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, ctx, fmt, navigate, report,
    theme,
};

use crate::api::{self, ID, ScheduleView};

actions!(schedules, [Toggle, RunNow]);

pub struct SchedulesUi;

struct SchedulesScreen {
    list: Entity<List<Entry>>,
    entries: Vec<ScheduleView>,
    _events: Task<()>,
}

struct Entry(ScheduleView);

fn route() -> Route {
    Route::new(ID, "list")
}

impl UiPlugin for SchedulesUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, _: &App) -> Vec<Page> {
        vec![Page {
            route: route(),
            title: "Schedules".into(),
            icon: IconName::Calendar,
            pinned: false,
        }]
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
        ]
    }
}

impl SchedulesScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let list = cx.new(List::new);
        let events = ctx::subscribe(cx, |this, event, cx| {
            if ctx::concerns(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            list,
            entries: Vec::new(),
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        self.entries = api::list(&host, &ctx::workspace(cx)).unwrap_or_default();
        let rows = self.entries.iter().cloned().map(Entry).collect();
        let sections = vec![Section {
            title: "Entries".into(),
            color: None,
            aside: None,
            rows,
        }];
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<ScheduleView> {
        let key = self.list.read(cx).selected()?;
        self.entries.iter().find(|e| &e.key == key).cloned()
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected(cx) else { return };
        let host = ctx::host(cx);
        report(
            api::set_enabled(&host, &ctx::workspace(cx), &s.key, !s.enabled),
            window,
            cx,
        );
        self.reload(cx);
    }

    fn run_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected(cx) else { return };
        let host = ctx::host(cx);
        report(
            api::run_now(&host, &ctx::workspace(cx), &s.key).map(|_| ()),
            window,
            cx,
        );
        self.reload(cx);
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
        let output = self.selected(cx).map(|s| s.output).unwrap_or_default();
        div()
            .key_context("Schedules")
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &Toggle, w, cx| this.toggle(w, cx)))
            .on_action(cx.listener(|this, _: &RunNow, w, cx| this.run_now(w, cx)))
            .child(div().flex_1().min_h_0().pt_2().child(self.list.clone()))
            .when(self.entries.is_empty(), |el| {
                el.child(
                    div().p_4().text_color(rgb(theme::TEXT_MUTED)).child(
                        "No schedules. Add entries to .uplink/schedules.toml in the workspace.",
                    ),
                )
            })
            .child(
                div()
                    .h(px(180.))
                    .flex_shrink_0()
                    .p_3()
                    .bg(rgb(theme::TERMINAL))
                    .border_t_1()
                    .border_color(rgb(theme::SEPARATOR))
                    .font_family(theme::MONO)
                    .text_xs()
                    .text_color(rgb(theme::TEXT))
                    .child(if output.is_empty() {
                        "No output yet.".to_string()
                    } else {
                        output
                    }),
            )
    }
}

impl Row for Entry {
    type Id = String;

    fn id(&self) -> String {
        self.0.key.clone()
    }

    fn render(&self, selected: bool, _: &mut Window, _: &mut App) -> AnyElement {
        let s = &self.0;
        let (title, muted) = if selected {
            (theme::TEXT_STRONG, theme::TEXT_ON_SELECTION)
        } else {
            (theme::TEXT, theme::TEXT_MUTED)
        };
        let (dot, status) = match (s.enabled, s.inert, s.ok) {
            (false, _, _) => (theme::GRAY, "Off"),
            (true, true, _) => (theme::GRAY, "Inert"),
            (true, false, Some(false)) => (theme::ORANGE, "Failed"),
            (true, false, Some(true)) => (theme::GREEN, "OK"),
            (true, false, None) => (theme::ACCENT, "Waiting"),
        };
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
                    .child(div().size(px(8.)).rounded_full().bg(rgb(dot)))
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
                                    .child(s.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(muted))
                                    .font_family(theme::MONO)
                                    .child(format!("{}  ·  {}", s.when, s.command)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(70.))
                            .text_xs()
                            .text_color(rgb(muted))
                            .child(status),
                    )
                    .child(
                        div()
                            .w(px(90.))
                            .text_xs()
                            .text_color(rgb(muted))
                            .children(s.next.map(|n| format!("next {}", fmt::ago(n)))),
                    )
                    .child(
                        div()
                            .w(px(80.))
                            .flex()
                            .justify_end()
                            .text_xs()
                            .text_color(rgb(muted))
                            .children(s.last.map(|l| format!("ran {}", fmt::ago(l)))),
                    ),
            )
            .into_any_element()
    }
}
