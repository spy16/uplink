//! What needs you, lane by lane.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, SharedString, Task, Window, div,
    prelude::*, px, rgb,
};
use uplink_api::{Lane, Row as ApiRow, Target};

use super::{AddTask, Close, Defer, Open, Start, Surface, commands, unit_route};
use crate::list::{List, Row, Section};
use crate::{Hint, Route, Screen, ctx, fmt, navigate, theme};

pub struct BoardScreen {
    list: Entity<List<BoardRow>>,
    targets: HashMap<String, Target>,
    counts: [usize; 3],
    _events: Task<()>,
}

struct BoardRow(ApiRow);

impl BoardScreen {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| List::new(px(52.), cx));
        let events = ctx::subscribe(cx, |this, event, cx| {
            if ctx::concerns(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            list,
            targets: HashMap::new(),
            counts: [0; 3],
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        let Ok(units) = host.units(&ctx::workspace(cx)) else {
            return;
        };
        let board = units.board();
        self.counts = [
            board.count(Lane::YourTurn),
            board.count(Lane::Working),
            board.count(Lane::Owed),
        ];
        self.targets = board
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .map(|r| (r.id.clone(), r.target.clone()))
            .collect();
        let sections = board
            .sections
            .into_iter()
            .filter(|s| s.lane != Lane::Pinned)
            .map(|s| Section {
                title: s.lane.title().into(),
                color: Some(lane_color(s.lane)),
                rows: s.rows.into_iter().map(BoardRow).collect(),
            })
            .collect();
        self.list
            .update(cx, |list, cx| list.set_sections(sections, cx));
        cx.notify();
    }

    /// The selected row's unit, if it is one.
    fn selected_unit(&self, cx: &App) -> Option<String> {
        let id = self.list.read(cx).selected()?;
        match self.targets.get(id)? {
            Target::Unit(slug) => Some(slug.clone()),
            Target::Plugin { .. } => None,
        }
    }

    /// Runs `f` on the selected unit, if a unit is selected.
    fn on_unit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(String, &mut Window, &mut App),
    ) {
        if let Some(slug) = self.selected_unit(cx) {
            f(slug, window, cx);
        }
    }

    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.list.read(cx).selected().cloned() else {
            return;
        };
        match self.targets.get(&id) {
            Some(Target::Unit(slug)) => navigate(unit_route(slug), window, cx),
            Some(Target::Plugin { plugin, key }) => {
                navigate(Route::new(plugin, key.clone()), window, cx)
            }
            None => {}
        }
    }
}

fn lane_color(lane: Lane) -> u32 {
    match lane {
        Lane::YourTurn => theme::ORANGE,
        Lane::Working => theme::ACCENT,
        Lane::Owed => theme::PURPLE,
        Lane::Deferred | Lane::Pinned => theme::GRAY,
    }
}

impl Screen for BoardScreen {
    fn title(&self, _: &App) -> SharedString {
        "Board".into()
    }

    fn subtitle(&self, _: &App) -> Option<SharedString> {
        let [on_you, working, owed] = self.counts;
        Some(format!("{on_you} on you · {working} working · {owed} owed").into())
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("↵", "Open"),
            Hint::new("J K", "Move"),
            Hint::new("D", "Defer"),
            Hint::new("T", "Add task"),
            Hint::new("S", "Start agent"),
            Hint::new("X", "Close"),
            Hint::new("⌘N", "New unit"),
            Hint::new("⌘⇧J", "Next on you"),
        ]
    }

    fn commands(&self, cx: &App) -> Vec<crate::Command> {
        self.selected_unit(cx)
            .map(|slug| commands::for_unit(&slug))
            .unwrap_or_default()
    }
}

impl Focusable for BoardScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle()
    }
}

impl Render for BoardScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Board")
            .size_full()
            .pt_2()
            .on_action(cx.listener(|this, _: &Open, window, cx| this.open_selected(window, cx)))
            .on_action(cx.listener(|this, _: &Defer, w, cx| this.on_unit(w, cx, commands::defer)))
            .on_action(
                cx.listener(|this, _: &AddTask, w, cx| this.on_unit(w, cx, commands::add_task)),
            )
            .on_action(cx.listener(|this, _: &Close, w, cx| this.on_unit(w, cx, commands::close)))
            .on_action(cx.listener(|this, _: &Start, w, cx| {
                this.on_unit(w, cx, |s, w, cx| commands::start(&s, w, cx))
            }))
            .on_action(cx.listener(|this, _: &Surface, w, cx| {
                this.on_unit(w, cx, |s, w, cx| commands::surface(&s, w, cx))
            }))
            .child(self.list.clone())
    }
}

impl Row for BoardRow {
    type Id = String;

    fn id(&self) -> String {
        self.0.id.clone()
    }

    fn render(&self, selected: bool, _: &mut Window, _: &mut App) -> AnyElement {
        let r = &self.0;
        let (title, muted) = if selected {
            (theme::TEXT_STRONG, theme::TEXT_ON_SELECTION)
        } else {
            (theme::TEXT, theme::TEXT_MUTED)
        };
        let context = if r.asking && !selected {
            theme::ORANGE
        } else {
            muted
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
                                    .child(r.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(context))
                                    .child(r.context.clone()),
                            ),
                    )
                    .child(
                        div()
                            .w(px(150.))
                            .truncate()
                            .text_xs()
                            .text_color(rgb(muted))
                            .child(r.who.clone()),
                    )
                    .child(
                        div()
                            .w(px(70.))
                            .text_xs()
                            .text_color(rgb(muted))
                            .children(r.progress.map(|(d, t)| format!("{d}/{t}"))),
                    )
                    .child(
                        div()
                            .w(px(56.))
                            .flex()
                            .justify_end()
                            .text_xs()
                            .text_color(rgb(muted))
                            .children(r.since.map(fmt::ago)),
                    ),
            )
            .into_any_element()
    }
}
