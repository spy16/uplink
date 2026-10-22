//! What needs you, lane by lane.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable,
    FontWeight, Hsla, SharedString, Task, Window, canvas, div, fill, linear_color_stop,
    linear_gradient, point, prelude::*, px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_api::{Kind, Lane, Row as ApiRow, Target};

use super::{AddTask, Close, Defer, Open, Start, Surface, commands, unit_route};
use crate::appearance::{self, Density};
use crate::list::{List, Row, Section};
use crate::{Hint, Route, Screen, Span, ctx, fmt, navigate, widgets};

/// Above and below a card's lines.
const CARD_PADDING_Y: f32 = 12.;
const DAY_MS: i64 = 86_400_000;
/// The most characters of a title a section header quotes.
const SHORT_TITLE: usize = 36;
/// One pass of the light along a working card's top border.
const SWEEP: Duration = Duration::from_millis(3000);
/// How much of the top border the light's tail covers.
const TRAIL: f32 = 0.35;

pub struct BoardScreen {
    list: Entity<List<BoardRow>>,
    targets: HashMap<String, Target>,
    counts: [usize; 3],
    _events: Task<()>,
}

struct BoardRow(ApiRow);

impl BoardScreen {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cards = appearance::get(cx).density == Density::Comfortable;
        let list = cx.new(|cx| List::new(cx).cards(cards));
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
            .map(|s| {
                let deferred = s.lane == Lane::Deferred;
                Section {
                    title: s.lane.title().into(),
                    color: Some(lane_color(s.lane, cx)),
                    aside: deferred.then(|| coming_back(&s.rows).into()),
                    foldable: deferred,
                    rows: s.rows.into_iter().map(BoardRow).collect(),
                }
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

/// How many deferred units come back within a day, and which is next.
fn coming_back(rows: &[ApiRow]) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let soon = rows
        .iter()
        .filter(|r| r.since.is_some_and(|t| t - now < DAY_MS))
        .count();
    let next = rows
        .iter()
        .filter_map(|r| Some((r.since?, r)))
        .min_by_key(|(t, _)| *t);
    let mut parts = Vec::new();
    if soon > 0 {
        parts.push(format!("{soon} back within a day"));
    }
    match next {
        Some((t, r)) => parts.push(format!("next: {} {}", short(&r.title), fmt::ago(t))),
        None => parts.push("none dated".to_string()),
    }
    parts.join(" · ")
}

/// A title cut to fit a header.
fn short(title: &str) -> String {
    match title.char_indices().nth(SHORT_TITLE) {
        Some((at, _)) => format!("{}…", title[..at].trim_end()),
        None => title.to_string(),
    }
}

fn lane_color(lane: Lane, cx: &App) -> Hsla {
    appearance::get(cx).lane(lane)
}

impl Screen for BoardScreen {
    fn title(&self, _: &App) -> SharedString {
        "Board".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        let [on_you, working, owed] = self.counts;
        vec![
            Span::dot(lane_color(Lane::YourTurn, cx), format!("{on_you} on you")),
            Span::dot(lane_color(Lane::Working, cx), format!("{working} working")),
            Span::dot(lane_color(Lane::Owed, cx), format!("{owed} owed")),
        ]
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

    fn render(&self, selected: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        let a = appearance::get(cx);
        let r = &self.0;
        let types = &a.base.text_style;
        let text = &a.base.text;
        let title = a
            .text(div(), &types.row_title)
            .min_w_0()
            .text_color(if r.lane == Lane::Deferred {
                text.primary.alpha(0.74)
            } else {
                text.primary.0
            })
            .truncate()
            .child(r.title.clone());
        let context = a
            .text(div(), &types.meta)
            .min_w_0()
            .text_color(if r.asking {
                a.base.status.warn.color.0
            } else {
                text.secondary.0
            })
            .truncate()
            .child(r.context.clone());
        let age = a
            .text(div(), &types.mono_meta)
            .w(px(70.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .text_color(text.tertiary.0)
            .when(selected, |el| el.child(enter_keycap(cx)))
            .children(r.since.map(fmt::ago));
        let progress = div()
            .w(px(84.))
            .flex_shrink_0()
            .children(r.progress.map(|(d, t)| progress(d, t, cx)));
        let sweep = (r.lane == Lane::Working).then(|| sweep(r, cx));
        if a.density == Density::Compact {
            let m = a.base.rows.board_compact;
            return div()
                .relative()
                .children(sweep)
                .h(px(m.height))
                .py(px(m.padding_y))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(tile(r, m.tile, selected, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .when(r.live, |el| el.child(widgets::live_dot(live_id(r), cx)))
                        .child(title.text_size(px(13.5)).max_w(relative(0.64)))
                        .child(context),
                )
                .child(div().w(px(160.)).child(who(&r.who, cx)))
                .child(progress)
                .child(age)
                .into_any_element();
        }
        let m = a.base.rows.board_comfortable;
        div()
            .relative()
            .children(sweep)
            .py(px(CARD_PADDING_Y))
            .px(px(14.))
            .flex()
            .items_start()
            .gap(px(12.))
            .child(tile(r, m.tile, selected, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .h(px(m.tile))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .when(r.live, |el| el.child(widgets::live_dot(live_id(r), cx)))
                            .child(title.text_size(px(15.5)).flex_1())
                            .child(who(&r.who, cx))
                            .child(progress)
                            .child(age),
                    )
                    .child(context.text_size(px(13.5)))
                    .children(r.detail.clone().map(|d| {
                        a.text(div(), &types.meta)
                            .min_w_0()
                            .truncate()
                            .text_color(text.tertiary.0)
                            .child(d)
                    })),
            )
            .into_any_element()
    }
}

fn live_id(r: &ApiRow) -> SharedString {
    format!("live-{}", r.id).into()
}

/// A light running along the card's top border while its agent works. It
/// sits over the list's 1px card border, between the rounded corners.
fn sweep(r: &ApiRow, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let inset = a.frame.radius.button.max(6.) - 1.;
    let color = a.base.status.working.color.0;
    div()
        .absolute()
        .top(px(-1.))
        .left(px(inset))
        .right(px(inset))
        .h(px(1.))
        .with_animation(
            SharedString::from(format!("sweep-{}", r.id)),
            Animation::new(SWEEP).repeat(),
            move |el, t| {
                el.child(
                    canvas(
                        |_, _, _| {},
                        move |b, _, window, _| paint_sweep(b, t, color, window),
                    )
                    .size_full(),
                )
            },
        )
}

/// The lit stretch at `t` of a pass: it enters at the left and leaves at the
/// right, fading to nothing behind its head.
fn paint_sweep(b: Bounds<gpui::Pixels>, t: f32, color: Hsla, window: &mut Window) {
    let len = b.size.width / px(1.);
    let trail = TRAIL * len;
    let head = t * (len + trail);
    let (from, to) = ((head - trail).max(0.), head.min(len));
    if to <= from {
        return;
    }
    let lit = |x: f32| (x - head + trail) / trail;
    window.paint_quad(fill(
        Bounds::from_corners(
            b.origin + point(px(from), px(0.)),
            b.origin + point(px(to), b.size.height),
        ),
        linear_gradient(
            90.,
            linear_color_stop(color.alpha(lit(from)), 0.),
            linear_color_stop(color.alpha(lit(to)), 1.),
        ),
    ));
}

/// The kind of row, as a tinted icon on a small tile.
fn tile(r: &ApiRow, size: f32, selected: bool, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let s = &a.base.status;
    let (icon, color) = match (r.lane, r.kind) {
        (Lane::Working, _) => (IconName::LoaderCircle, s.working.color.0),
        (Lane::Owed, _) => (IconName::Clock, s.owed.color.0),
        (Lane::Deferred, _) => (IconName::Moon, s.deferred.color.0),
        (_, Kind::Pr) => (IconName::GitPullRequest, s.warn.color.0),
        (_, Kind::Ready) => (IconName::CircleCheck, s.ok.color.0),
        (_, Kind::Failed) => (IconName::TriangleAlert, s.danger.color.0),
        (_, Kind::Unit) if selected => (IconName::Terminal, a.accent.accent),
        (_, Kind::Unit) => (IconName::Terminal, a.base.text.secondary.0),
    };
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(a.frame.radius.control.max(4.)))
        .bg(a.base.text.chrome.alpha(0.06))
        .child(Icon::new(icon).size(px(a.base.icon.size)).text_color(color))
}

/// An initial in a circle, then the name; yours in the accent.
fn who(name: &str, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let (fill, ink) = match name {
        "you" => (a.accent.accent, a.accent.ink),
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
    a.text(div(), &a.base.text_style.meta)
        .flex()
        .items_center()
        .gap(px(8.))
        .text_color(a.base.text.secondary.0)
        .when(!name.is_empty(), |el| {
            el.child(
                div()
                    .size(px(20.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(fill)
                    .text_color(ink)
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        name.chars()
                            .next()
                            .unwrap_or('?')
                            .to_uppercase()
                            .to_string(),
                    ),
            )
            .child(div().truncate().child(name.to_string()))
        })
}

/// A pip per task, the done ones filled, then `1/3`.
fn progress(done: usize, total: usize, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    let p = &a.base.progress_pips;
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .gap(px(p.gap))
                .children((0..total.min(8)).map(|i| {
                    div()
                        .w(px(p.width))
                        .h(px(p.height))
                        .rounded_full()
                        .bg(if i < done { a.accent.accent } else { p.empty.0 })
                })),
        )
        .child(
            a.text(div(), &a.base.text_style.mono_meta)
                .text_color(a.base.text.tertiary.0)
                .child(format!("{done}/{total}")),
        )
}

/// The ↵ cap a selected row carries.
fn enter_keycap(cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    widgets::keycap("↵", cx)
        .bg(a.accent.accent)
        .border_color(a.accent.accent)
        .text_color(a.accent.ink)
}
