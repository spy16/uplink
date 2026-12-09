//! Themes: the shipped ones and yours in `~/.uplink/themes/`, each a TOML of
//! `[appearance]` keys the app draws with. The core reads only a theme's mode,
//! for Claude's TUI.

use std::path::Path;

// ===== constants =====

macro_rules! shipped {
    ($($id:literal),* $(,)?) => {
        [$(($id, include_str!(concat!("../assets/themes/", $id, ".toml")))),*]
    };
}

pub const SHIPPED: [(&str, &str); 12] = shipped![
    "uplink-dark",
    "uplink-light",
    "tokyo-night",
    "catppuccin-mocha",
    "catppuccin-latte",
    "nord",
    "dracula",
    "gruvbox-dark",
    "rose-pine",
    "one-dark",
    "solarized-light",
    "github-light",
];
pub const DIR: &str = "~/.uplink/themes";

// ===== public API =====

/// A theme's TOML: yours by that id, else a shipped one.
pub fn text(id: &str) -> Option<String> {
    let own = crate::config::expand(Path::new(DIR)).join(format!("{id}.toml"));
    std::fs::read_to_string(own)
        .ok()
        .or_else(|| Some(SHIPPED.iter().find(|(t, _)| *t == id)?.1.to_string()))
}

/// Claude's TUI theme that draws with the terminal's colours, for the mode
/// `appearance` (a config's `[appearance]`) sets or its theme has. None
/// without a theme: Claude keeps its own.
pub fn claude_tui(appearance: &toml::Table) -> Option<String> {
    let id = appearance.get("theme")?.as_str()?;
    let theme: toml::Table = toml::from_str(&text(id)?).ok()?;
    let mode = appearance
        .get("mode")
        .or_else(|| theme.get("mode"))?
        .as_str()?;
    Some(format!("{mode}-ansi"))
}
