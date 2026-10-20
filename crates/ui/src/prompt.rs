//! A one-line question over the window: new unit, defer, add task. Enter
//! answers, Escape leaves.

use std::rc::Rc;

use gpui::{App, Context, Entity, SharedString, Subscription, Window, div, prelude::*, px, rgb};
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::{dismiss, overlay, theme};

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
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(140.))
            .child(
                div()
                    .w(px(520.))
                    .h_auto()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .rounded(px(12.))
                    .bg(rgb(theme::OVERLAY))
                    .border_1()
                    .border_color(rgb(theme::CONTROL_EDGE))
                    .shadow_lg()
                    .child(
                        div()
                            .text_color(rgb(theme::TEXT_STRONG))
                            .child(self.title.clone()),
                    )
                    .child(Input::new(&self.input))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("↵ Done · esc Cancel"),
                    ),
            )
    }
}
