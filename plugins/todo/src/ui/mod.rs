//! The Todo screen: every todo as a row, in the order to do them. The list
//! says when in words; the timeline draws the same rows on a time axis.

mod timeline;

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use gpui::{
    AnyElement, App, AsyncApp, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Global,
    Hsla, KeyBinding, SharedString, Task, WeakEntity, Window, actions, div, prelude::*, px,
    relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_api::Host;
use uplink_api::core::time;
use uplink_ui::appearance::{self, Surface};
use uplink_ui::list::{List, Row, Section};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, ctx, fmt, navigate,
    prompt_previewed, unit_route, widgets,
};

use crate::api::{self, Group, ID, Kind, Priority, Todo};
use timeline::{RANGES, USUAL};

actions!(
    todo,
    [
        Tick,
        Add,
        When,
        NextPriority,
        OpenUnit,
        OpenLink,
        Delete,
        Flip,
        ZoomIn,
        ZoomOut,
        ShowDone
    ]
);

/// How often the groups and the now line catch up with the clock.
const MINUTE: Duration = Duration::from_secs(60);
const ROW: f32 = 40.;
/// A timeline row: the title over its bar.
const TIMELINE_ROW: f32 = 44.;
const ROW_PAD: f32 = 10.;
const ROW_GAP: f32 = 12.;
const TICK: f32 = 18.;
/// From the panel's edges to the timeline's track: what the list puts around
/// a row's content, and the row's own padding.
const TRACK: f32 = 7. + ROW_PAD;
const ADD_HELP: &str = "A title, then when and how much it matters: after 5pm · by friday · !high";
const WHEN_HELP: &str = "after 5pm · by friday · after 5pm by 8pm · clear";

pub struct TodoUi;

struct TodoScreen {
    list: Entity<List<Item>>,
    /// In the list's order.
    todos: Vec<Todo>,
    view: View,
    /// Which of [`RANGES`] the timeline shows.
    range: usize,
    now: i64,
    this: WeakEntity<Self>,
    loading: Task<()>,
    _events: Task<()>,
    _clock: Task<()>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    List,
    Timeline,
}

/// A todo's row, drawn for one of the views.
struct Item {
    todo: Todo,
    now: i64,
    /// The timeline's window, when that is the view.
    span: Option<timeline::Span>,
    screen: WeakEntity<TodoScreen>,
}

/// Each workspace's overdue and now counts, for the sidebar.
#[derive(Default)]
struct Counts(HashMap<String, (usize, usize)>);

/// The view and range last on show, which the screen opens on again.
struct Showing(View, usize);

fn route() -> Route {
    Route::new(ID, "list")
}

impl UiPlugin for TodoUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        let (overdue, now) = cx
            .try_global::<Counts>()
            .and_then(|c| c.0.get(&*ctx::workspace(cx)).copied())
            .unwrap_or_default();
        vec![Page {
            route: route(),
            title: "Todo".into(),
            icon: IconName::ListTodo,
            pinned: false,
            badge: (overdue + now > 0).then_some(overdue + now),
            live: None,
            alert: overdue > 0,
        }]
    }

    fn open(&self, _: &Route, _: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        Some(Box::new(cx.new(TodoScreen::new)))
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        vec![
            Command::new("Todo", "Add todo…", |window, cx| add(None, window, cx))
                .icon(IconName::SquarePen),
            Command::new("Go to", "Todo", |window, cx| navigate(route(), window, cx))
                .icon(IconName::ListTodo),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let keys = Some("Todo && !Input");
        vec![
            KeyBinding::new("space", Tick, keys),
            KeyBinding::new("a", Add, keys),
            KeyBinding::new("t", When, keys),
            KeyBinding::new("p", NextPriority, keys),
            KeyBinding::new("enter", OpenUnit, keys),
            KeyBinding::new("o", OpenLink, keys),
            KeyBinding::new("cmd-backspace", Delete, keys),
            KeyBinding::new("v", Flip, keys),
            KeyBinding::new("=", ZoomIn, keys),
            KeyBinding::new("+", ZoomIn, keys),
            KeyBinding::new("-", ZoomOut, keys),
            KeyBinding::new("d", ShowDone, keys),
        ]
    }

    fn install(&self, cx: &mut App) {
        watch_counts(cx);
    }
}

impl TodoScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| List::new(cx).plain());
        let events = ctx::subscribe(cx, |this, event, cx| {
            if ctx::from_plugin(event, ID, cx) {
                this.reload(cx);
            }
        });
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(MINUTE).await;
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        });
        let &mut Showing(view, range) = cx.default_global::<Showing>();
        let mut screen = Self {
            list,
            todos: Vec::new(),
            view,
            range,
            now: time::now_ms(),
            this: cx.entity().downgrade(),
            loading: Task::ready(()),
            _events: events,
            _clock: clock,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = ctx::load(
            cx,
            |host, ws| api::list(host, ws).unwrap_or_default(),
            |this, todos, cx| {
                this.todos = todos;
                this.show(cx);
            },
        );
    }

    /// Hands the list its rows, drawn for the view on show.
    fn show(&mut self, cx: &mut Context<Self>) {
        self.now = time::now_ms();
        let a = appearance::get(cx);
        let span = (self.view == View::Timeline).then(|| RANGES[self.range].span(self.now));
        let mut sections: Vec<Section<Item>> = Vec::new();
        for todo in &self.todos {
            let group = todo.group(self.now);
            if group == Group::Done && span.is_some() {
                continue;
            }
            // The timeline is one run of rows: its axis says what the groups do.
            let title = if span.is_some() { "" } else { group.title() };
            if sections.last().is_none_or(|s| s.title != title) {
                sections.push(Section {
                    title: title.into(),
                    color: match group {
                        Group::Overdue => Some(a.base.status.danger.color.0),
                        Group::Now => Some(a.accent.accent),
                        _ => None,
                    },
                    aside: None,
                    foldable: group == Group::Done,
                    rows: Vec::new(),
                });
            }
            if let Some(section) = sections.last_mut() {
                section.rows.push(Item {
                    todo: todo.clone(),
                    now: self.now,
                    span,
                    screen: self.this.clone(),
                });
            }
        }
        self.list.update(cx, |l, cx| {
            l.set_sections(sections, cx);
            if l.selected().is_none() {
                l.select_first(cx);
            }
        });
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<Todo> {
        let id = self.list.read(cx).selected()?;
        self.todos.iter().find(|t| &t.id == id).cloned()
    }

    /// Moves the selection off an open todo that is about to leave its place:
    /// to the next open one, or the one before.
    fn step_off(&mut self, id: u32, cx: &mut Context<Self>) {
        let open: Vec<u32> = self
            .todos
            .iter()
            .filter(|t| t.done.is_none())
            .map(|t| t.id)
            .collect();
        let Some(at) = open.iter().position(|i| *i == id) else {
            return;
        };
        if let Some(next) = open.get(at + 1).or(at.checked_sub(1).map(|i| &open[i])) {
            self.list.update(cx, |l, cx| l.select_id(*next, cx));
        }
    }

    fn tick(&mut self, todo: &Todo, window: &mut Window, cx: &mut Context<Self>) {
        let (id, done) = (todo.id, todo.done.is_none());
        if done {
            self.step_off(id, cx);
        }
        change(Some(self.this.clone()), window, cx, move |host, ws| {
            api::set_done(host, ws, id, done)
        });
    }

    fn next_priority(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(todo) = self.selected(cx) else {
            return;
        };
        let next = match todo.priority {
            Priority::Normal => Priority::High,
            Priority::High => Priority::Low,
            Priority::Low => Priority::Normal,
        };
        change(Some(self.this.clone()), window, cx, move |host, ws| {
            api::edit(host, ws, todo.id, |t| {
                t.priority = next;
                Ok(())
            })
        });
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(todo) = self.selected(cx) else {
            return;
        };
        self.step_off(todo.id, cx);
        change(Some(self.this.clone()), window, cx, move |host, ws| {
            api::remove(host, ws, todo.id)
        });
    }

    fn open_unit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(slug) = self.selected(cx).and_then(|t| t.unit) {
            navigate(unit_route(&slug), window, cx);
        }
    }

    fn open_link(&mut self, cx: &mut Context<Self>) {
        if let Some(link) = self.selected(cx).and_then(|t| t.link) {
            cx.open_url(&link);
        }
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        cx.set_global(Showing(view, self.range));
        self.show(cx);
    }

    fn flip(&mut self, cx: &mut Context<Self>) {
        self.set_view(
            match self.view {
                View::List => View::Timeline,
                View::Timeline => View::List,
            },
            cx,
        );
    }

    /// Shows a range `by` steps longer, in the timeline.
    fn zoom(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.view == View::List {
            return;
        }
        self.range = self.range.saturating_add_signed(by).min(RANGES.len() - 1);
        self.set_view(self.view, cx);
    }

    fn show_done(&mut self, cx: &mut Context<Self>) {
        self.list
            .update(cx, |l, cx| l.toggle_fold(Group::Done.title().into(), cx));
    }

    /// How many open todos are overdue, can be done now, and come later.
    fn counts(&self) -> (usize, usize, usize) {
        let (overdue, now) = count(&self.todos, self.now);
        let open = self.todos.iter().filter(|t| t.done.is_none()).count();
        (overdue, now, open - overdue - now)
    }

    fn render_empty(&self, cx: &App) -> Div {
        let a = appearance::get(cx);
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(widgets::tile(
                IconName::ListTodo,
                a.accent.accent,
                44.,
                cx,
            ))
            .child(
                a.text(div(), &a.base.text_style.heading)
                    .mt(px(6.))
                    .child("Nothing to do"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(a.base.text.secondary.0)
                    .child("Press")
                    .child(widgets::keycap("A", cx))
                    .child("and say it in a line: deploy billing after 5pm by 8pm"),
            )
            .child(
                a.text(div(), &a.base.text_style.meta)
                    .text_color(a.base.text.tertiary.0)
                    .child("Agents add what you ask them to remind you of, and Slack what people ask of you."),
            )
    }
}

impl Screen for TodoScreen {
    fn title(&self, _: &App) -> SharedString {
        "Todo".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        let a = appearance::get(cx);
        let (overdue, now, later) = self.counts();
        let mut out = Vec::new();
        if overdue + now + later == 0 {
            return out;
        }
        if overdue > 0 {
            out.push(Span::dot(
                a.base.status.danger.color.0,
                format!("{overdue} overdue"),
            ));
        }
        out.push(Span::dot(a.accent.accent, format!("{now} now")));
        out.push(Span::dot(a.base.text.tertiary.0, format!("{later} later")));
        out
    }

    /// The view toggle, and in the timeline its range.
    fn status(&self, cx: &App) -> Option<AnyElement> {
        let a = appearance::get(cx);
        let segment = |label: &'static str, view: View| {
            let on = self.view == view;
            let this = self.this.clone();
            a.text(div(), &a.base.text_style.meta)
                .id(label)
                .h(px(24.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(a.frame.radius.control))
                .cursor_pointer()
                .map(|el| {
                    if on {
                        el.bg(a.surface(Surface::Card))
                            .text_color(a.base.text.primary.0)
                            .font_weight(FontWeight::MEDIUM)
                    } else {
                        el.text_color(a.base.text.secondary.0)
                    }
                })
                .child(label)
                .on_click(move |_, _, cx| {
                    this.update(cx, |this, cx| this.set_view(view, cx)).ok();
                })
        };
        let range = (self.view == View::Timeline).then(|| {
            a.text(div(), &a.base.text_style.meta)
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(a.base.text.secondary.0)
                .child(RANGES[self.range].label)
                .child(widgets::keycaps("− +", cx))
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .children(range)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .p(px(3.))
                                .flex()
                                .gap(px(2.))
                                .rounded(px(a.frame.radius.button))
                                .bg(a.base.fill.raised.0)
                                .child(segment("List", View::List))
                                .child(segment("Timeline", View::Timeline)),
                        )
                        .child(widgets::keycap("V", cx)),
                )
                .into_any_element(),
        )
    }

    fn hints(&self) -> Vec<Hint> {
        let mut hints = vec![
            Hint::new("J K", "Move"),
            Hint::new("Space", "Done"),
            Hint::new("A", "Add"),
            Hint::new("T", "When"),
            Hint::new("P", "Priority"),
            Hint::new("↵", "Unit"),
            Hint::new("O", "Link"),
            Hint::new("⌘⌫", "Delete"),
        ];
        hints.extend(match self.view {
            View::List => [Hint::new("V", "Timeline"), Hint::new("D", "Show done")],
            View::Timeline => [Hint::new("V", "List"), Hint::new("− +", "Range")],
        });
        hints
    }
}

impl Focusable for TodoScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle()
    }
}

impl Render for TodoScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let range = &RANGES[self.range];
        // Done todos are in the list alone.
        let empty = match self.view {
            View::List => self.todos.is_empty(),
            View::Timeline => self.todos.iter().all(|t| t.done.is_some()),
        };
        let span = (self.view == View::Timeline && !empty).then(|| range.span(self.now));
        widgets::panel(Surface::Card, cx)
            .key_context("Todo")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_action(cx.listener(|this, _: &Tick, w, cx| {
                if let Some(todo) = this.selected(cx) {
                    this.tick(&todo, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Add, w, cx| add(Some(this.this.clone()), w, cx)))
            .on_action(cx.listener(|this, _: &When, w, cx| {
                if let Some(todo) = this.selected(cx) {
                    when(todo, this.this.clone(), w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &NextPriority, w, cx| this.next_priority(w, cx)))
            .on_action(cx.listener(|this, _: &OpenUnit, w, cx| this.open_unit(w, cx)))
            .on_action(cx.listener(|this, _: &OpenLink, _, cx| this.open_link(cx)))
            .on_action(cx.listener(|this, _: &Delete, w, cx| this.delete(w, cx)))
            .on_action(cx.listener(|this, _: &Flip, _, cx| this.flip(cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom(-1, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom(1, cx)))
            .on_action(cx.listener(|this, _: &ShowDone, _, cx| this.show_done(cx)))
            .children(span.map(|s| timeline::axis(range, s, TRACK, cx)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .children(span.map(|s| timeline::grid(range, s, TRACK, cx)))
                    .child(self.list.clone())
                    .when(empty, |el| el.child(self.render_empty(cx))),
            )
    }
}

impl Row for Item {
    type Id = u32;

    fn id(&self) -> u32 {
        self.todo.id
    }

    fn render(&self, _: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        let a = appearance::get(cx);
        let t = &self.todo;
        let group = t.group(self.now);
        let text = &a.base.text;
        let title = a
            .text(div(), &a.base.text_style.row_title)
            .min_w_0()
            .truncate()
            .text_color(match (group, t.priority) {
                (Group::Done, _) => text.tertiary.0,
                (_, Priority::Low) => text.secondary.0,
                _ => text.primary.0,
            })
            .when(t.priority == Priority::High, |el| {
                el.font_weight(FontWeight::SEMIBOLD)
            })
            .when(group == Group::Done, |el| el.line_through())
            .child(t.title.clone());
        let high = (t.priority == Priority::High && group != Group::Done).then(|| {
            let warn = a.base.status.warn;
            widgets::pill("high", warn.color.0, a.tint(warn), cx).flex_shrink_0()
        });
        let when = a
            .text(div(), &a.base.text_style.mono_meta)
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_color(match group {
                Group::Overdue => a.base.status.danger.color.0,
                Group::Done => text.tertiary.0,
                _ => text.secondary.0,
            })
            .child(match t.done {
                Some(at) => format!("done {}", fmt::ago(at)),
                None if group == Group::Overdue => {
                    format!("{} late", fmt::ago(t.before.unwrap_or(self.now)))
                }
                None => t.when(self.now),
            });
        let tick = {
            let (todo, screen) = (t.clone(), self.screen.clone());
            div()
                .id(("tick", t.id as usize))
                .flex_shrink_0()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    let _ = screen.update(cx, |this, cx| this.tick(&todo, window, cx));
                })
                .child(widgets::checkbox(t.done.is_some(), TICK, cx))
        };
        let chip = t.unit.as_ref().map(|slug| {
            a.text(div(), &a.base.text_style.mono_meta)
                .flex_shrink_0()
                .px(px(6.))
                .rounded(px(a.frame.radius.chip))
                .bg(a.base.fill.raised.0)
                .text_color(text.secondary.0)
                .child(slug.clone())
                .into_any_element()
        });
        let link = t.link.as_ref().map(|_| {
            Icon::new(IconName::ExternalLink)
                .size(px(a.base.icon.size_small))
                .flex_shrink_0()
                .text_color(text.tertiary.0)
                .into_any_element()
        });
        // Who asked, its unit, and that it has a link.
        let about = asked(t, text.tertiary.0, cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .chain(chip)
            .chain(link);
        let row = div().px(px(ROW_PAD)).flex().items_center();
        let Some(span) = self.span else {
            return row
                .h(px(ROW))
                .gap(px(ROW_GAP))
                .child(tick)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(title)
                        .children(high)
                        .children(about),
                )
                .child(when)
                .into_any_element();
        };
        let bar = span.bar(t);
        // The space before the label gives way, so a label too long to start
        // at its bar ends at the right edge.
        let label = div()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_basis(relative(span.title_at(t)))
                    .flex_shrink(1.)
                    .min_w_0(),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(tick)
                    .child(title)
                    .children(high)
                    .children(about)
                    .child(when)
                    .when(bar.is_none(), |el| {
                        el.child(
                            Icon::new(IconName::ArrowRight)
                                .size(px(a.base.icon.size_small))
                                .flex_shrink_0()
                                .text_color(text.tertiary.0),
                        )
                    }),
            );
        row.h(px(TIMELINE_ROW))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(label)
                    .child(timeline::lane(bar, cx)),
            )
            .into_any_element()
    }
}

impl Global for Counts {}

impl Global for Showing {}

impl Default for Showing {
    fn default() -> Self {
        Self(View::List, USUAL)
    }
}

/// Who asked and for what: an eye for a review, a bubble for an answer.
fn asked(todo: &Todo, color: Hsla, cx: &App) -> Option<Div> {
    let a = appearance::get(cx);
    let icon = match todo.kind {
        Kind::Review => Some(IconName::Eye),
        Kind::Answer => Some(IconName::MessageSquare),
        Kind::Do => None,
    };
    if icon.is_none() && todo.from.is_none() {
        return None;
    }
    Some(
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .children(icon.map(|i| {
                Icon::new(i)
                    .size(px(a.base.icon.size_small))
                    .text_color(color)
            }))
            .children(
                todo.from
                    .as_ref()
                    .map(|who| widgets::owner(who.trim_start_matches('@'), &a)),
            ),
    )
}

/// Asks for a todo on one line and adds it; `screen` then selects it.
fn add(screen: Option<WeakEntity<TodoScreen>>, window: &mut Window, cx: &mut App) {
    prompt_previewed(
        "Add todo",
        "Deploy billing after 5pm by 8pm !high",
        |line| {
            let now = time::now_ms();
            let todo = api::parse(line, now);
            match () {
                _ if line.trim().is_empty() => (ADD_HELP.into(), true),
                _ if todo.title.is_empty() => ("It needs a title".into(), false),
                _ if !in_order(todo.after, todo.before) => {
                    ("It can only start before it is due".into(), false)
                }
                _ => (said(&todo, now), true),
            }
        },
        move |line, window, cx| {
            let screen = screen.clone();
            ctx::act(
                window,
                cx,
                move |host, ws| api::add(host, ws, api::parse(&line, time::now_ms())),
                move |id, _, cx| {
                    let Some(screen) = screen else { return };
                    let _ = screen.update(cx, |this, cx| {
                        this.list.update(cx, |l, cx| l.select_id(id, cx));
                        this.reload(cx);
                    });
                },
            );
        },
        window,
        cx,
    );
}

/// Asks when `todo` can be done, on one line, and sets both of its times.
fn when(todo: Todo, screen: WeakEntity<TodoScreen>, window: &mut Window, cx: &mut App) {
    prompt_previewed(
        format!("When: {}", todo.title),
        WHEN_HELP,
        |line| match window_of(line, time::now_ms()) {
            _ if line.trim().is_empty() => (WHEN_HELP.into(), true),
            Some((None, None)) => ("Any time".into(), true),
            Some((after, before)) if in_order(after, before) => {
                let window = Todo {
                    after,
                    before,
                    ..Todo::default()
                };
                (window.when(time::now_ms()), true)
            }
            Some(_) => ("It can only start before it is due".into(), false),
            None => ("Not a time. Say after…, by…, both, or clear".into(), false),
        },
        move |line, window, cx| {
            let id = todo.id;
            change(Some(screen.clone()), window, cx, move |host, ws| {
                let (after, before) = window_of(&line, time::now_ms())
                    .ok_or_else(|| anyhow::anyhow!("not a time: {line}"))?;
                api::edit(host, ws, id, |t| {
                    (t.after, t.before) = (after, before);
                    Ok(())
                })
            });
        },
        window,
        cx,
    );
}

/// Does `work` off the main thread, then has `screen` read the todos again.
fn change(
    screen: Option<WeakEntity<TodoScreen>>,
    window: &Window,
    cx: &mut App,
    work: impl FnOnce(&Host, &str) -> Result<()> + Send + 'static,
) {
    ctx::act(window, cx, work, move |_, _, cx| {
        if let Some(screen) = screen {
            let _ = screen.update(cx, |this, cx| this.reload(cx));
        }
    });
}

/// What an add line was taken for: `Deploy billing · 17:00 – 20:00 · high`.
fn said(todo: &Todo, now: i64) -> String {
    let when = todo.when(now);
    let priority = (todo.priority != Priority::Normal).then(|| todo.priority.name());
    [Some(todo.title.as_str()), Some(&when), priority]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The times typed on one line, `after 5pm by 8pm`; `clear` is neither. None
/// when the line is anything else.
fn window_of(line: &str, now: i64) -> Option<(Option<i64>, Option<i64>)> {
    if line.trim().eq_ignore_ascii_case("clear") {
        return Some((None, None));
    }
    let todo = api::parse(line, now);
    (todo.title.is_empty() && (todo.after.is_some() || todo.before.is_some()))
        .then_some((todo.after, todo.before))
}

fn in_order(after: Option<i64>, before: Option<i64>) -> bool {
    !matches!((after, before), (Some(a), Some(b)) if a >= b)
}

/// How many open todos are overdue, and how many can be done now.
fn count(todos: &[Todo], now: i64) -> (usize, usize) {
    let of = |group| todos.iter().filter(|t| t.group(now) == group).count();
    (of(Group::Overdue), of(Group::Now))
}

/// Counts every workspace's todos off the main thread, after each change to
/// them and once a minute, and redraws the sidebar when a count moves.
fn watch_counts(cx: &mut App) {
    cx.set_global(Counts::default());
    let host = ctx::host(cx);
    let rx = host.subscribe();
    let every = host.clone();
    cx.spawn(async move |cx| {
        loop {
            let all = every.workspaces().into_iter().map(|w| w.name).collect();
            recount(&every, all, cx).await;
            cx.background_executor().timer(MINUTE).await;
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Ok(event) = rx.recv().await {
            if matches!(&event, uplink_api::Event::Plugin { plugin, .. } if *plugin == ID) {
                recount(&host, vec![event.workspace().to_string()], cx).await;
            }
        }
    })
    .detach();
}

async fn recount(host: &std::sync::Arc<Host>, workspaces: Vec<String>, cx: &mut AsyncApp) {
    for ws in workspaces {
        let (h, name) = (host.clone(), ws.clone());
        let counts = cx
            .background_executor()
            .spawn(async move {
                let todos = api::list(&h, &name).unwrap_or_default();
                count(&todos, time::now_ms())
            })
            .await;
        cx.update(|cx| {
            if cx.global_mut::<Counts>().0.insert(ws, counts) != Some(counts) {
                uplink_ui::refresh_pages(cx);
            }
        });
    }
}
