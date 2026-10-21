//! A one-line question over the window: new unit, defer, add task. Enter
//! answers, Escape leaves.

use std::rc::Rc;

use crate::px;
use gpui::{
    App, BoxShadow, Context, Entity, FontWeight, SharedString, Subscription, Window, div, point,
    prelude::*,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::appearance::{self, Surface};
use crate::{dismiss, overlay, widgets};

const WIDTH: f32 = 600.;
/// From the window's top.
const TOP: f32 = 236.;

type Submit = Rc<dyn Fn(String, &mut Window, &mut App)>;

pub struct Prompt {
    title: SharedString,
    input: Entity<InputState>,
    _sub: Subscription,
}

/// Asks `title`; `submit` gets the answer, trimmed, when it is not empty.
pub fn prompt(
    title: impl Into<SharedString>,
    placeholder: impl Into<SharedString>,
    submit: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let submit: Submit = Rc::new(submit);
    let title = title.into();
    let placeholder = placeholder.into();
    let view = cx.new(|cx| {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Prompt, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let answer = this.input.read(cx).value().trim().to_string();
                    dismiss(window, cx);
                    if !answer.is_empty() {
                        submit(answer, window, cx);
                    }
                }
            },
        );
        Prompt {
            title,
            input,
            _sub: sub,
        }
    });
    overlay(view.clone().into(), window, cx);
    let input = view.read(cx).input.clone();
    input.update(cx, |i, cx| i.focus(window, cx));
}

impl Render for Prompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        div()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(TOP))
            .child(
                widgets::panel(Surface::Overlay, cx)
                    .rounded(px(a.frame.radius.overlay))
                    .w(px(WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .pt(px(18.))
                    .px(px(18.))
                    .pb(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(a.frame.radius.button))
                                    .bg(a.accent.soft)
                                    .child(
                                        Icon::new(IconName::SquarePen)
                                            .size(px(a.base.icon.size))
                                            .text_color(a.accent.accent),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.title.clone()),
                            )
                            .child(widgets::keycap("esc", cx)),
                    )
                    .child(
                        div()
                            .h(px(46.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .text_size(px(15.))
                            .rounded(px(a.frame.radius.button))
                            .bg(a.base.surface.terminal.alpha(0.80))
                            .border(px(1.5))
                            .border_color(a.accent.accent)
                            .shadow(vec![BoxShadow {
                                color: a.accent.soft,
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(0.),
                                spread_radius: px(4.),
                                inset: false,
                            }])
                            .child(Input::new(&self.input).appearance(false)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(20.))
                            .child(widgets::hint("↵", "Done", cx))
                            .child(widgets::hint("esc", "Cancel", cx)),
                    ),
            )
    }
}
