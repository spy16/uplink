//! An agent's session as a stream or as its terminal, ⌘T between them. Both
//! stay attached, so flipping is instant and loses nothing.

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, Subscription, Window, actions, div,
    prelude::*, px,
};
use uplink_api::Attach;

use super::{Flip, Stream};
use crate::appearance;
use crate::terminal::Terminal;
use crate::{ctx, widgets};

actions!(stream, [FlipView]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Stream,
    Terminal,
}

pub struct AgentPane {
    terminal: Entity<Terminal>,
    /// None when the agent's transcript does not read as a stream.
    stream: Option<Entity<Stream>>,
    view: View,
    _flip: Option<Subscription>,
}

pub fn bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("cmd-t", FlipView, Some("AgentPane"))]
}

impl AgentPane {
    /// Attaches to the session; opens on the stream unless `[agent] view`
    /// says terminal.
    pub fn spawn(
        title: &str,
        attach: Attach,
        window: &mut Window,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let terminal = Terminal::spawn(title, &attach.argv, &attach.env, None, cx)?;
        let terminal_first = ctx::host(cx).config().agent.view == "terminal";
        Ok(cx.new(|cx| {
            let stream = attach
                .transcript
                .clone()
                .map(|locate| cx.new(|cx| Stream::new(&attach, locate, window, cx)));
            let flip = stream.as_ref().map(|s| {
                cx.subscribe_in(s, window, |this: &mut Self, _, _: &Flip, window, cx| {
                    this.flip(window, cx)
                })
            });
            let view = match &stream {
                Some(_) if !terminal_first => View::Stream,
                _ => View::Terminal,
            };
            Self {
                terminal,
                stream,
                view,
                _flip: flip,
            }
        }))
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        match (&self.view, &self.stream) {
            (View::Stream, Some(s)) => s.read(cx).focus_handle(cx),
            _ => self.terminal.read(cx).focus_handle(),
        }
    }

    pub fn flip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stream.is_none() {
            return;
        }
        self.view = match self.view {
            View::Stream => View::Terminal,
            View::Terminal => View::Stream,
        };
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    /// Whether Claude is on a permission dialog, as the unit's hooks say.
    pub fn set_asking(&mut self, asking: bool, cx: &mut Context<Self>) {
        if let Some(s) = &self.stream {
            s.update(cx, |s, cx| s.set_asking(asking, cx));
        }
    }
}

impl Render for AgentPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let body = match (&self.view, &self.stream) {
            (View::Stream, Some(s)) => s.clone().into_any_element(),
            _ => self.terminal.clone().into_any_element(),
        };
        let segment = |label: &'static str, which: View, cx: &mut Context<Self>| {
            let on = self.view == which;
            div()
                .id(label)
                .px(px(9.))
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(a.frame.radius.chip))
                .cursor_pointer()
                .text_color(if on {
                    a.base.text.primary.0
                } else {
                    a.base.text.tertiary.0
                })
                .when(on, |el| el.bg(a.base.fill.raised.0))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.view != which {
                        this.flip(window, cx);
                    }
                }))
                .child(label)
        };
        let toggle = self.stream.is_some().then(|| {
            a.text(div(), &a.base.text_style.meta)
                .absolute()
                .top(px(8.))
                .right(px(12.))
                .p(px(3.))
                .flex()
                .items_center()
                .gap(px(2.))
                .rounded(px(a.frame.radius.button))
                .border_1()
                .border_color(a.frame.panel.hairline.0)
                .bg(a.surface(appearance::Surface::Card))
                .child(segment("Stream", View::Stream, cx))
                .child(segment("Terminal", View::Terminal, cx))
                .child(div().pl(px(4.)).child(widgets::keycap("⌘T", cx)))
        });
        div()
            .key_context("AgentPane")
            .relative()
            .size_full()
            .on_action(cx.listener(|this, _: &FlipView, window, cx| this.flip(window, cx)))
            .child(body)
            .children(toggle)
    }
}
