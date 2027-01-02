//! One release as a line from stop to stop, the last its monitoring.

use gpui::{AnyElement, App, Div, Hsla, div, pattern_slash, prelude::*, px, relative};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_ui::appearance::{self, Surface};
use uplink_ui::widgets;

use crate::api::{Release, Stage, State};

const NODE: f32 = 18.;
const HALO: f32 = 28.;
const LINE: f32 = 3.;
const BARRIER: f32 = 7.;

/// How a release stands to one stop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Node {
    At(State),
    /// The next stop, which nobody reported yet.
    Next,
    /// Live, this part of the monitoring behind it.
    Watched(f32),
    Bad,
}

impl Node {
    /// Whether the release came as far as here.
    fn reached(self) -> bool {
        !matches!(self, Node::At(State::Ahead) | Node::Next)
    }
}

/// The stops of `r`, one for each of `steps` and the monitoring.
pub fn nodes(r: &Release, steps: &[String], now: i64) -> Vec<Node> {
    let next = match r.stage() {
        Stage::Step(i) => Some(r.steps[i].name.as_str()),
        _ => None,
    };
    let mut nodes: Vec<Node> = steps
        .iter()
        .map(|name| match r.step(name).map(|s| s.state) {
            Some(State::Ahead) if next == Some(name) => Node::Next,
            Some(state) => Node::At(state),
            None => Node::At(State::Skipped),
        })
        .collect();
    nodes.push(match r.watch.since {
        _ if r.watch.bad() => Node::Bad,
        Some(since) => {
            let part = (now - since) as f32 / r.watch.length.max(1) as f32;
            Node::Watched(part.clamp(0., 1.))
        }
        None => Node::At(State::Ahead),
    });
    nodes
}

/// The names over the stops.
pub fn heads(steps: &[String], cx: &App) -> Div {
    let a = appearance::get(cx);
    let names = steps.iter().map(String::as_str).chain(["monitoring"]);
    a.text(div(), &a.base.text_style.meta)
        .text_color(a.base.text.tertiary.0)
        .flex()
        .children(names.map(|name| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_center()
                .child(div().truncate().child(super::capital(name)))
        }))
}

/// `barrier` is the stop that nothing is to pass to now.
pub fn track(id: u32, nodes: &[Node], barrier: Option<usize>, cx: &App) -> Div {
    let a = appearance::get(cx);
    let passed = a.accent.accent;
    let ahead = a.base.progress_pips.empty.0;
    let half = |on: bool| {
        div()
            .absolute()
            .top(relative(0.5))
            .mt(px(-LINE / 2.))
            .h(px(LINE))
            .w(relative(0.5))
            .bg(if on { passed } else { ahead })
    };
    div()
        .h_full()
        .flex()
        .children(nodes.iter().enumerate().map(|(i, n)| {
            let onward = nodes.get(i + 1);
            div()
                .relative()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .when(i > 0, |el| el.child(half(n.reached()).left_0()))
                .children(onward.map(|n| half(n.reached()).right_0()))
                .when(barrier == Some(i), |el| {
                    let red = a.base.status.danger.color.0;
                    el.child(
                        div()
                            .absolute()
                            // Over the gap between two rows.
                            .top(px(-3.))
                            .bottom(px(-3.))
                            .left(px(-BARRIER / 2.))
                            .w(px(BARRIER))
                            .bg(a.surface(Surface::Card))
                            .child(div().size_full().bg(pattern_slash(red, 2., 4.))),
                    )
                })
                .child(node((id as usize) * 100 + i, *n, cx))
        }))
}

fn node(id: usize, n: Node, cx: &App) -> AnyElement {
    let a = appearance::get(cx);
    let card = a.surface(Surface::Card);
    let status = &a.base.status;
    let full = |icon: IconName, color: Hsla| {
        round(NODE)
            .bg(color)
            .child(Icon::new(icon).size(px(NODE - 6.)).text_color(a.accent.ink))
    };
    let ring = |color: Hsla| round(NODE).bg(card).border_2().border_color(color);
    match n {
        Node::At(State::Done) => full(IconName::Check, a.accent.accent),
        Node::At(State::Failed) | Node::Bad => full(IconName::X, status.danger.color.0),
        Node::At(State::Running) => {
            round(NODE)
                .bg(card)
                .child(widgets::spinner(("runs", id), a.accent.accent, NODE, cx))
        }
        Node::At(State::Waiting) => round(HALO).bg(card).child(
            round(HALO)
                .bg(status.owed.color.0.alpha(0.18))
                .child(ring(status.owed.color.0)),
        ),
        Node::Next => ring(a.accent.accent),
        Node::At(State::Ahead) => ring(a.base.text.chrome.alpha(0.24)),
        // The line goes on through a stop it does not have.
        Node::At(State::Skipped) => div(),
        Node::Watched(part) => round(NODE + 4.).bg(card).child(widgets::ring(
            part,
            NODE + 2.,
            3.,
            status.ok.color.0,
            cx,
        )),
    }
    .relative()
    .into_any_element()
}

fn round(size: f32) -> Div {
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
}
