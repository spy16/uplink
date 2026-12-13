//! A screen is what fills the content area: a GPUI view the shell can ask
//! for its title, its keys and its palette entries.

use gpui::{AnyElement, AnyView, App, Entity, Focusable, Hsla, Render, SharedString, Window};

use crate::{Command, Hint};

pub trait Screen: Render + Focusable {
    fn title(&self, cx: &App) -> SharedString;

    fn subtitle(&self, _cx: &App) -> Vec<Span> {
        Vec::new()
    }

    /// The screen is an agent that is running; a live dot leads its title.
    fn live(&self, _cx: &App) -> bool {
        false
    }

    /// The colour of the dot that leads its title, over the live dot's.
    fn dot(&self, _cx: &App) -> Option<Hsla> {
        None
    }

    /// Where it stands, at the toolbar's right.
    fn status(&self, _cx: &App) -> Option<AnyElement> {
        None
    }

    fn hints(&self) -> Vec<Hint> {
        Vec::new()
    }

    /// Palette entries that only make sense on this screen; listed first.
    fn commands(&self, _cx: &App) -> Vec<Command> {
        Vec::new()
    }

    /// The unit this screen is about, whose links the palette's `@` lists.
    fn unit(&self, _cx: &App) -> Option<String> {
        None
    }
}

/// A piece of a toolbar subtitle: words, an id in mono, or a count after a
/// status dot.
#[derive(Debug, Clone)]
pub struct Span {
    pub text: SharedString,
    pub mono: bool,
    pub dot: Option<Hsla>,
}

impl Span {
    pub fn text(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            mono: false,
            dot: None,
        }
    }

    pub fn mono(text: impl Into<SharedString>) -> Self {
        Self {
            mono: true,
            ..Self::text(text)
        }
    }

    pub fn dot(color: impl Into<Hsla>, text: impl Into<SharedString>) -> Self {
        Self {
            dot: Some(color.into()),
            ..Self::text(text)
        }
    }
}

/// A screen of any type, as the shell holds it.
pub trait AnyScreen {
    fn view(&self) -> AnyView;
    fn title(&self, cx: &App) -> SharedString;
    fn subtitle(&self, cx: &App) -> Vec<Span>;
    fn live(&self, cx: &App) -> bool;
    fn dot(&self, cx: &App) -> Option<Hsla>;
    fn status(&self, cx: &App) -> Option<AnyElement>;
    fn hints(&self, cx: &App) -> Vec<Hint>;
    fn commands(&self, cx: &App) -> Vec<Command>;
    fn unit(&self, cx: &App) -> Option<String>;
    fn focus(&self, window: &mut Window, cx: &mut App);
}

impl<T: Screen> AnyScreen for Entity<T> {
    fn view(&self) -> AnyView {
        self.clone().into()
    }

    fn title(&self, cx: &App) -> SharedString {
        self.read(cx).title(cx)
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        self.read(cx).subtitle(cx)
    }

    fn live(&self, cx: &App) -> bool {
        self.read(cx).live(cx)
    }

    fn dot(&self, cx: &App) -> Option<Hsla> {
        self.read(cx).dot(cx)
    }

    fn status(&self, cx: &App) -> Option<AnyElement> {
        self.read(cx).status(cx)
    }

    fn hints(&self, cx: &App) -> Vec<Hint> {
        self.read(cx).hints()
    }

    fn commands(&self, cx: &App) -> Vec<Command> {
        self.read(cx).commands(cx)
    }

    fn unit(&self, cx: &App) -> Option<String> {
        self.read(cx).unit(cx)
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }
}
