//! What a plugin's UI gives the shell. The core (units and their agents)
//! contributes through the same interface.

use std::rc::Rc;

use gpui::{AnyElement, App, Hsla, KeyBinding, SharedString, Window};
use uplink_api::Lane;

use crate::AnyScreen;

/// A place in the app: a plugin, and a path that plugin understands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub plugin: &'static str,
    pub path: SharedString,
}

/// A sidebar entry.
#[derive(Clone)]
pub struct Page {
    pub route: Route,
    /// An emoji that starts it is drawn in the icon's place.
    pub title: SharedString,
    pub icon: gpui_kit::assets::IconName,
    /// Listed under Pinned rather than with the screens.
    pub pinned: bool,
    /// How many items there wait on you.
    pub badge: Option<usize>,
    /// Whether its agent is running, for a page that is one.
    pub live: Option<bool>,
    /// Something there is stuck until you act: its badge turns red.
    pub alert: bool,
}

/// Work under way or waiting on you, at the right of the status bar.
#[derive(Clone)]
pub struct Status {
    pub text: SharedString,
    pub color: Hsla,
    /// Under way: a spinner leads it, else a dot.
    pub working: bool,
    /// Where a click goes.
    pub route: Route,
}

/// What a command does when chosen.
pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// A palette entry. `run` does it.
#[derive(Clone)]
pub struct Command {
    pub group: SharedString,
    pub title: SharedString,
    pub key: Option<SharedString>,
    pub icon: Option<gpui_kit::assets::IconName>,
    /// Where an opened item sits on the board.
    pub lane: Option<Lane>,
    /// Said at the right when there is no key or lane: `in 2d`, `merged`.
    pub aside: Option<SharedString>,
    pub run: Run,
}

/// A key and what it does, for the footer.
#[derive(Debug, Clone)]
pub struct Hint {
    pub key: &'static str,
    pub label: SharedString,
}

pub trait UiPlugin: 'static {
    fn id(&self) -> &'static str;

    fn pages(&self, _cx: &App) -> Vec<Page> {
        Vec::new()
    }

    /// What it shows in the status bar, on every screen.
    fn status(&self, _cx: &App) -> Vec<Status> {
        Vec::new()
    }

    /// Its slot `name`, which a bar shows as `<id>.<name>`; None for a name
    /// it does not have.
    fn slot(&self, _name: &str, _cx: &App) -> Option<AnyElement> {
        None
    }

    /// The screen for one of its routes.
    fn open(&self, route: &Route, window: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>>;

    /// Palette entries available on any screen.
    fn commands(&self, _cx: &App) -> Vec<Command> {
        Vec::new()
    }

    /// What the palette offers for `text` when no command matches it.
    fn fallback(&self, _text: &str, _cx: &App) -> Vec<Command> {
        Vec::new()
    }

    /// The palette's items once its text starts with `prefix`: `>` units,
    /// `#` deferred units, `?` notes. Filtered by title.
    fn search(&self, _prefix: char, _cx: &App) -> Vec<Command> {
        Vec::new()
    }

    /// Installed once at start.
    fn bindings(&self) -> Vec<KeyBinding> {
        Vec::new()
    }

    /// Run once at start: app-wide action handlers and the like.
    fn install(&self, _cx: &mut App) {}
}

impl Route {
    pub fn new(plugin: &'static str, path: impl Into<SharedString>) -> Self {
        Self {
            plugin,
            path: path.into(),
        }
    }
}

impl Hint {
    pub fn new(key: &'static str, label: impl Into<SharedString>) -> Self {
        Self {
            key,
            label: label.into(),
        }
    }
}

impl Command {
    pub fn new(
        group: impl Into<SharedString>,
        title: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            group: group.into(),
            title: title.into(),
            key: None,
            icon: None,
            lane: None,
            aside: None,
            run: Rc::new(run),
        }
    }

    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<gpui_kit::assets::IconName>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn lane(mut self, lane: Lane) -> Self {
        self.lane = Some(lane);
        self
    }

    pub fn aside(mut self, aside: impl Into<SharedString>) -> Self {
        self.aside = Some(aside.into());
        self
    }
}
