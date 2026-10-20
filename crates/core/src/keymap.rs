//! What the keys do, and where.
//!
//! One registry of named actions, one table binding chords to them. The
//! palette lists the same actions the keyboard fires, so a verb cannot exist
//! in one and not the other.
//!
//! A chord resolves against a [`Context`] — the innermost thing focused — and
//! the first binding found walking outwards wins, so `escape` can close the
//! palette without unbinding it on a unit. Config layers over the defaults by
//! the same rule; binding a chord to the empty string removes it.
//!
//! ```toml
//! [keys]                      # everywhere
//! "cmd-k" = "palette.open"
//!
//! [keys.unit]                 # only on a unit page
//! "cmd-]" = "pane.toggle"
//! "cmd-k" = ""                # ...and not here
//! ```
//!
//! Chords are written `cmd-shift-j`: modifiers in the order cmd, ctrl, alt,
//! shift, then one key. That spelling is canonical — it is what `uplink keys`
//! prints and what the UI labels itself with, so a rebind cannot leave a
//! stale hint on screen.

use std::fmt;
use std::str::FromStr;

// ===== constants =====

/// Every action, in the order the palette lists them.
///
/// `name` is the config's vocabulary and is permanent. `contexts` is where the
/// action means anything — a binding outside them is refused at load rather
/// than silently never firing.
pub const ACTIONS: &[Act] = &[
    Act::new(
        "palette.open",
        "Palette",
        "Do something to this unit",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "palette.close",
        "Close palette",
        "Back to where you were",
        &[Context::Palette],
    ),
    Act::new(
        "nav.home",
        "Home",
        "Back to the queue",
        &[Context::Unit, Context::Control, Context::Browse],
    ),
    Act::new(
        "nav.control",
        "Control",
        "The workspace's standing agent",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "nav.next",
        "Next unit",
        "The longest-ignored thing that needs you",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "nav.prev",
        "Previous unit",
        "Back to the unit you were on before",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "pane.toggle",
        "Toggle pane",
        "Swap the terminal and the brief",
        &[Context::Unit],
    ),
    Act::new(
        "pane.terminal",
        "Terminal",
        "Show the agent's session",
        &[Context::Unit],
    ),
    Act::new(
        "pane.details",
        "Details",
        "Show the brief",
        &[Context::Unit],
    ),
    Act::new(
        "unit.add-task",
        "Add task",
        "Add a step to the plan",
        &[Context::Home, Context::Unit],
    ),
    Act::new(
        "unit.tick",
        "Tick",
        "Mark the next step done",
        &[Context::Unit],
    ),
    Act::new(
        "unit.defer",
        "Defer",
        "Put this down until later",
        &[Context::Home, Context::Unit],
    ),
    Act::new(
        "unit.surface",
        "Surface",
        "Bring this back to the board",
        &[Context::Unit],
    ),
    Act::new("unit.close", "Close", "End this unit", &[Context::Unit]),
    Act::new(
        "unit.start",
        "Start",
        "Spawn or resume the agent",
        &[Context::Unit],
    ),
    Act::new("unit.kill", "Kill", "Stop the session", &[Context::Unit]),
    Act::new(
        "unit.new",
        "New unit",
        "Start something",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "app.refresh",
        "Refresh",
        "Ask GitHub about every PR now",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "nav.notes",
        "Notes",
        "Everything the agents have kept",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "nav.schedules",
        "Schedules",
        "Every timer in the workspace",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "nav.closed",
        "Closed units",
        "What ended, and how",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "app.help",
        "Keyboard shortcuts",
        "Every key, where it works",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "nav.reviews",
        "Reviews",
        "The PRs waiting on your review",
        &[
            Context::Home,
            Context::Unit,
            Context::Control,
            Context::Browse,
        ],
    ),
    Act::new(
        "list.toggle",
        "Toggle",
        "Switch a schedule on or off; select a PR",
        &[Context::Browse],
    ),
    Act::new(
        "list.all",
        "Select all",
        "Select every PR shown, or none",
        &[Context::Browse],
    ),
    Act::new(
        "list.search",
        "Search",
        "Into the list's search field",
        &[Context::Browse],
    ),
    Act::new(
        "list.run",
        "Run",
        "Run a schedule now; review the selected PRs",
        &[Context::Browse],
    ),
    Act::new(
        "list.down",
        "Down",
        "Next row",
        &[Context::Home, Context::Browse],
    ),
    Act::new(
        "list.up",
        "Up",
        "Previous row",
        &[Context::Home, Context::Browse],
    ),
    Act::new(
        "list.open",
        "Open",
        "Open the selected row",
        &[Context::Home, Context::Browse],
    ),
];

/// Shipped bindings. A user's config layers over these.
const DEFAULTS: &[(Context, &str, &str)] = &[
    (Context::Any, "cmd-k", "palette.open"),
    (Context::Any, "cmd-n", "unit.new"),
    (Context::Palette, "escape", "palette.close"),
    (Context::Unit, "escape", "nav.home"),
    // ⌘H is macOS's Hide, and escape belongs to the pty while the terminal
    // has focus — this is the one that works from everywhere.
    (Context::Unit, "cmd-shift-h", "nav.home"),
    (Context::Control, "cmd-shift-h", "nav.home"),
    (Context::Any, "cmd-0", "nav.control"),
    (Context::Any, "cmd-shift-r", "app.refresh"),
    (Context::Unit, "cmd-]", "pane.toggle"),
    (Context::Unit, "cmd-1", "pane.terminal"),
    (Context::Unit, "cmd-2", "pane.details"),
    (Context::Any, "cmd-shift-j", "nav.next"),
    (Context::Any, "cmd-shift-k", "nav.prev"),
    // Bare keys are safe on home only: nothing there types, and no pty is
    // underneath waiting for them.
    (Context::Home, "j", "list.down"),
    (Context::Home, "k", "list.up"),
    (Context::Home, "down", "list.down"),
    (Context::Home, "up", "list.up"),
    (Context::Home, "enter", "list.open"),
    (Context::Home, "d", "unit.defer"),
    (Context::Home, "t", "unit.add-task"),
    (Context::Unit, "cmd-d", "unit.defer"),
    (Context::Unit, "cmd-t", "unit.add-task"),
    (Context::Any, "cmd-shift-n", "nav.notes"),
    (Context::Any, "cmd-shift-s", "nav.schedules"),
    (Context::Any, "cmd-/", "app.help"),
    (Context::Home, "shift-?", "app.help"),
    (Context::Browse, "shift-?", "app.help"),
    (Context::Browse, "escape", "nav.home"),
    (Context::Browse, "j", "list.down"),
    (Context::Browse, "k", "list.up"),
    (Context::Browse, "down", "list.down"),
    (Context::Browse, "up", "list.up"),
    (Context::Browse, "enter", "list.open"),
    (Context::Any, "cmd-shift-p", "nav.reviews"),
    (Context::Browse, "space", "list.toggle"),
    (Context::Browse, "a", "list.all"),
    (Context::Browse, "r", "list.run"),
    (Context::Browse, "/", "list.search"),
];

// ===== public types =====

/// Where a chord was pressed. Resolution walks outwards from the innermost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Context {
    /// Everywhere, and the last thing tried.
    Any,
    Home,
    Unit,
    /// Inside a unit, with the pty holding the keyboard.
    Terminal,
    /// Inside a unit, reading the brief.
    Details,
    Palette,
    /// Control's page, its pty holding the keyboard.
    Control,
    /// A page that lists or reads something — notes, schedules, closed units.
    Browse,
}

/// One action the app can perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Act {
    pub name: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    pub contexts: &'static [Context],
}

/// A key with its modifiers, canonical by construction.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Chord {
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Lowercase: a single character, or a name like `escape` / `up` / `f1`.
    pub key: String,
}

/// The effective table: defaults with config layered over them.
#[derive(Debug, Clone, Default)]
pub struct Keymap {
    /// Innermost context first, so resolution is a plain scan.
    bindings: Vec<(Context, Chord, Option<&'static Act>)>,
    /// What the config got wrong, reported rather than obeyed.
    pub refused: Vec<String>,
}

// ===== public API =====

impl Act {
    const fn new(
        name: &'static str,
        title: &'static str,
        hint: &'static str,
        contexts: &'static [Context],
    ) -> Self {
        Act {
            name,
            title,
            hint,
            contexts,
        }
    }

    /// Whether this action means anything anywhere inside `ctx` — so a
    /// binding in `any` is fine for an action that only applies on a unit,
    /// while binding `unit.tick` in `home` is not.
    pub fn applies(&self, ctx: Context) -> bool {
        self.contexts
            .iter()
            .any(|c| ctx.inherits(*c) || c.inherits(ctx))
    }
}

impl Context {
    /// The chain from here outwards, ending at [`Context::Any`].
    pub fn chain(self) -> &'static [Context] {
        match self {
            Context::Any => &[Context::Any],
            Context::Home => &[Context::Home, Context::Any],
            Context::Unit => &[Context::Unit, Context::Any],
            Context::Terminal => &[Context::Terminal, Context::Unit, Context::Any],
            Context::Details => &[Context::Details, Context::Unit, Context::Any],
            Context::Palette => &[Context::Palette, Context::Any],
            Context::Control => &[Context::Control, Context::Any],
            Context::Browse => &[Context::Browse, Context::Any],
        }
    }

    /// Whether `other` is this context or one it sits inside.
    pub fn inherits(self, other: Context) -> bool {
        self.chain().contains(&other)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Context::Any => "any",
            Context::Home => "home",
            Context::Unit => "unit",
            Context::Terminal => "terminal",
            Context::Details => "details",
            Context::Palette => "palette",
            Context::Control => "control",
            Context::Browse => "browse",
        }
    }
}

impl Keymap {
    /// The shipped bindings, with `keys` from config layered over them.
    ///
    /// `keys` is the `[keys]` table: bare chords at the top level bind in
    /// [`Context::Any`], and a sub-table binds in the context it names.
    pub fn load(keys: &toml::Table) -> Self {
        let mut map = Keymap::default();
        for (ctx, chord, action) in DEFAULTS {
            let chord = Chord::from_str(chord).expect("a shipped binding must parse");
            let act = lookup(action).expect("a shipped binding must name an action");
            map.set(*ctx, chord, Some(act));
        }
        map.layer(Context::Any, keys);
        map
    }

    /// What `chord` does in `ctx`, or nothing.
    pub fn resolve(&self, chord: &Chord, ctx: Context) -> Option<&'static Act> {
        for c in ctx.chain() {
            if let Some((_, _, act)) = self
                .bindings
                .iter()
                .find(|(bc, bch, _)| bc == c && bch == chord)
            {
                // An unbind is an entry too, and it stops the walk outwards.
                return *act;
            }
        }
        None
    }

    /// The chord bound to `action` in `ctx`, for labelling a control with the
    /// key that actually fires it.
    pub fn chord_for(&self, action: &str, ctx: Context) -> Option<&Chord> {
        ctx.chain().iter().find_map(|c| {
            self.bindings
                .iter()
                .find(|(bc, _, act)| bc == c && act.is_some_and(|a| a.name == action))
                .map(|(_, chord, _)| chord)
        })
    }

    /// Every binding, innermost context first.
    pub fn bindings(&self) -> impl Iterator<Item = (Context, &Chord, &'static Act)> {
        self.bindings
            .iter()
            .filter_map(|(c, ch, a)| a.map(|a| (*c, ch, a)))
    }

    /// Chords explicitly unbound in a context, which is why an outer binding
    /// stops working there — invisible otherwise, and the only clue.
    pub fn unbinds(&self) -> impl Iterator<Item = (Context, &Chord)> {
        self.bindings
            .iter()
            .filter(|(_, _, a)| a.is_none())
            .map(|(c, ch, _)| (*c, ch))
    }

    /// The chords the terminal hands back rather than sending to the pty:
    /// those bound where the pty holds the keyboard, and carrying cmd.
    ///
    /// Without this the pty swallows them, which is most of the time, so this
    /// is what makes a rebind real rather than only true on the queue. The cmd
    /// requirement is not a shortcut: escape, the arrows and bare letters are
    /// the running program's, and stealing them would break the terminal to
    /// deliver a shortcut.
    pub fn forwarded(&self) -> Vec<Chord> {
        let mut out: Vec<Chord> = self
            .bindings
            .iter()
            .filter(|(c, ch, a)| {
                // Either terminal: a unit's, or control's.
                (Context::Terminal.inherits(*c) || Context::Control.inherits(*c))
                    && ch.cmd
                    && a.is_some()
            })
            .map(|(_, chord, _)| chord.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    // ----- private -----

    /// Reads one `[keys]` table: chords bind in `ctx`, sub-tables recurse into
    /// the context they name.
    fn layer(&mut self, ctx: Context, table: &toml::Table) {
        for (key, value) in table {
            match value {
                toml::Value::Table(inner) => match context_named(key) {
                    Some(c) => self.layer(c, inner),
                    None => self.refused.push(format!("no such context `{key}`")),
                },
                toml::Value::String(name) => self.bind(ctx, key, name),
                _ => self
                    .refused
                    .push(format!("`{key}` must be bound to an action name")),
            }
        }
    }

    fn bind(&mut self, ctx: Context, chord: &str, action: &str) {
        let Ok(chord) = Chord::from_str(chord) else {
            self.refused
                .push(format!("cannot read the chord `{chord}`"));
            return;
        };
        if action.is_empty() {
            self.set(ctx, chord, None);
            return;
        }
        let Some(act) = lookup(action) else {
            self.refused.push(format!("no such action `{action}`"));
            return;
        };
        if !act.applies(ctx) {
            self.refused
                .push(format!("`{}` does nothing in `{}`", act.name, ctx.as_str()));
            return;
        }
        self.set(ctx, chord, Some(act));
    }

    /// One chord means one thing per context, so a rebind replaces rather than
    /// shadows — otherwise an unbind could never reach the entry beneath it.
    fn set(&mut self, ctx: Context, chord: Chord, act: Option<&'static Act>) {
        self.bindings
            .retain(|(c, ch, _)| !(*c == ctx && *ch == chord));
        self.bindings.push((ctx, chord, act));
        // Innermost first, so resolution reads in the order it resolves.
        self.bindings.sort_by_key(|(c, _, _)| std::cmp::Reverse(*c));
    }
}

impl FromStr for Chord {
    type Err = String;

    /// `cmd-shift-j`. Modifier order is free on the way in and canonical on
    /// the way out, because nobody should have to remember which one is first.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let lower = s.trim().to_lowercase();
        // Split the key off first: `-` is itself a key, so `cmd--` is `cmd` +
        // `-` and splitting on every dash would see an empty part instead.
        let (mods, key) = match lower.strip_suffix("--") {
            Some(rest) => (rest, "-"),
            None if lower == "-" => ("", "-"),
            None => match lower.rsplit_once('-') {
                Some((m, k)) => (m, k),
                None => ("", lower.as_str()),
            },
        };
        let mut chord = Chord {
            cmd: false,
            ctrl: false,
            alt: false,
            shift: false,
            key: key.to_string(),
        };
        for part in mods.split('-').filter(|p| !p.is_empty()) {
            match part {
                "cmd" | "command" | "super" | "meta" => chord.cmd = true,
                "ctrl" | "control" => chord.ctrl = true,
                "alt" | "opt" | "option" => chord.alt = true,
                "shift" => chord.shift = true,
                other => return Err(format!("`{other}` is not a modifier")),
            }
        }
        if chord.key.is_empty() {
            return Err(format!("`{s}` names no key"));
        }
        if matches!(
            chord.key.as_str(),
            "cmd"
                | "command"
                | "super"
                | "meta"
                | "ctrl"
                | "control"
                | "alt"
                | "opt"
                | "option"
                | "shift"
        ) {
            return Err(format!("`{s}` is a modifier with no key"));
        }
        Ok(chord)
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.cmd, "cmd"),
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
        ] {
            if on {
                write!(f, "{name}-")?;
            }
        }
        f.write_str(&self.key)
    }
}

impl Chord {
    /// How macOS writes it: `⌘⇧J`.
    pub fn symbols(&self) -> String {
        let mut out = String::new();
        for (on, sym) in [
            (self.ctrl, "⌃"),
            (self.alt, "⌥"),
            (self.shift, "⇧"),
            (self.cmd, "⌘"),
        ] {
            if on {
                out.push_str(sym);
            }
        }
        out.push_str(&key_symbol(&self.key));
        out
    }
}

/// A key's printed form, which is its own name unless the glyph is clearer.
fn key_symbol(key: &str) -> String {
    match key {
        "escape" => "esc".to_string(),
        "enter" | "return" => "↵".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        other => other.to_uppercase(),
    }
}

fn lookup(name: &str) -> Option<&'static Act> {
    ACTIONS.iter().find(|a| a.name == name)
}

/// A context by the name config and `uplink keys --context` use.
pub fn context_named(name: &str) -> Option<Context> {
    [
        Context::Any,
        Context::Home,
        Context::Unit,
        Context::Terminal,
        Context::Details,
        Context::Palette,
        Context::Control,
        Context::Browse,
    ]
    .into_iter()
    .find(|c| c.as_str() == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(toml_src: &str) -> Keymap {
        Keymap::load(&toml_src.parse::<toml::Table>().unwrap())
    }

    #[test]
    fn chords_round_trip_canonically() {
        let c = Chord::from_str("shift-cmd-J").unwrap();
        assert_eq!(c.to_string(), "cmd-shift-j");
        assert_eq!(Chord::from_str("cmd--").unwrap().key, "-");
        assert!(Chord::from_str("cmd").is_err());
        assert!(Chord::from_str("hyper-k").is_err());
    }

    #[test]
    fn the_innermost_context_wins() {
        let map = keys("");
        let esc = Chord::from_str("escape").unwrap();
        assert_eq!(
            map.resolve(&esc, Context::Palette).unwrap().name,
            "palette.close"
        );
        assert_eq!(map.resolve(&esc, Context::Unit).unwrap().name, "nav.home");
        // Terminal sits inside Unit, so it inherits the unit's binding.
        assert_eq!(
            map.resolve(&esc, Context::Terminal).unwrap().name,
            "nav.home"
        );
        assert!(map.resolve(&esc, Context::Home).is_none());
    }

    #[test]
    fn config_rebinds_and_unbinds() {
        let map = keys(
            r#"
            "cmd-p" = "palette.open"
            [unit]
            "cmd-k" = ""
        "#,
        );
        assert!(map.refused.is_empty(), "{:?}", map.refused);
        let p = Chord::from_str("cmd-p").unwrap();
        assert_eq!(map.resolve(&p, Context::Home).unwrap().name, "palette.open");

        // Unbound for a unit, still there everywhere else.
        let k = Chord::from_str("cmd-k").unwrap();
        assert!(map.resolve(&k, Context::Unit).is_none());
        assert_eq!(map.resolve(&k, Context::Home).unwrap().name, "palette.open");
    }

    #[test]
    fn nonsense_is_reported_not_obeyed() {
        let map = keys(
            r#"
            "cmd-p" = "nope.missing"
            "ctrl-" = "palette.open"
            [nowhere]
            "cmd-q" = "nav.home"
            [home]
            "cmd-t" = "unit.tick"
        "#,
        );
        assert_eq!(map.refused.len(), 4, "{:?}", map.refused);
        // ...and the defaults are untouched by any of it.
        let k = Chord::from_str("cmd-k").unwrap();
        assert_eq!(map.resolve(&k, Context::Home).unwrap().name, "palette.open");
    }

    #[test]
    fn forwarded_covers_what_the_pty_would_eat() {
        let map = keys("");
        let fwd = map.forwarded();
        // Bound on the unit, so the terminal has to hand it back.
        assert!(fwd.contains(&Chord::from_str("cmd-]").unwrap()));
        // Bound globally — still reachable from inside the terminal.
        assert!(fwd.contains(&Chord::from_str("cmd-k").unwrap()));
        // Bound on the unit, but escape belongs to whatever runs in the pty.
        assert!(!fwd.iter().any(|c| c.key == "escape"));
    }

    #[test]
    fn a_label_follows_its_binding() {
        let map = keys(r#""cmd-p" = "palette.open""#);
        // Both are bound; the label should name one of them, not a stale hint.
        let c = map.chord_for("palette.open", Context::Home).unwrap();
        assert!(matches!(c.key.as_str(), "k" | "p"));
        assert_eq!(Chord::from_str("cmd-shift-j").unwrap().symbols(), "⇧⌘J");
    }
}
