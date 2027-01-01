//! The Todo screen: every todo as a row, in the order they come. The list
//! says when in words; the timeline draws the same rows on a time axis. Under
//! both, the week's log. The list also has the units' open `@you` tasks.

mod tasks;
mod timeline;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use gpui::{
    AnyElement, App, AsyncApp, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Global,
    Hsla, KeyBinding, SharedString, Stateful, Task, WeakEntity, Window, actions, div, prelude::*,
    px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{Icon, WindowExt};
use uplink_api::core::{control, time};
use uplink_api::{Ask, AskView, Host};
use uplink_ui::appearance::{self, Surface};
use uplink_ui::list::{List, Row, Section};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, ctx, fmt, navigate,
    prompt_previewed, unit_route, widgets,
};

use crate::api::{self, DAY, Entry, Group, ID, Kind, Owner, Priority, Todo, What};
use timeline::{DENSE, Later, Mark, RANGES, USUAL};

actions!(
    todo,
    [
        Tick,
        Add,
        When,
        NextPriority,
        RunNow,
        OpenUnit,
        OpenLink,
        Delete,
        Flip,
        ZoomIn,
        ZoomOut,
        OnlyMine,
        ToggleLog,
        Yes,
        No,
        TakeBack
    ]
);

/// Answers the selected task with this way, from 0.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = todo, no_json)]
struct Pick(usize);

/// How often the groups and the now line catch up with the clock.
const MINUTE: Duration = Duration::from_secs(60);
/// As far ahead as the timeline's longest range.
const AHEAD: i64 = 30 * DAY;
const ROW: f32 = 40.;
/// A timeline row: the title over its lane.
const TIMELINE_ROW: f32 = 46.;
const ROW_PAD: f32 = 10.;
const ROW_GAP: f32 = 12.;
/// The tick, or the icon of whose it is.
const LEAD: f32 = 18.;
/// From the panel's edges to the timeline's track: what the list puts around
/// a row's content, and the row's own padding.
const TRACK: f32 = 7. + ROW_PAD;
const DETAIL: f32 = 34.;
/// How tall the detail's text grows before it scrolls.
const DETAIL_BODY: f32 = 240.;
/// How wide its lines run.
const DETAIL_MEASURE: f32 = 860.;
const LOG_BAR: f32 = 38.;
const LOG_BODY: f32 = 236.;
const LOG_ROW: f32 = 30.;
/// The most entries the open log lists.
const LOG_SHOWN: usize = 200;
const ADD_PLACEHOLDER: &str = "Deploy billing after 5pm by 8pm !high";
const ADD_HELP: &str = "Yours: review x by friday · an agent's: @unit check the canary at 5pm · the system's: backup every day 2am $ rsync …";
const WHEN_HELP: &str =
    "after 5pm · by friday · every weekday 9:30 · every 3h until friday · clear";

pub struct TodoUi;

struct TodoScreen {
    list: Entity<List<Line>>,
    log: Entity<List<Event>>,
    /// In the list's order.
    todos: Vec<Todo>,
    /// The units' tasks for the person, by what they ask.
    asks: Vec<AskView>,
    /// What is on show, in order.
    shown: Vec<Key>,
    /// The week's log, the latest first.
    entries: Vec<Entry>,
    /// Each repeating todo's times after its next.
    later: HashMap<u32, Vec<i64>>,
    view: View,
    /// Which of [`RANGES`] the timeline shows.
    range: usize,
    /// Only the person's, and what failed.
    mine: bool,
    log_open: bool,
    now: i64,
    this: WeakEntity<Self>,
    loading: Task<()>,
    _events: Task<()>,
    _clock: Task<()>,
    _held: gpui::Subscription,
}

/// A row of the list.
enum Line {
    Todo(Box<Item>),
    Task(AskView),
}

/// Which row: a todo by its id, a unit's task by its words, for its place in
/// the README moves.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    Todo(u32),
    Task(String, String),
}

impl Key {
    fn of(task: &AskView) -> Self {
        Key::Task(task.slug.clone(), task.what.clone())
    }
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
    later: Later,
    /// When it last failed, and the last line of why.
    failed: Option<(i64, String)>,
    screen: WeakEntity<TodoScreen>,
}

/// A log entry's row.
struct Event(Entry);

/// What the screen reads, off the main thread.
struct Loaded {
    todos: Vec<Todo>,
    asks: Vec<AskView>,
    entries: Vec<Entry>,
    later: HashMap<u32, Vec<i64>>,
}

/// Each workspace's counts for the sidebar: late or failed, and the person's
/// to do now.
#[derive(Default)]
struct Counts(HashMap<String, (usize, usize)>);

/// The view, range and filter last on show, which the screen opens on again.
struct Showing(View, usize, bool);

fn route() -> Route {
    Route::new(ID, "list")
}

impl UiPlugin for TodoUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        let (late, now) = cx
            .try_global::<Counts>()
            .and_then(|c| c.0.get(&*ctx::workspace(cx)).copied())
            .unwrap_or_default();
        vec![Page {
            route: route(),
            title: "Todo".into(),
            icon: IconName::ListTodo,
            pinned: false,
            badge: (late + now > 0).then_some(late + now),
            live: None,
            alert: late > 0,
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
        let picks = (1..=9).map(|n| KeyBinding::new(&n.to_string(), Pick(n - 1), keys));
        let others = vec![
            KeyBinding::new("y", Yes, keys),
            KeyBinding::new("n", No, keys),
            KeyBinding::new("cmd-z", TakeBack, keys),
            KeyBinding::new("space", Tick, keys),
            KeyBinding::new("a", Add, keys),
            KeyBinding::new("t", When, keys),
            KeyBinding::new("p", NextPriority, keys),
            KeyBinding::new("r", RunNow, keys),
            KeyBinding::new("enter", OpenUnit, keys),
            KeyBinding::new("o", OpenLink, keys),
            KeyBinding::new("cmd-backspace", Delete, keys),
            KeyBinding::new("v", Flip, keys),
            KeyBinding::new("=", ZoomIn, keys),
            KeyBinding::new("+", ZoomIn, keys),
            KeyBinding::new("-", ZoomOut, keys),
            KeyBinding::new("m", OnlyMine, keys),
            KeyBinding::new("l", ToggleLog, keys),
        ];
        picks.chain(others).collect()
    }

    fn install(&self, cx: &mut App) {
        tasks::install(cx);
        watch_counts(cx);
    }
}

impl TodoScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| List::new(cx).plain());
        let log = cx.new(|cx| List::new(cx).plain());
        let events = ctx::subscribe(cx, |this, event, cx| {
            let units = matches!(event, uplink_api::Event::Units { .. });
            if ctx::from_plugin(event, ID, cx) || (units && ctx::concerns(event, cx)) {
                this.reload(cx);
            }
        });
        let held = cx.observe_global::<tasks::Held>(|this, cx| this.reload(cx));
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(MINUTE).await;
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        });
        let &mut Showing(view, range, mine) = cx.default_global::<Showing>();
        let mut screen = Self {
            list,
            log,
            todos: Vec::new(),
            asks: Vec::new(),
            shown: Vec::new(),
            entries: Vec::new(),
            later: HashMap::new(),
            view,
            range,
            mine,
            log_open: false,
            now: time::now_ms(),
            this: cx.entity().downgrade(),
            loading: Task::ready(()),
            _events: events,
            _clock: clock,
            _held: held,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = ctx::load(cx, load, |this, loaded, cx| {
            this.todos = loaded.todos;
            this.asks = loaded.asks;
            this.entries = loaded.entries;
            this.later = loaded.later;
            this.show(cx);
        });
    }

    /// Hands the lists their rows, drawn for the view on show.
    fn show(&mut self, cx: &mut Context<Self>) {
        self.now = time::now_ms();
        let a = appearance::get(cx);
        let span = (self.view == View::Timeline).then(|| RANGES[self.range].span(self.now));
        let mut sections: Vec<Section<Line>> = Vec::new();
        // The timeline is for what has a time, which a unit's task has not.
        let mut tasks = match span {
            Some(_) => Vec::new(),
            None => self.task_sections(cx),
        };
        for todo in &self.todos {
            if self.mine && todo.owner() != Owner::You && !todo.failed {
                continue;
            }
            let group = todo.group(self.now);
            if group > Group::Now {
                sections.append(&mut tasks);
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
                    foldable: false,
                    rows: Vec::new(),
                });
            }
            let times = self.later.get(&todo.id).map_or(&[][..], Vec::as_slice);
            let failure = self
                .entries
                .iter()
                .find(|e| e.todo.id == todo.id && e.what == What::Failed)
                .filter(|_| todo.failed);
            if let Some(section) = sections.last_mut() {
                section.rows.push(Line::Todo(Box::new(Item {
                    todo: todo.clone(),
                    now: self.now,
                    span,
                    later: span.map_or(Later::Points(Vec::new()), |s| s.later(times)),
                    failed: failure.map(|e| (e.at, last_line(&e.output).to_string())),
                    screen: self.this.clone(),
                })));
            }
        }
        sections.append(&mut tasks);
        let rows = sections.iter().flat_map(|s| &s.rows);
        self.shown = rows.map(Row::id).collect();
        let shown = &self.shown;
        self.list.update(cx, |l, cx| {
            l.set_sections(sections, cx);
            if l.selected().is_none_or(|id| !shown.contains(id)) {
                l.select_first(cx);
            }
        });
        let events = self.entries.iter().take(LOG_SHOWN).cloned().map(Event);
        let listed = Section {
            title: "".into(),
            color: None,
            aside: None,
            foldable: false,
            rows: events.collect(),
        };
        let entries = &self.entries;
        self.log.update(cx, |l, cx| {
            l.set_sections(vec![listed], cx);
            let gone = l
                .selected()
                .is_none_or(|id| !entries.iter().any(|e| &key(e) == id));
            if gone {
                l.select_first(cx);
            }
        });
        cx.notify();
    }

    /// The units' tasks, a section for each thing they ask.
    fn task_sections(&self, cx: &App) -> Vec<Section<Line>> {
        let mut out: Vec<Section<Line>> = Vec::new();
        for task in self.asks.iter().filter(|t| !tasks::settled(t, cx)) {
            let title = task.ask.title();
            if out.last().is_none_or(|s| s.title != title) {
                out.push(Section {
                    title: title.into(),
                    color: None,
                    aside: None,
                    foldable: task.ask == Ask::Later,
                    rows: Vec::new(),
                });
            }
            if let Some(section) = out.last_mut() {
                section.rows.push(Line::Task(task.clone()));
            }
        }
        out
    }

    fn selected(&self, cx: &App) -> Option<Todo> {
        match self.list.read(cx).selected()? {
            Key::Todo(id) => self.todos.iter().find(|t| t.id == *id).cloned(),
            Key::Task(..) => None,
        }
    }

    /// The unit's task that is selected, when it is not a todo.
    fn task(&self, cx: &App) -> Option<AskView> {
        let key = self.list.read(cx).selected()?;
        self.asks.iter().find(|t| &Key::of(t) == key).cloned()
    }

    fn selected_entry(&self, cx: &App) -> Option<&Entry> {
        let id = self.log.read(cx).selected()?;
        self.entries.iter().find(|e| &key(e) == id)
    }

    /// Whether the keys go to the log.
    fn in_log(&self, window: &Window, cx: &App) -> bool {
        self.log_open
            && self
                .log
                .read(cx)
                .focus_handle()
                .contains_focused(window, cx)
    }

    /// Moves the selection off a todo that is about to leave its place: to
    /// the next one, or the one before.
    fn step_off(&mut self, key: &Key, cx: &mut Context<Self>) {
        let Some(at) = self.shown.iter().position(|k| k == key) else {
            return;
        };
        let next = self
            .shown
            .get(at + 1)
            .or(at.checked_sub(1).map(|i| &self.shown[i]));
        if let Some(next) = next.cloned() {
            self.list.update(cx, |l, cx| l.select_id(next, cx));
        }
    }

    /// Ticks the person's, or dismisses one that failed. What uplink does
    /// itself only says which keys it has.
    fn tick(&mut self, todo: &Todo, window: &mut Window, cx: &mut Context<Self>) {
        if todo.owner() != Owner::You && !todo.failed {
            let say = "uplink does this one itself. R does it now, ⌘⌫ drops it.";
            window.push_notification(Notification::info(say), cx);
            return;
        }
        if todo.repeat.is_none() {
            self.step_off(&Key::Todo(todo.id), cx);
        }
        let id = todo.id;
        change(Some(self.this.clone()), window, cx, move |host, ws| {
            api::done(host, ws, id)
        });
    }

    /// Puts back the selected log entry's todo, when it was done or deleted.
    fn put_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry(cx) else {
            return;
        };
        if !matches!(entry.what, What::Done | What::Deleted) {
            let say = "Only one that was done or deleted can be put back.";
            window.push_notification(Notification::info(say), cx);
            return;
        }
        let (id, at) = (entry.todo.id, entry.at);
        self.list.update(cx, |l, cx| l.select_id(Key::Todo(id), cx));
        change(Some(self.this.clone()), window, cx, move |host, ws| {
            api::undo(host, ws, id, Some(at))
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

    /// Does the selected agent's or system's todo now, or answers a unit's
    /// task in words.
    fn run_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task) = self.task(cx) {
            return self.own_words(task, window, cx);
        }
        let Some(todo) = self.selected(cx).filter(|t| t.owner() != Owner::You) else {
            return;
        };
        let this = self.this.clone();
        ctx::act(
            window,
            cx,
            move |host, ws| api::run_now(host, ws, todo.id),
            move |ok, window, cx| {
                if ok {
                    uplink_ui::toast(format!("Did “{}”", todo.title), window, cx);
                }
                let _ = this.update(cx, |this, cx| this.reload(cx));
            },
        );
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(todo) = self.selected(cx) else {
            return;
        };
        self.step_off(&Key::Todo(todo.id), cx);
        change(Some(self.this.clone()), window, cx, move |host, ws| {
            api::remove(host, ws, todo.id)
        });
    }

    fn open_unit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unit = match self.in_log(window, cx) {
            true => self.selected_entry(cx).and_then(|e| e.todo.unit.clone()),
            false => {
                let of_task = self.task(cx).map(|t| t.slug);
                of_task.or_else(|| self.selected(cx).and_then(|t| t.unit))
            }
        };
        if let Some(slug) = unit {
            navigate(unit_route(&slug), window, cx);
        }
    }

    fn open_link(&mut self, cx: &mut Context<Self>) {
        let of_task = self.task(cx).and_then(|t| t.url);
        if let Some(link) = of_task.or_else(|| self.selected(cx).and_then(|t| t.link)) {
            cx.open_url(&link);
        }
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        cx.set_global(Showing(view, self.range, self.mine));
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

    fn only_mine(&mut self, cx: &mut Context<Self>) {
        self.mine = !self.mine;
        self.set_view(self.view, cx);
    }

    /// Opens the log at its latest and takes the keys there, or shuts it and
    /// gives them back to the todos.
    fn toggle_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.log_open = !self.log_open;
        self.log.update(cx, |l, cx| l.select_first(cx));
        let to = match self.log_open {
            true => self.log.read(cx).focus_handle(),
            false => self.list.read(cx).focus_handle(),
        };
        window.focus(&to, cx);
        cx.notify();
    }

    /// How many of the rows on show are late or failed, the person's to do
    /// now, and the rest.
    fn counts(&self) -> (usize, usize, usize) {
        let shown: Vec<Todo> = self
            .todos
            .iter()
            .filter(|t| self.shown.contains(&Key::Todo(t.id)))
            .cloned()
            .collect();
        let (late, now) = count(&shown, self.now);
        (late, now, shown.len() - late - now)
    }

    fn render_empty(&self, cx: &App) -> Div {
        let a = appearance::get(cx);
        let secondary = a.base.text.secondary.0;
        let empty = div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.));
        if !self.todos.is_empty() {
            return empty.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(secondary)
                    .child("Nothing of yours.")
                    .child(widgets::keycap("M", cx))
                    .child("shows the agents' and the system's too."),
            );
        }
        let kind = |lead: AnyElement, what: &'static str, line: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().w(px(LEAD)).flex().justify_center().child(lead))
                .child(div().w(px(150.)).text_color(secondary).child(what))
                .child(
                    a.text(div(), &a.base.text_style.mono_meta)
                        .text_color(a.base.text.tertiary.0)
                        .child(line),
                )
        };
        let icon = |name: IconName| {
            Icon::new(name)
                .size(px(a.base.icon.size))
                .text_color(secondary)
                .into_any_element()
        };
        empty
            .child(widgets::tile(IconName::ListTodo, a.accent.accent, 44., cx))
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
                    .text_color(secondary)
                    .child("Press")
                    .child(widgets::keycap("A", cx))
                    .child("and say it in a line. Agents and Slack add to it too."),
            )
            .child(
                div()
                    .mt(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(kind(
                        widgets::checkbox(false, LEAD, cx).into_any_element(),
                        "Yours, to tick",
                        "review the design by friday",
                    ))
                    .child(kind(
                        icon(IconName::Bot),
                        "An agent's, to be told",
                        "@billing check the canary at 5pm",
                    ))
                    .child(kind(
                        icon(IconName::Terminal),
                        "The system's, to run",
                        "back up every day 2am $ rsync -a notes/ /mnt/nas",
                    )),
            )
    }

    /// On the selected todo: what an agent is told or what runs, in full, or
    /// one line on where the person's came from.
    fn render_detail(&self, todo: &Todo, cx: &App) -> Div {
        let a = appearance::get(cx);
        let types = &a.base.text_style;
        let quiet = a.base.text.tertiary.0;
        let unit = todo.unit.as_deref();
        let owner = todo.owner();
        let (label, body, style) = match owner {
            Owner::Agent => (
                format!("Tells {}", unit.unwrap_or(control::NAME)),
                todo.tell.clone().unwrap_or_default(),
                &types.body,
            ),
            Owner::System => (
                unit.map_or("Runs".into(), |u| format!("Runs in {u}")),
                todo.run.clone().unwrap_or_default(),
                &types.code,
            ),
            Owner::You => {
                let asked = todo.from.as_ref().map(|who| match todo.kind {
                    Kind::Review => format!("{who} asked for a review"),
                    Kind::Answer => format!("{who} waits for an answer"),
                    Kind::Do => format!("{who} asked"),
                });
                let added = todo.added.map(|at| match fmt::ago(at).as_str() {
                    "now" => "added just now".to_string(),
                    ago => format!("added {ago} ago"),
                });
                let facts: Vec<String> = [asked, added, todo.link.clone()]
                    .into_iter()
                    .flatten()
                    .collect();
                let body = match facts.is_empty() {
                    true => "Added by you".into(),
                    false => facts.join(" · "),
                };
                ("Yours".into(), body, &types.meta)
            }
        };
        let repeat = todo.repeats(self.now).map(|r| {
            a.text(div(), &types.meta)
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(quiet)
                .child(repeat_icon(quiet, cx))
                .child(r)
        });
        let text = a
            .text(div(), style)
            .text_color(a.base.text.secondary.0)
            .child(body);
        let (beside, below) = match owner {
            Owner::You => (Some(text.min_w_0().truncate()), None),
            Owner::Agent | Owner::System => (None, Some(text.text_color(a.base.text.primary.0))),
        };
        let head = a
            .text(div(), &types.meta)
            .h(px(DETAIL))
            .flex_shrink_0()
            .px(px(TRACK))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .w(px(LEAD))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .child(whose(todo, cx)),
            )
            .child(div().flex_shrink_0().text_color(quiet).child(label))
            .children(beside)
            .child(div().flex_1())
            .children(repeat);
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(a.frame.panel.hairline.0)
            .child(head)
            .children(below.map(|text| {
                div()
                    // Another todo's text starts from its top.
                    .id(("detail", todo.id as usize))
                    .max_h(px(DETAIL_BODY))
                    .overflow_y_scroll()
                    .pl(px(TRACK + LEAD + 10.))
                    .pr(px(TRACK))
                    .pb(px(12.))
                    .child(text.max_w(px(DETAIL_MEASURE)))
            }))
    }

    /// The log: one line shut; open, its entries beside the selected one's
    /// output.
    fn render_log(&self, focused: bool, cx: &mut Context<Self>) -> Div {
        let a = appearance::get(cx);
        let types = &a.base.text_style;
        let text = &a.base.text;
        let danger = a.base.status.danger.color.0;
        let hairline = a.frame.panel.hairline.0;
        let failed = self
            .entries
            .iter()
            .filter(|e| e.what == What::Failed && self.now - e.at < DAY)
            .count();
        let latest = self
            .entries
            .first()
            .map(|e| format!("{} · {} {}", e.todo.title, e.what.name(), since(e.at)));
        let bar = div()
            .id("log-bar")
            .h(px(LOG_BAR))
            .flex_shrink_0()
            .px(px(TRACK))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.toggle_log(window, cx)))
            .child(
                div().w(px(LEAD)).flex().justify_center().child(
                    Icon::new(if self.log_open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(a.base.icon.size_small))
                    .text_color(text.tertiary.0),
                ),
            )
            .child(a.text(div(), &types.section).child("Log"))
            .child(
                a.text(div(), &types.meta)
                    .flex_shrink_0()
                    .text_color(text.secondary.0)
                    .child(format!("{} this week", self.entries.len())),
            )
            .when(failed > 0, |el| {
                el.child(
                    a.text(div(), &types.meta)
                        .flex_shrink_0()
                        .text_color(danger)
                        .child(format!("{failed} failed in the last day")),
                )
            })
            .child(
                a.text(div(), &types.meta)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(text.tertiary.0)
                    .children(latest.filter(|_| !self.log_open)),
            )
            .child(widgets::keycap("L", cx));
        let panel = widgets::panel(Surface::Card, cx)
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden();
        if !self.log_open {
            return panel.child(bar);
        }
        let entry = self.selected_entry(cx);
        let undoable = entry.is_some_and(|e| matches!(e.what, What::Done | What::Deleted));
        let output = entry.map(|e| {
            let what = match e.todo.owner() {
                Owner::Agent => e.todo.tell.clone(),
                Owner::System => e.todo.run.as_ref().map(|r| format!("$ {r}")),
                Owner::You => None,
            };
            let lines = e.output.lines().map(|l| div().child(l.to_string()));
            div()
                .id("log-output")
                .size_full()
                .overflow_y_scroll()
                .px(px(14.))
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    a.text(div(), &types.meta)
                        .text_color(text.tertiary.0)
                        .child(format!("{} · {}", fmt::at(e.at), e.what.name())),
                )
                .children(what.map(|w| {
                    a.text(div(), &types.mono_meta)
                        .text_color(text.secondary.0)
                        .child(w)
                }))
                .child(
                    a.text(div(), &types.mono_meta)
                        .text_color(if e.what == What::Failed {
                            danger
                        } else {
                            text.primary.0
                        })
                        .children(lines),
                )
                .when(undoable && focused, |el| {
                    el.child(widgets::hint("Space", "Put it back", cx))
                })
        });
        panel.child(bar).child(
            div()
                .h(px(LOG_BODY))
                .flex()
                .border_t_1()
                .border_color(hairline)
                .child(div().flex_1().min_w_0().child(self.log.clone()))
                .child(
                    div()
                        .w(relative(0.4))
                        .flex_shrink_0()
                        .border_l_1()
                        .border_color(hairline)
                        .bg(a.base.surface.well.alpha(0.5))
                        .children(output),
                ),
        )
    }
}

impl Screen for TodoScreen {
    fn title(&self, _: &App) -> SharedString {
        "Todo".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        let a = appearance::get(cx);
        let (late, now, later) = self.counts();
        // Not those that someone else's step comes before.
        let ready = |t: &&AskView| t.ask != Ask::Later && self.shown.contains(&Key::of(t));
        let tasks = self.asks.iter().filter(ready).count();
        let mut out = Vec::new();
        if tasks > 0 {
            out.push(Span::dot(
                a.base.status.owed.color.0,
                format!("{tasks} in units"),
            ));
        }
        if late + now + later == 0 {
            return out;
        }
        if late > 0 {
            out.push(Span::dot(
                a.base.status.danger.color.0,
                format!("{late} overdue"),
            ));
        }
        out.push(Span::dot(a.accent.accent, format!("{now} now")));
        out.push(Span::dot(a.base.text.tertiary.0, format!("{later} later")));
        out
    }

    /// The filter and the view toggle, and in the timeline its range.
    fn status(&self, cx: &App) -> Option<AnyElement> {
        let a = appearance::get(cx);
        let chip = |label: &'static str, on: bool| -> Stateful<Div> {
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
        };
        let group = || {
            div()
                .p(px(3.))
                .flex()
                .gap(px(2.))
                .rounded(px(a.frame.radius.button))
                .bg(a.base.fill.raised.0)
        };
        let keyed = |el: Div, key: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(el)
                .child(widgets::keycaps(key, cx))
        };
        let segment = |label: &'static str, view: View| {
            let this = self.this.clone();
            chip(label, self.view == view).on_click(move |_, _, cx| {
                this.update(cx, |this, cx| this.set_view(view, cx)).ok();
            })
        };
        let only = |label: &'static str, mine: bool| {
            let this = self.this.clone();
            chip(label, self.mine == mine).on_click(move |_, _, cx| {
                this.update(cx, |this, cx| {
                    if this.mine != mine {
                        this.only_mine(cx)
                    }
                })
                .ok();
            })
        };
        let range = (self.view == View::Timeline).then(|| {
            let label = a
                .text(div(), &a.base.text_style.meta)
                .text_color(a.base.text.secondary.0)
                .child(RANGES[self.range].label);
            keyed(label, "− +")
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .children(range)
                .child(keyed(
                    group().child(only("All", false)).child(only("Mine", true)),
                    "M",
                ))
                .child(keyed(
                    group()
                        .child(segment("List", View::List))
                        .child(segment("Timeline", View::Timeline)),
                    "V",
                ))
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
            Hint::new("R", "Run now, answer"),
            Hint::new("1–9 Y N", "Answer"),
            Hint::new("⌘Z", "Undo an answer"),
            Hint::new("↵", "Unit"),
            Hint::new("O", "Link"),
            Hint::new("⌘⌫", "Delete"),
            Hint::new("M", "Only mine"),
            Hint::new("L", "Log"),
        ];
        hints.extend(match self.view {
            View::List => vec![Hint::new("V", "Timeline")],
            View::Timeline => vec![Hint::new("V", "List"), Hint::new("− +", "Range")],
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let range = &RANGES[self.range];
        let empty = self.shown.is_empty();
        let in_log = self.in_log(window, cx);
        let span = (self.view == View::Timeline && !empty).then(|| range.span(self.now));
        let on_show = |key: Key| self.shown.contains(&key);
        let detail = match self.task(cx).filter(|t| on_show(Key::of(t))) {
            Some(task) => Some(self.render_task(&task, cx)),
            None => {
                let todo = self.selected(cx).filter(|t| on_show(Key::Todo(t.id)));
                todo.map(|t| self.render_detail(&t, cx))
            }
        };
        let held = self.render_held(cx);
        let todos = widgets::panel(Surface::Card, cx)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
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
            .children(held)
            .children(detail);
        let log = self.render_log(in_log, cx);
        // In the log the keys that change a todo do nothing: its selection is
        // not the one in sight.
        let on_todo = |f: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if !this.in_log(window, cx) {
                    f(this, window, cx)
                }
            }
        };
        let (priority, run, delete) = (
            on_todo(Self::next_priority),
            on_todo(Self::run_now),
            on_todo(Self::delete),
        );
        let change_when = on_todo(|this, w, cx| {
            if let Some(todo) = this.selected(cx) {
                when(todo, this.this.clone(), w, cx)
            }
        });
        let link = on_todo(|this, _, cx| this.open_link(cx));
        let yes = on_todo(|this, w, cx| this.yes_no(true, w, cx));
        let no = on_todo(|this, w, cx| this.yes_no(false, w, cx));
        widgets::stack([todos, log], cx)
            .key_context("Todo")
            .size_full()
            .on_action(cx.listener(|this, _: &Tick, w, cx| {
                if this.in_log(w, cx) {
                    this.put_back(w, cx)
                } else if let Some(task) = this.task(cx) {
                    this.finish(task, w, cx)
                } else if let Some(todo) = this.selected(cx) {
                    this.tick(&todo, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Add, w, cx| add(Some(this.this.clone()), w, cx)))
            .on_action(cx.listener(move |this, _: &When, w, cx| change_when(this, w, cx)))
            .on_action(cx.listener(move |this, _: &NextPriority, w, cx| priority(this, w, cx)))
            .on_action(cx.listener(move |this, _: &RunNow, w, cx| run(this, w, cx)))
            .on_action(cx.listener(|this, _: &OpenUnit, w, cx| this.open_unit(w, cx)))
            .on_action(cx.listener(move |this, _: &OpenLink, w, cx| link(this, w, cx)))
            .on_action(cx.listener(move |this, _: &Delete, w, cx| delete(this, w, cx)))
            .on_action(cx.listener(|this, pick: &Pick, w, cx| {
                if !this.in_log(w, cx) {
                    this.pick(pick.0, w, cx)
                }
            }))
            .on_action(cx.listener(move |this, _: &Yes, w, cx| yes(this, w, cx)))
            .on_action(cx.listener(move |this, _: &No, w, cx| no(this, w, cx)))
            .on_action(cx.listener(|this, _: &TakeBack, _, cx| this.take_back(cx)))
            .on_action(cx.listener(|this, _: &Flip, _, cx| this.flip(cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom(-1, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom(1, cx)))
            .on_action(cx.listener(|this, _: &OnlyMine, _, cx| this.only_mine(cx)))
            .on_action(cx.listener(|this, _: &ToggleLog, w, cx| this.toggle_log(w, cx)))
    }
}

impl Row for Line {
    type Id = Key;

    fn id(&self) -> Key {
        match self {
            Line::Todo(item) => Key::Todo(item.todo.id),
            Line::Task(task) => Key::of(task),
        }
    }

    fn render(&self, _: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        match self {
            Line::Todo(item) => item.render(cx),
            Line::Task(task) => tasks::row(task, cx),
        }
    }
}

impl Item {
    fn render(&self, cx: &App) -> AnyElement {
        let a = appearance::get(cx);
        let t = &self.todo;
        let you = t.owner() == Owner::You;
        let late = t.failed || t.group(self.now) == Group::Overdue;
        let text = &a.base.text;
        let danger = a.base.status.danger.color.0;
        let title = a
            .text(div(), &a.base.text_style.row_title)
            .flex_shrink_0()
            .max_w_full()
            .truncate()
            .text_color(if you && t.priority != Priority::Low {
                text.primary.0
            } else {
                text.secondary.0
            })
            .when(t.priority == Priority::High, |el| {
                el.font_weight(FontWeight::SEMIBOLD)
            })
            .child(t.title.clone());
        let high = (t.priority == Priority::High).then(|| {
            let warn = a.base.status.warn;
            widgets::pill("high", warn.color.0, a.tint(warn), cx).flex_shrink_0()
        });
        let when = a
            .text(div(), &a.base.text_style.mono_meta)
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_color(if late { danger } else { text.secondary.0 })
            .child(match (&self.failed, t.late_at()) {
                (Some((at, _)), _) => format!("failed {}", since(*at)),
                (None, Some(at)) if you && late => format!("{} late", fmt::ago(at)),
                _ => t.when(self.now),
            });
        let lead = if you {
            let (todo, screen) = (t.clone(), self.screen.clone());
            div()
                .id(("tick", t.id as usize))
                .flex_shrink_0()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    let _ = screen.update(cx, |this, cx| this.tick(&todo, window, cx));
                })
                .child(widgets::checkbox(false, LEAD, cx))
                .into_any_element()
        } else {
            div()
                .size(px(LEAD))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(whose(t, cx))
                .into_any_element()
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
        // Who asked, its unit, that it has a link, and that it repeats.
        let about = asked(t, text.tertiary.0, cx)
            .map(IntoElement::into_any_element)
            .into_iter()
            .chain(chip)
            .chain(link);
        let repeat = t.repeats(self.now).map(|r| {
            a.text(div(), &a.base.text_style.meta)
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .text_color(text.tertiary.0)
                .child(repeat_icon(text.tertiary.0, cx))
                .when(self.span.is_none(), |el| el.child(r))
        });
        let why = self.failed.as_ref().map(|(_, why)| {
            a.text(div(), &a.base.text_style.meta)
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(danger)
                .child(why.clone())
        });
        let row = div().px(px(ROW_PAD)).flex().items_center();
        let Some(span) = self.span else {
            return row
                .h(px(ROW))
                .gap(px(ROW_GAP))
                .child(lead)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(title)
                        .children(high)
                        .children(about)
                        .children(repeat)
                        .children(why),
                )
                .child(when)
                .into_any_element();
        };
        let mark = span.mark(t);
        // The space before the label gives way, so a label too long to start
        // at its mark ends at the right edge.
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
                    .child(lead)
                    .child(title.flex_shrink(1.).min_w_0())
                    .children(high)
                    .children(about)
                    .children(repeat)
                    .child(when)
                    .when(mark == Mark::Off, |el| {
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
                    .child(timeline::lane(mark, &self.later, cx)),
            )
            .into_any_element()
    }
}

impl Row for Event {
    type Id = (i64, u32);

    fn id(&self) -> (i64, u32) {
        key(&self.0)
    }

    fn render(&self, _: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        let a = appearance::get(cx);
        let e = &self.0;
        let text = &a.base.text;
        let types = &a.base.text_style;
        let status = &a.base.status;
        let what = match e.what {
            What::Failed => status.danger.color.0,
            What::Done => status.ok.color.0,
            What::Told | What::Ran => text.secondary.0,
            What::Skipped | What::Deleted => text.tertiary.0,
        };
        div()
            .h(px(LOG_ROW))
            .px(px(ROW_PAD))
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .child(
                div()
                    .size(px(LEAD))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(whose(&e.todo, cx)),
            )
            .child(
                a.text(div(), &types.body)
                    .flex_shrink_0()
                    .max_w(relative(0.5))
                    .truncate()
                    .child(e.todo.title.clone()),
            )
            .child(
                a.text(div(), &types.meta)
                    .flex_shrink_0()
                    .text_color(what)
                    .child(e.what.name()),
            )
            .child(
                a.text(div(), &types.meta)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(text.tertiary.0)
                    .child(last_line(&e.output).to_string()),
            )
            .child(
                a.text(div(), &types.mono_meta)
                    .flex_shrink_0()
                    .text_color(text.tertiary.0)
                    .child(since(e.at)),
            )
            .into_any_element()
    }
}

impl Global for Counts {}

impl Global for Showing {}

impl Default for Showing {
    fn default() -> Self {
        Self(View::List, USUAL, false)
    }
}

/// The todos, the log, and where each repeating todo falls next.
fn load(host: &Host, ws: &str) -> Loaded {
    let todos = api::list(host, ws).unwrap_or_default();
    let until = time::now_ms() + AHEAD;
    let later = todos
        .iter()
        .filter(|t| t.repeat.is_some())
        .map(|t| (t.id, later(t, until)))
        .collect();
    Loaded {
        entries: api::log(host, ws).unwrap_or_default(),
        asks: host.units(ws).map(|u| u.asks()).unwrap_or_default(),
        todos,
        later,
    }
}

/// A repeating todo's times after its next and before `until`, one more than
/// the timeline draws apart at the most.
fn later(todo: &Todo, until: i64) -> Vec<i64> {
    let (Some(repeat), Some(mut at)) = (&todo.repeat, todo.after) else {
        return Vec::new();
    };
    let until = todo.until.map_or(until, |at| until.min(at + 1));
    let mut out = Vec::new();
    while out.len() <= DENSE {
        match crate::line::next(repeat, None, at) {
            Some(next) if next < until => {
                out.push(next);
                at = next;
            }
            _ => break,
        }
    }
    out
}

fn key(entry: &Entry) -> (i64, u32) {
    (entry.at, entry.todo.id)
}

fn last_line(output: &str) -> &str {
    output.lines().last().unwrap_or_default()
}

/// `5m ago`, or `just now`.
fn since(at: i64) -> String {
    match fmt::ago(at).as_str() {
        "now" => "just now".into(),
        ago => format!("{ago} ago"),
    }
}

/// Whose a todo is, as an icon: a person, the unit's blip for an agent, a
/// terminal for the system.
fn whose(todo: &Todo, cx: &App) -> AnyElement {
    let a = appearance::get(cx);
    let icon = |name: IconName| {
        Icon::new(name)
            .size(px(a.base.icon.size))
            .text_color(a.base.text.secondary.0)
            .into_any_element()
    };
    match todo.owner() {
        Owner::You => icon(IconName::User),
        Owner::Agent => uplink_ui::blip(todo.unit.as_deref().unwrap_or(control::NAME), LEAD, cx),
        Owner::System => icon(IconName::Terminal),
    }
}

fn repeat_icon(color: Hsla, cx: &App) -> Icon {
    Icon::new(IconName::Repeat)
        .size(px(appearance::get(cx).base.icon.size_small))
        .flex_shrink_0()
        .text_color(color)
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
    let (host, ws) = (ctx::host(cx), ctx::workspace(cx));
    prompt_previewed(
        "Add todo",
        ADD_PLACEHOLDER,
        move |line| {
            let now = time::now_ms();
            let todo = api::parse(line, now);
            match wrong(&todo, &host, &ws) {
                _ if line.trim().is_empty() => (ADD_HELP.into(), true),
                Some(why) => (why, false),
                None => (said(&todo, now), true),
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
                        this.list.update(cx, |l, cx| l.select_id(Key::Todo(id), cx));
                        this.reload(cx);
                    });
                },
            );
        },
        window,
        cx,
    );
}

/// Asks when `todo` is for, on one line, and sets its times and its repeat.
fn when(todo: Todo, screen: WeakEntity<TodoScreen>, window: &mut Window, cx: &mut App) {
    let (host, ws) = (ctx::host(cx), ctx::workspace(cx));
    let was = todo.clone();
    prompt_previewed(
        format!("When: {}", todo.title),
        WHEN_HELP,
        move |line| {
            let now = time::now_ms();
            let Some(new) = retimed(&was, line, now) else {
                return match line.trim() {
                    "" => (WHEN_HELP.into(), true),
                    _ => (
                        "Not a time. Say after…, by…, every…, or clear".into(),
                        false,
                    ),
                };
            };
            match wrong(&new, &host, &ws) {
                Some(why) => (why, false),
                None if was.repeat.is_some() && new.repeat.is_none() => {
                    (format!("{} · stops repeating", timing(&new, now)), true)
                }
                None => (timing(&new, now), true),
            }
        },
        move |line, window, cx| {
            let todo = todo.clone();
            change(Some(screen.clone()), window, cx, move |host, ws| {
                let new = retimed(&todo, &line, time::now_ms())
                    .ok_or_else(|| anyhow::anyhow!("not a time: {line}"))?;
                api::edit(host, ws, todo.id, |t| {
                    (t.after, t.before) = (new.after, new.before);
                    (t.repeat, t.until) = (new.repeat, new.until);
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

/// `todo` with the times typed on `line`: `after 5pm by 8pm`, `every friday
/// 5pm`, or `clear` for none. None when the line is anything else.
fn retimed(todo: &Todo, line: &str, now: i64) -> Option<Todo> {
    let typed = api::parse(line, now);
    let timed = typed.after.is_some() || typed.before.is_some();
    let clear = line.trim().eq_ignore_ascii_case("clear");
    let plain = typed.title.is_empty() && typed.run.is_none() && typed.unit.is_none();
    (clear || (timed && plain)).then(|| Todo {
        after: typed.after.filter(|_| !clear),
        before: typed.before.filter(|_| !clear),
        repeat: typed.repeat.filter(|_| !clear),
        until: typed.until.filter(|_| !clear),
        ..todo.clone()
    })
}

/// Why `todo` cannot be kept as it is, in words for the prompt.
fn wrong(todo: &Todo, host: &Host, ws: &str) -> Option<String> {
    let you = todo.owner() == Owner::You;
    let unknown = todo.unit.as_deref().filter(|slug| {
        *slug != control::NAME && host.core(ws).is_ok_and(|w| w.unit(slug).is_err())
    });
    Some(match (todo.after, todo.before) {
        _ if todo.title.is_empty() => "It needs a title".into(),
        (Some(a), Some(b)) if a >= b => "It can only start before it is due".into(),
        _ if unknown.is_some() => format!("No open unit {}", unknown.unwrap_or_default()),
        (None, _) if !you => "Say when: at 5pm, tomorrow 9am, every weekday 9:30".into(),
        (_, Some(_)) if !you => "Only a todo of yours has a deadline".into(),
        _ => return None,
    })
}

/// What a line was taken for: `Deploy billing · 17:00 – 20:00 · high`,
/// `Digest · every weekday 09:30 · first tomorrow 09:30 · runs uplink …`.
fn said(todo: &Todo, now: i64) -> String {
    let whose = match todo.owner() {
        Owner::You => None,
        Owner::Agent => Some(format!(
            "tells {}",
            todo.unit.as_deref().unwrap_or(control::NAME)
        )),
        Owner::System => Some(format!("runs {}", todo.run.as_deref().unwrap_or_default())),
    };
    let priority = (todo.priority != Priority::Normal).then(|| todo.priority.name().to_string());
    let timing = todo.after.or(todo.before).map(|_| timing(todo, now));
    [Some(todo.title.clone()), timing, whose, priority]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// When a todo is for: `17:00 – 20:00`, `every Fri 17:00 · first 17:00`,
/// `Any time`.
fn timing(todo: &Todo, now: i64) -> String {
    let when = todo.when(now);
    match todo.repeats(now) {
        Some(every) => format!("{every} · first {when}"),
        None if when.is_empty() => "Any time".into(),
        None => when,
    }
}

/// How many todos are late or failed, and how many of the person's can be
/// done now.
fn count(todos: &[Todo], now: i64) -> (usize, usize) {
    let late = |t: &&Todo| t.failed || t.group(now) == Group::Overdue;
    let ready = |t: &&Todo| t.owner() == Owner::You && t.group(now) == Group::Now;
    (
        todos.iter().filter(late).count(),
        todos.iter().filter(ready).count(),
    )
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

async fn recount(host: &Arc<Host>, workspaces: Vec<String>, cx: &mut AsyncApp) {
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
