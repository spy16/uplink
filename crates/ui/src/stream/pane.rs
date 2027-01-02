//! An agent's session as a stream or as its terminal, ⌘T between them. Both
//! stay attached, so flipping is instant and loses nothing. A stopped agent's
//! is its stream alone.

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, Subscription, Window, actions, div,
    prelude::*,
};
use uplink_api::Attach;

use super::{Dialog, Flip, Stream, Tell};
use crate::ctx;
use crate::terminal::Terminal;

actions!(stream, [FlipView, Allow, Deny, PageUp, PageDown, Latest]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Stream,
    Terminal,
}

pub struct AgentPane {
    /// None while the agent is stopped.
    terminal: Option<Entity<Terminal>>,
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
        keys.push(KeyBinding::new("pageup", PageUp, Some(place)));
        keys.push(KeyBinding::new("pagedown", PageDown, Some(place)));
        keys.push(KeyBinding::new("cmd-down", Latest, Some(place)));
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
        Ok(Self::build(Some(terminal), &attach, None, window, cx))
    }

    /// A stopped agent's conversation, to read and to go on with: `tell`
    /// starts the agent with what you write. None when it does not read as a
    /// stream.
    pub fn stopped(
        attach: &Attach,
        tell: Tell,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let pane = Self::build(None, attach, Some(tell), window, cx);
        pane.read(cx).stream.is_some().then_some(pane)
    }

    fn build(
        terminal: Option<Entity<Terminal>>,
        attach: &Attach,
        tell: Option<Tell>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let on = ctx::host(cx).config().agent.stream;
        cx.new(|cx| {
            let stream = attach
                .transcript
                .clone()
                .filter(|_| on)
                .map(|locate| cx.new(|cx| Stream::new(attach, locate, tell, window, cx)));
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
        })
    }

    /// Whether it is attached to a running session.
    pub fn live(&self, cx: &App) -> bool {
        self.terminal.as_ref().is_some_and(|t| !t.read(cx).exited())
    }

    /// The agent is up again: its terminal attaches, the stream stays as it
    /// is.
    pub fn connect(
        &mut self,
        title: &str,
        attach: &Attach,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.terminal = Some(Terminal::spawn(title, &attach.argv, &attach.env, None, cx)?);
        if let Some(s) = &self.stream {
            s.update(cx, |s, cx| s.set_tell(None, cx));
        }
        cx.notify();
        Ok(())
    }

    /// The agent has stopped: what it said stays, and `tell` starts it.
    pub fn rest(&mut self, tell: Tell, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.stream.clone() else {
            return;
        };
        let held = self.focus_handle(cx).is_focused(window);
        self.terminal = None;
        self.view = View::Stream;
        s.update(cx, |s, cx| s.set_tell(Some(tell), cx));
        if held {
            window.focus(&self.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Nothing is read while it is out of sight.
    pub fn shown(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(s) = &self.stream {
            s.update(cx, |s, _| s.shown(on));
        }
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        match (&self.view, &self.stream, &self.terminal) {
            (View::Terminal, _, Some(t)) | (_, None, Some(t)) => t.read(cx).focus_handle(),
            (_, Some(s), _) => s.read(cx).focus_handle(cx),
            (_, None, None) => cx.focus_handle(),
        }
    }

    pub fn flip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stream.is_none() || self.terminal.is_none() {
            return;
        }
        self.view = match self.view {
            View::Stream => View::Terminal,
            View::Terminal => View::Stream,
        };
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    /// Whether the stream is showing, or None when there is only one of the
    /// two.
    pub fn on_stream(&self) -> Option<bool> {
        (self.stream.is_some() && self.terminal.is_some()).then_some(self.view == View::Stream)
    }

    /// Whether Claude is on a dialog, as the unit says.
    pub fn set_dialog(&mut self, dialog: Option<Dialog>, cx: &mut Context<Self>) {
        if let Some(s) = &self.stream {
            s.update(cx, |s, cx| s.set_dialog(dialog, cx));
        }
    }
}

impl Render for AgentPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match (&self.view, &self.stream, &self.terminal) {
            (View::Terminal, _, Some(t)) | (_, None, Some(t)) => t.clone().into_any_element(),
            (_, s, _) => div().size_full().children(s.clone()).into_any_element(),
        };
        div()
            .key_context("AgentPane")
            .size_full()
            .on_action(cx.listener(|this, _: &FlipView, window, cx| this.flip(window, cx)))
            .child(body)
    }
}
