//! An agent's session as a stream or as its terminal, ⌘T between them. Both
//! stay attached, so flipping is instant and loses nothing.

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, Subscription, Window, actions, div,
    prelude::*,
};
use uplink_api::Attach;

use super::{Flip, Stream};
use crate::ctx;
use crate::terminal::Terminal;

actions!(stream, [FlipView, Allow, Deny]);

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
    let mut keys = vec![KeyBinding::new("cmd-t", FlipView, Some("AgentPane"))];
    // Also over the composer's own.
    for place in ["AgentPane", "AgentPane > Input"] {
        keys.push(KeyBinding::new("cmd-enter", Allow, Some(place)));
        keys.push(KeyBinding::new("cmd-.", Deny, Some(place)));
    }
    keys
}

impl AgentPane {
    /// Attaches to the session; opens on the stream unless `[agent] stream`
    /// is off.
    pub fn spawn(
        title: &str,
        attach: Attach,
        window: &mut Window,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let terminal = Terminal::spawn(title, &attach.argv, &attach.env, None, cx)?;
        let on = ctx::host(cx).config().agent.stream;
        Ok(cx.new(|cx| {
            let stream = attach
                .transcript
                .clone()
                .filter(|_| on)
                .map(|locate| cx.new(|cx| Stream::new(&attach, locate, window, cx)));
            let flip = stream.as_ref().map(|s| {
                cx.subscribe_in(s, window, |this: &mut Self, _, _: &Flip, window, cx| {
                    this.flip(window, cx)
                })
            });
            let view = match &stream {
                Some(_) => View::Stream,
                None => View::Terminal,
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

    /// Whether the stream is showing, or None when there is no stream.
    pub fn on_stream(&self) -> Option<bool> {
        self.stream.as_ref().map(|_| self.view == View::Stream)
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
        let body = match (&self.view, &self.stream) {
            (View::Stream, Some(s)) => s.clone().into_any_element(),
            _ => self.terminal.clone().into_any_element(),
        };
        div()
            .key_context("AgentPane")
            .size_full()
            .on_action(cx.listener(|this, _: &FlipView, window, cx| this.flip(window, cx)))
            .child(body)
    }
}
