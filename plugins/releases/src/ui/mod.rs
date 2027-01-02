//! The release train's screen: a line for each release on its way, the PRs
//! that are on none, and what has arrived. It shows; nothing on it acts on a
//! release.

mod track;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AsyncApp, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Global,
    Hsla, KeyBinding, SharedString, Task, Window, actions, div, prelude::*, px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_api::Host;
use uplink_api::core::{control, time};
use uplink_ui::appearance::{self, Surface};
use uplink_ui::list::{List, Row, Section};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, blip, ctx, fmt, navigate,
    unit_route, widgets,
};

use crate::api::{self, DAY, ID, Loose, Release, Stage, State};
use track::{Node, heads, nodes, track};

actions!(releases, [OpenUnit, OnGitHub, LookAgain, ToggleHistory]);

const TICK: Duration = Duration::from_secs(60);
const ROW: f32 = 60.;
const LOOSE_ROW: f32 = 34.;
const PAST_ROW: f32 = 30.;
const ROW_PAD: f32 = 10.;
const ROW_GAP: f32 = 12.;
/// From the panel's edges to a row's content: what the list puts around it,
/// and the row's own padding.
const EDGE: f32 = 7. + ROW_PAD;
const SIGN: f32 = 22.;
/// What is released, and the word on where it stands, beside the track.
const NAME: f32 = 0.3;
const STANDS: f32 = 148.;
const HEAD: f32 = 34.;
const DETAIL: f32 = 220.;
const PAST_BAR: f32 = 38.;
const PAST_BODY: f32 = 260.;

pub struct ReleasesUi;

struct TrainScreen {
    list: Entity<List<Line>>,
    past: Entity<List<Gone>>,
    loaded: Loaded,
    now: i64,
    past_open: bool,
    /// Asking GitHub.
    looking: bool,
    loading: Task<()>,
    _look: Task<()>,
    _events: Task<()>,
    _clock: Task<()>,
}

/// What the screen reads, off the main thread.
#[derive(Default)]
struct Loaded {
    releases: Vec<Release>,
    history: Vec<Release>,
    loose: Vec<Loose>,
    steps: Vec<String>,
    /// The step that puts a release live, by its place.
    live: Option<usize>,
    /// Why the way there is shut, and until when.
    shut: Option<(String, i64)>,
    error: Option<String>,
}

enum Line {
    Release(Box<Item>),
    Loose(Loose),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    Release(u32),
    Loose(String),
}

/// A release's row.
struct Item {
    release: Release,
    nodes: Vec<Node>,
    barrier: Option<usize>,
    stands: Stands,
}

/// Where a release stands, in words: what, since when or until when, and
/// what of.
struct Stands {
    word: String,
    aside: String,
    /// `next: prod · acme/deploy#141`.
    next: String,
    tone: Tone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Plain,
    Quiet,
    Good,
    Owed,
    Bad,
}

/// One that left the train.
struct Gone(Release);

/// Each workspace's releases that wait for the person, and the bad ones.
#[derive(Default)]
struct Counts(HashMap<String, (usize, usize)>);

impl Global for Counts {}

fn route() -> Route {
    Route::new(ID, "train")
}

impl UiPlugin for ReleasesUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        let (waiting, bad) = cx
            .try_global::<Counts>()
            .and_then(|c| c.0.get(&*ctx::workspace(cx)).copied())
            .unwrap_or_default();
        vec![Page {
            route: route(),
            title: "Release train".into(),
            icon: IconName::TramFront,
            pinned: false,
            badge: (waiting + bad > 0).then_some(waiting + bad),
            live: None,
            alert: bad > 0,
        }]
    }

    fn open(&self, _: &Route, _: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        Some(Box::new(cx.new(TrainScreen::new)))
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        let open = |window: &mut Window, cx: &mut App| navigate(route(), window, cx);
        vec![Command::new("Go to", "Release train", open).icon(IconName::TramFront)]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let keys = Some("Releases && !Input");
        vec![
            KeyBinding::new("enter", OpenUnit, keys),
            KeyBinding::new("o", OnGitHub, keys),
            KeyBinding::new("r", LookAgain, keys),
            KeyBinding::new("h", ToggleHistory, keys),
        ]
    }

    fn install(&self, cx: &mut App) {
        watch_counts(cx);
    }
}

impl TrainScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let events = ctx::subscribe(cx, |this: &mut Self, event, cx| {
            let units = matches!(event, uplink_api::Event::Units { .. });
            if ctx::from_plugin(event, ID, cx) || (units && ctx::concerns(event, cx)) {
                this.reload(cx);
            }
        });
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this
                    .update(cx, |this: &mut Self, cx| this.reload(cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut screen = Self {
            list: cx.new(|cx| List::new(cx).plain()),
            past: cx.new(|cx| List::new(cx).plain()),
            loaded: Loaded::default(),
            now: time::now_ms(),
            past_open: false,
            looking: false,
            loading: Task::ready(()),
            _look: Task::ready(()),
            _events: events,
            _clock: clock,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = ctx::load(cx, load, |this, loaded, cx| {
            this.loaded = loaded;
            this.show(cx);
        });
    }

    /// Hands the lists their rows.
    fn show(&mut self, cx: &mut Context<Self>) {
        self.now = time::now_ms();
        let on = &self.loaded;
        let quiet = |title: &str, foldable, rows| Section {
            title: title.to_string().into(),
            color: None,
            aside: None,
            foldable,
            rows,
        };
        let trains = on.releases.iter().map(|r| {
            let barrier = on.live.filter(|i| {
                let over = |name| r.step(name).is_none_or(|s| s.state.over());
                on.shut.is_some() && !over(&on.steps[*i])
            });
            Line::Release(Box::new(Item {
                nodes: nodes(r, &on.steps, self.now),
                stands: stands(
                    r,
                    barrier.and(on.shut.as_ref()),
                    &on.steps,
                    on.live,
                    self.now,
                ),
                release: r.clone(),
                barrier,
            }))
        });
        let mut sections = vec![quiet("", false, trains.collect())];
        for (title, merged) in [("Merged, on no release", true), ("Not merged yet", false)] {
            let of = on.loose.iter().filter(|l| l.merged.is_some() == merged);
            let rows: Vec<Line> = of.cloned().map(Line::Loose).collect();
            if !rows.is_empty() {
                sections.push(quiet(title, true, rows));
            }
        }
        let ids: Vec<Key> = sections.iter().flat_map(|s| &s.rows).map(Row::id).collect();
        self.list.update(cx, |l, cx| {
            l.set_sections(sections, cx);
            if l.selected().is_none_or(|id| !ids.contains(id)) {
                l.select_first(cx);
            }
        });
        let mut days: Vec<Section<Gone>> = Vec::new();
        for r in &self.loaded.history {
            let title = day(r.ended.unwrap_or_default(), self.now);
            if days.last().is_none_or(|s| s.title != title) {
                days.push(Section {
                    title: title.into(),
                    color: None,
                    aside: None,
                    foldable: false,
                    rows: Vec::new(),
                });
            }
            if let Some(day) = days.last_mut() {
                day.rows.push(Gone(r.clone()));
            }
        }
        let history = &self.loaded.history;
        self.past.update(cx, |l, cx| {
            l.set_sections(days, cx);
            if l.selected()
                .is_none_or(|id| !history.iter().any(|r| r.id == *id))
            {
                l.select_first(cx);
            }
        });
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<&Release> {
        match self.list.read(cx).selected()? {
            Key::Release(id) => self.loaded.releases.iter().find(|r| r.id == *id),
            Key::Loose(_) => None,
        }
    }

    fn selected_loose(&self, cx: &App) -> Option<&Loose> {
        match self.list.read(cx).selected()? {
            Key::Loose(pr) => self.loaded.loose.iter().find(|l| &l.pr == pr),
            Key::Release(_) => None,
        }
    }

    fn selected_past(&self, cx: &App) -> Option<&Release> {
        let id = *self.past.read(cx).selected()?;
        self.loaded.history.iter().find(|r| r.id == id)
    }

    /// Whether the keys go to the history.
    fn in_past(&self, window: &Window, cx: &App) -> bool {
        let handle = self.past.read(cx).focus_handle();
        self.past_open && handle.contains_focused(window, cx)
    }

    /// The release the keys are for.
    fn at(&self, window: &Window, cx: &App) -> Option<&Release> {
        match self.in_past(window, cx) {
            true => self.selected_past(cx),
            false => self.selected(cx),
        }
    }

    fn open_unit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let of_release = self.at(window, cx).map(|r| {
            let unit = r.unit.clone();
            unit.unwrap_or_else(|| control::NAME.to_string())
        });
        let unit = of_release.or_else(|| self.selected_loose(cx).map(|l| l.unit.clone()));
        if let Some(slug) = unit {
            navigate(unit_route(&slug), window, cx);
        }
    }

    fn on_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = match self.at(window, cx) {
            Some(release) => api::url(release),
            None => self.selected_loose(cx).map(|l| l.url.clone()),
        };
        if let Some(url) = url {
            cx.open_url(&url);
        }
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        self._look = ctx::load_in(window, cx, api::look, |this, looked, window, cx| {
            this.looking = false;
            uplink_ui::report(looked, window, cx);
            this.reload(cx);
            cx.notify();
        });
        cx.notify();
    }

    fn toggle_past(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.past_open = !self.past_open;
        let to = match self.past_open {
            true => self.past.read(cx).focus_handle(),
            false => self.list.read(cx).focus_handle(),
        };
        window.focus(&to, cx);
        cx.notify();
    }

    /// The names over the columns.
    fn render_heads(&self, cx: &App) -> Div {
        let a = appearance::get(cx);
        div()
            .h(px(HEAD))
            .flex_shrink_0()
            .px(px(EDGE))
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .border_b_1()
            .border_color(a.frame.panel.hairline.0)
            .child(div().w(px(SIGN)).flex_shrink_0())
            .child(div().w(relative(NAME)).flex_shrink_0())
            .child(heads(&self.loaded.steps, cx).flex_1().min_w_0())
            .child(div().w(px(STANDS)).flex_shrink_0())
    }

    fn render_empty(&self, cx: &App) -> Div {
        let a = appearance::get(cx);
        let (title, text) = match &self.loaded.error {
            Some(e) => ("The releases cannot be read", e.clone()),
            None => (
                "Nothing is on its way",
                "Once a PR of a unit merges, its agent puts the release here and reports each step."
                    .to_string(),
            ),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .child(widgets::tile(IconName::TramFront, a.accent.accent, 44., cx))
            .child(
                a.text(div(), &a.base.text_style.heading)
                    .mt(px(6.))
                    .child(title),
            )
            .child(div().text_color(a.base.text.secondary.0).child(text))
    }

    /// What is known of the selected release, under the rows.
    fn render_detail(&self, r: &Release, cx: &App) -> Div {
        let a = appearance::get(cx);
        let hairline = a.frame.panel.hairline.0;
        let half = |id: &'static str| {
            div()
                .id((id, r.id as usize))
                .flex_1()
                .min_w_0()
                .max_h(px(DETAIL))
                .overflow_y_scroll()
                .py(px(10.))
        };
        div()
            .flex_shrink_0()
            .flex()
            .border_t_1()
            .border_color(hairline)
            .child(half("steps").px(px(EDGE)).child(steps(r, cx)))
            .child(
                half("checks")
                    .px(px(EDGE))
                    .border_l_1()
                    .border_color(hairline)
                    .child(checks(r, self.now, cx)),
            )
    }

    /// The history: one line shut; open, its releases beside the selected
    /// one's steps and checks.
    fn render_past(&self, cx: &mut Context<Self>) -> Div {
        let a = appearance::get(cx);
        let types = &a.base.text_style;
        let text = &a.base.text;
        let hairline = a.frame.panel.hairline.0;
        let history = &self.loaded.history;
        let latest = history
            .first()
            .map(|r| format!("{} · {} {}", r.label(), ended(r), since(r.ended)));
        let chevron = match self.past_open {
            true => IconName::ChevronDown,
            false => IconName::ChevronRight,
        };
        let bar = div()
            .id("history")
            .h(px(PAST_BAR))
            .flex_shrink_0()
            .px(px(EDGE))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.toggle_past(window, cx)))
            .child(
                div().w(px(SIGN)).flex().justify_center().child(
                    Icon::new(chevron)
                        .size(px(a.base.icon.size_small))
                        .text_color(text.tertiary.0),
                ),
            )
            .child(a.text(div(), &types.section).child("History"))
            .child(
                a.text(div(), &types.meta)
                    .flex_shrink_0()
                    .text_color(text.secondary.0)
                    .child(format!("{} since last month", history.len())),
            )
            .child(
                a.text(div(), &types.meta)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(text.tertiary.0)
                    .children(latest.filter(|_| !self.past_open)),
            )
            .child(widgets::keycap("H", cx));
        let panel = widgets::panel(Surface::Card, cx)
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(bar);
        if !self.past_open {
            return panel;
        }
        let of = self.selected_past(cx);
        panel.child(
            div()
                .h(px(PAST_BODY))
                .flex()
                .border_t_1()
                .border_color(hairline)
                .child(div().flex_1().min_w_0().child(self.past.clone()))
                .child(
                    div()
                        .w(relative(0.45))
                        .flex_shrink_0()
                        .border_l_1()
                        .border_color(hairline)
                        .bg(a.base.surface.well.alpha(0.5))
                        .children(of.map(|r| {
                            div()
                                .id(("gone", r.id as usize))
                                .size_full()
                                .overflow_y_scroll()
                                .px(px(EDGE))
                                .py(px(10.))
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                .child(steps(r, cx))
                                .child(checks(r, self.now, cx))
                        })),
                ),
        )
    }
}

impl Screen for TrainScreen {
    fn title(&self, _: &App) -> SharedString {
        "Release train".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        let a = appearance::get(cx);
        let status = &a.base.status;
        let all = &self.loaded.releases;
        let count = |f: fn(&Release) -> bool| all.iter().filter(|r| f(r)).count();
        let bad = count(|r| r.stage() == Stage::Bad);
        let waiting = count(Release::waits);
        let watched = count(|r| r.stage() == Stage::Monitoring);
        let moving = all.len() - bad - waiting - watched;
        let of = [
            (bad, status.danger.color.0, "bad"),
            (waiting, status.owed.color.0, "waiting for you"),
            (moving, a.accent.accent, "on the way"),
            (watched, status.ok.color.0, "monitored"),
        ];
        of.into_iter()
            .filter(|(n, ..)| *n > 0)
            .map(|(n, color, what)| Span::dot(color, format!("{n} {what}")))
            .collect()
    }

    /// Why the way to prod is shut, and the time.
    fn status(&self, cx: &App) -> Option<AnyElement> {
        let a = appearance::get(cx);
        let danger = a.base.status.danger.color.0;
        let on = &self.loaded;
        let shut = on.shut.as_ref().map(|(why, until)| {
            let live = on.live.map_or("", |i| on.steps[i].as_str());
            let why = match why.as_str() {
                "" => String::new(),
                why => format!("{why}: "),
            };
            a.text(div(), &a.base.text_style.meta)
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(danger)
                .child(
                    Icon::new(IconName::Lock)
                        .size(px(a.base.icon.size_small))
                        .text_color(danger),
                )
                .child(format!("{why}{live} is shut until {}", clock(*until)))
        });
        let again = match self.looking {
            true => widgets::spinner("look", a.accent.accent, 14., cx),
            false => widgets::keycap("R", cx).into_any_element(),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .children(shut)
                .child(
                    a.text(div(), &a.base.text_style.heading)
                        .child(clock(self.now)),
                )
                .child(again)
                .into_any_element(),
        )
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("J K", "Move"),
            Hint::new("↵", "Open its unit"),
            Hint::new("O", "On GitHub"),
            Hint::new("R", "Look again"),
            Hint::new("H", "History"),
        ]
    }
}

impl Focusable for TrainScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle()
    }
}

impl Render for TrainScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let none = self.loaded.releases.is_empty();
        // The open history needs the room, and shows the steps of its own.
        let detail = self.selected(cx).filter(|_| !self.past_open);
        let detail = detail.map(|r| self.render_detail(r, cx));
        let train = widgets::panel(Surface::Card, cx)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .map(|el| match none {
                true => el.child(self.render_empty(cx)),
                false => el.child(self.render_heads(cx)),
            })
            .when(!none || !self.loaded.loose.is_empty(), |el| {
                el.child(div().flex_1().min_h_0().child(self.list.clone()))
            })
            .children(detail);
        let past = self.render_past(cx);
        widgets::stack([train, past], cx)
            .key_context("Releases")
            .size_full()
            .on_action(cx.listener(|this, _: &OpenUnit, w, cx| this.open_unit(w, cx)))
            .on_action(cx.listener(|this, _: &OnGitHub, w, cx| this.on_github(w, cx)))
            .on_action(cx.listener(|this, _: &LookAgain, w, cx| this.look(w, cx)))
            .on_action(cx.listener(|this, _: &ToggleHistory, w, cx| this.toggle_past(w, cx)))
    }
}

impl Row for Line {
    type Id = Key;

    fn id(&self) -> Key {
        match self {
            Line::Release(item) => Key::Release(item.release.id),
            Line::Loose(l) => Key::Loose(l.pr.clone()),
        }
    }

    fn render(&self, _: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        match self {
            Line::Release(item) => item.render(cx),
            Line::Loose(l) => loose(l, cx),
        }
    }
}

impl Item {
    fn render(&self, cx: &App) -> AnyElement {
        let a = appearance::get(cx);
        let types = &a.base.text_style;
        let text = &a.base.text;
        let r = &self.release;
        let name = div()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .child(
                a.text(div(), &types.body)
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(r.label()),
            )
            .child(
                a.text(div(), &types.body)
                    .min_w_0()
                    .truncate()
                    .text_color(text.secondary.0)
                    .child(r.what.clone()),
            );
        let next = a
            .text(div(), &types.meta)
            .truncate()
            .text_color(text.tertiary.0)
            .child(self.stands.next.clone());
        let word = a
            .text(div(), &types.meta)
            .max_w_full()
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .text_color(self.stands.tone.color(cx))
            .child(self.stands.word.clone());
        let aside = a
            .text(div(), &types.meta)
            .max_w_full()
            .truncate()
            .text_color(text.tertiary.0)
            .child(self.stands.aside.clone());
        div()
            .h(px(ROW))
            .px(px(ROW_PAD))
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .child(sign(r, cx))
            .child(
                div()
                    .w(relative(NAME))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(name)
                    .child(next),
            )
            .child(
                track(r.id, &self.nodes, self.barrier, cx)
                    .flex_1()
                    .min_w_0(),
            )
            .child(
                div()
                    .w(px(STANDS))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(3.))
                    .child(word)
                    .child(aside),
            )
            .into_any_element()
    }
}

impl Tone {
    fn color(self, cx: &App) -> Hsla {
        let a = appearance::get(cx);
        match self {
            Tone::Plain => a.base.text.primary.0,
            Tone::Quiet => a.base.text.tertiary.0,
            Tone::Good => a.base.status.ok.color.0,
            Tone::Owed => a.base.status.owed.color.0,
            Tone::Bad => a.base.status.danger.color.0,
        }
    }
}

impl Row for Gone {
    type Id = u32;

    fn id(&self) -> u32 {
        self.0.id
    }

    fn render(&self, _: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        let a = appearance::get(cx);
        let types = &a.base.text_style;
        let text = &a.base.text;
        let r = &self.0;
        let tone = match r.dropped {
            Some(_) => Tone::Bad,
            None => Tone::Good,
        };
        let meta = |color: Hsla| a.text(div(), &types.meta).text_color(color);
        div()
            .h(px(PAST_ROW))
            .px(px(ROW_PAD))
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .child(sign(r, cx))
            .child(a.text(div(), &types.body).flex_shrink_0().child(r.label()))
            .child(
                meta(text.secondary.0)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(r.what.clone()),
            )
            .child(
                meta(tone.color(cx))
                    .flex_shrink_0()
                    .max_w(relative(0.3))
                    .truncate()
                    .child(ended(r)),
            )
            .child(
                a.text(div(), &types.mono_meta)
                    .flex_shrink_0()
                    .text_color(text.tertiary.0)
                    .child(r.ended.map(clock).unwrap_or_default()),
            )
            .into_any_element()
    }
}

// ===== private =====

fn load(host: &Host, ws: &str) -> Loaded {
    let read = || -> anyhow::Result<Loaded> {
        let (steps, live) = api::track(host, ws)?;
        Ok(Loaded {
            releases: api::list(host, ws)?,
            history: api::history(host, ws)?,
            loose: api::loose(host, ws)?,
            live: steps.iter().position(|s| *s == live),
            steps,
            shut: api::shut(host, ws)?,
            error: None,
        })
    };
    read().unwrap_or_else(|e| Loaded {
        error: Some(format!("{e:#}")),
        ..Loaded::default()
    })
}

fn stands(
    r: &Release,
    shut: Option<&(String, i64)>,
    steps: &[String],
    live: Option<usize>,
    now: i64,
) -> Stands {
    let good = r.watch.checks.iter().filter(|c| c.ok).count();
    let seen = format!("{good} of {} checks good", r.watch.times().len());
    match r.stage() {
        Stage::Bad => {
            let last = r.watch.checks.last();
            Stands {
                word: "Bad check".into(),
                aside: since(last.map(|c| c.at)),
                next: last.map(|c| c.note.clone()).unwrap_or_default(),
                tone: Tone::Bad,
            }
        }
        Stage::Monitoring => {
            let left = r.watch.until().unwrap_or(now) - now;
            Stands {
                word: match left > 0 {
                    true => format!("{} left", api::span(left)),
                    false => "Last check".into(),
                },
                aside: match r.watch.next(now) {
                    Some(at) => format!("next check {}", soon(at, now)),
                    None => "asked its agent".into(),
                },
                next: format!("monitoring · {seen}"),
                tone: Tone::Good,
            }
        }
        Stage::Step(i) => {
            let step = &r.steps[i];
            let at_gate = live.is_some_and(|l| steps[l] == step.name);
            let (word, tone) = match (step.state, &step.note, shut) {
                (State::Failed, ..) => (format!("{} failed", capital(&step.name)), Tone::Bad),
                (State::Ahead | State::Waiting, _, Some((_, until))) if at_gate => {
                    (format!("At {}", clock(*until)), Tone::Plain)
                }
                (State::Waiting, note, _) => {
                    let note = note.as_deref().unwrap_or("waits for you");
                    (capital(note), Tone::Owed)
                }
                (State::Running, Some(note), _) => (capital(note), Tone::Plain),
                (State::Running, None, _) => {
                    (format!("{} is running", capital(&step.name)), Tone::Plain)
                }
                _ => (format!("Not {} yet", word_for(i, &step.name)), Tone::Quiet),
            };
            // Since this step began, else since the last one was over.
            let begun = step.at.or(r.steps[..i].iter().rev().find_map(|s| s.at));
            let mut next = match step.state {
                State::Failed => step.note.clone().unwrap_or_default(),
                _ => format!("next: {}", step.name),
            };
            if let Some(link) = step.link.as_deref() {
                next.push_str(&format!(" · {}", short(link)));
            }
            Stands {
                word,
                aside: match r.watch.since {
                    Some(_) => format!("live · {seen}"),
                    None => format!("for {}", api::span(now - begun.unwrap_or(r.added))),
                },
                next,
                tone,
            }
        }
    }
}

/// Every step of `r`, with its time and what is known of it.
fn steps(r: &Release, cx: &App) -> Div {
    let a = appearance::get(cx);
    let types = &a.base.text_style;
    let text = &a.base.text;
    let meta = |color: Hsla| a.text(div(), &types.meta).text_color(color);
    let head = meta(text.tertiary.0)
        .truncate()
        .child([vec![r.label()], r.prs.clone()].concat().join(" · "));
    let rows = r.steps.iter().map(|s| {
        let (state, color) = match s.state {
            State::Done => (s.at.map_or("done".into(), fmt::at), text.secondary.0),
            State::Ahead => ("—".into(), text.tertiary.0),
            State::Failed => ("failed".into(), a.base.status.danger.color.0),
            State::Waiting => ("waiting".into(), a.base.status.owed.color.0),
            other => (other.name().to_string(), text.secondary.0),
        };
        let about = [s.link.as_deref().map(short), s.note.as_deref()];
        let about: Vec<&str> = about.into_iter().flatten().collect();
        div()
            .flex()
            .gap(px(12.))
            .child(
                meta(text.primary.0)
                    .w(px(76.))
                    .flex_shrink_0()
                    .child(capital(&s.name)),
            )
            .child(meta(color).w(px(120.)).flex_shrink_0().child(state))
            .child(
                meta(text.secondary.0)
                    .flex_1()
                    .min_w_0()
                    .child(about.join(" · ")),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(head.mb(px(2.)))
        .children(rows)
}

/// What `r` is monitored for, and what each check found.
fn checks(r: &Release, now: i64, cx: &App) -> Div {
    let a = appearance::get(cx);
    let types = &a.base.text_style;
    let text = &a.base.text;
    let meta = |color: Hsla| a.text(div(), &types.meta).text_color(color);
    let w = &r.watch;
    let head = match (r.ended, w.until()) {
        (Some(_), _) => format!("Monitored for {}", api::span(w.length)),
        (None, None) => format!("Monitoring for {} once it is live", api::span(w.length)),
        (None, Some(at)) if at > now => format!("Monitoring until {}", fmt::at(at)),
        (None, Some(_)) => "Monitoring is over after one more good check".into(),
    };
    let rows = w.checks.iter().map(|c| {
        let (icon, color) = match c.ok {
            true => (IconName::Check, a.base.status.ok.color.0),
            false => (IconName::X, a.base.status.danger.color.0),
        };
        div()
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .flex_shrink_0()
                    .pt(px(2.))
                    .child(Icon::new(icon).size(px(13.)).text_color(color)),
            )
            .child(meta(text.tertiary.0).flex_shrink_0().child(fmt::at(c.at)))
            .child(
                meta(text.primary.0)
                    .flex_1()
                    .min_w_0()
                    .child(c.note.clone()),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(meta(text.tertiary.0).mb(px(2.)).child(head))
        .child(meta(text.secondary.0).child(format!("Looks at {}", w.look)))
        .children(rows)
        .children(
            r.dropped
                .clone()
                .map(|why| meta(a.base.status.danger.color.0).child(format!("Taken off: {why}"))),
        )
}

/// A PR that is on no release.
fn loose(l: &Loose, cx: &App) -> AnyElement {
    let a = appearance::get(cx);
    let types = &a.base.text_style;
    let text = &a.base.text;
    let meta = |color: Hsla| a.text(div(), &types.meta).text_color(color);
    div()
        .h(px(LOOSE_ROW))
        .px(px(ROW_PAD))
        .flex()
        .items_center()
        .gap(px(ROW_GAP))
        .child(
            div()
                .w(px(SIGN))
                .flex_shrink_0()
                .child(blip(&l.unit, SIGN, cx)),
        )
        .child(
            a.text(div(), &types.body)
                .min_w_0()
                .truncate()
                .child(l.title.clone()),
        )
        .child(
            meta(text.tertiary.0)
                .flex_1()
                .min_w_0()
                .truncate()
                .child(l.pr.clone()),
        )
        .child(meta(text.tertiary.0).flex_shrink_0().child(match l.merged {
            Some(_) => format!("merged {}", since(l.merged)),
            None => "open".into(),
        }))
        .into_any_element()
}

/// The sign of whoever tracks `r`.
fn sign(r: &Release, cx: &App) -> Div {
    let slug = r.unit.as_deref().unwrap_or(control::NAME);
    div()
        .w(px(SIGN))
        .flex_shrink_0()
        .child(blip(slug, SIGN, cx))
}

/// How one that left the train came off it.
fn ended(r: &Release) -> String {
    match &r.dropped {
        Some(why) => why.clone(),
        None => format!(
            "{} checks good",
            r.watch.checks.iter().filter(|c| c.ok).count()
        ),
    }
}

/// What the step at `i` has not been yet: `merged`, and `at prod`.
fn word_for(i: usize, name: &str) -> String {
    match i == 0 || name.ends_with("ed") {
        true => name.to_string(),
        false => format!("at {name}"),
    }
}

/// A link without what every link has.
fn short(link: &str) -> &str {
    link.trim_start_matches("https://")
        .trim_start_matches("github.com/")
}

fn capital(s: &str) -> String {
    let mut chars = s.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

fn since(at: Option<i64>) -> String {
    match at.map(fmt::ago).as_deref() {
        None => String::new(),
        Some("now") => "just now".into(),
        Some(ago) => format!("{ago} ago"),
    }
}

fn clock(ms: i64) -> String {
    let (.., h, m) = time::civil_local(ms);
    format!("{h:02}:{m:02}")
}

/// `15:30`, or `Sun 15:30` on another day.
fn soon(ms: i64, now: i64) -> String {
    let same = time::day_start_local(ms) == time::day_start_local(now);
    let date = fmt::at(ms);
    match date.split_once(' ') {
        Some((weekday, _)) if !same => format!("{weekday} {}", clock(ms)),
        _ => clock(ms),
    }
}

fn day(ms: i64, now: i64) -> String {
    let start = time::day_start_local;
    match (start(now) - start(ms)) / DAY {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => fmt::at(ms).split(',').next().unwrap_or_default().into(),
    }
}

/// Keeps [`Counts`] for the sidebar, in every workspace.
fn watch_counts(cx: &mut App) {
    cx.set_global(Counts::default());
    let host = ctx::host(cx);
    let rx = host.subscribe();
    cx.spawn(async move |cx| {
        let all = host.workspaces().into_iter().map(|w| w.name).collect();
        recount(&host, all, cx).await;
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
                let all = api::list(&h, &name).unwrap_or_default();
                let bad = all.iter().filter(|r| r.stage() == Stage::Bad).count();
                (all.iter().filter(|r| r.waits()).count(), bad)
            })
            .await;
        cx.update(|cx| {
            if cx.global_mut::<Counts>().0.insert(ws, counts) != Some(counts) {
                uplink_ui::refresh_pages(cx);
            }
        });
    }
}
