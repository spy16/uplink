//! A one-line question over the window: new unit, defer, add task. Enter
//! answers, Escape leaves.

use std::rc::Rc;

use gpui::{
    App, BoxShadow, Context, Entity, FontWeight, SharedString, Subscription, Window, div, point,
    prelude::*, px,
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
/// What the answer so far means, and whether it can be submitted as is.
type Preview = Rc<dyn Fn(&str) -> (String, bool)>;

pub struct Prompt {
    title: SharedString,
    input: Entity<InputState>,
    preview: Option<Preview>,
    said: Option<(SharedString, bool)>,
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
    open(
        title.into(),
        placeholder.into(),
        None,
        Rc::new(submit),
        window,
        cx,
    );
}

/// [`prompt`], with a line under the field saying what `preview` makes of
/// the answer as it is typed.
pub fn prompt_previewed(
    title: impl Into<SharedString>,
    placeholder: impl Into<SharedString>,
    preview: impl Fn(&str) -> (String, bool) + 'static,
    submit: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let preview: Preview = Rc::new(preview);
    open(
        title.into(),
        placeholder.into(),
        Some(preview),
        Rc::new(submit),
        window,
        cx,
    );
}

fn open(
    title: SharedString,
    placeholder: SharedString,
    preview: Option<Preview>,
    submit: Submit,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Prompt, _, event, window, cx| match event {
                InputEvent::Change => {
                    let answer = this.input.read(cx).value().to_string();
                    this.said = this.preview.as_ref().map(|p| said(p, &answer));
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let answer = this.input.read(cx).value().trim().to_string();
                    dismiss(window, cx);
                    if !answer.is_empty() {
                        submit(answer, window, cx);
                    }
                }
                _ => {}
            },
        );
        Prompt {
            title,
            input,
            said: preview.as_ref().map(|p| said(p, "")),
            preview,
            _sub: sub,
        }
    });
    overlay(view.clone().into(), window, cx);
    let input = view.read(cx).input.clone();
    input.update(cx, |i, cx| i.focus(window, cx));
}

fn said(preview: &Preview, answer: &str) -> (SharedString, bool) {
    let (text, ok) = preview(answer);
    (text.into(), ok)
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
                    .when_some(self.said.clone(), |el, (text, ok)| {
                        el.child(
                            a.text(div(), &a.base.text_style.meta)
                                .px(px(4.))
                                .text_color(if ok {
                                    a.base.text.secondary.0
                                } else {
                                    a.base.status.warn.color.0
                                })
                                .child(text),
                        )
                    })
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
