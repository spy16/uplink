//! Themes: the shipped ones and yours in `~/.uplink/themes/`, each a TOML of
//! `[appearance]` keys the app draws with. The core reads only a theme's name,
//! and its mode for Claude's TUI.

use std::path::Path;

use crate::{Error, Result, config, store};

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

/// Every theme as `(id, name)`: the shipped ones, then yours.
pub fn all() -> Vec<(String, String)> {
    let own = std::fs::read_dir(config::expand(Path::new(DIR)))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some(e.path().file_stem()?.to_str()?.to_string()));
    let mut ids: Vec<String> = SHIPPED.iter().map(|(id, _)| id.to_string()).collect();
    for id in own {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids.into_iter()
        .map(|id| {
            let name = text(&id)
                .and_then(|t| t.parse::<toml::Table>().ok())
                .and_then(|t| Some(t.get("name")?.as_str()?.to_string()))
                .unwrap_or_else(|| id.clone());
            (id, name)
        })
        .collect()
}

/// Sets `theme = id` under `[appearance]` in the config file, its other lines
/// as they were.
pub fn choose(id: &str) -> Result<()> {
    let path = config::base_path();
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let mut doc: toml_edit::DocumentMut = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .parse()
        .map_err(|_| Error::Invalid {
            what: "config".into(),
            value: path.display().to_string(),
        })?;
    doc.entry("appearance").or_insert(toml_edit::table())["theme"] = toml_edit::value(id);
    store::write(&path, &doc.to_string())
}

/// A theme's TOML: yours by that id, else a shipped one.
pub fn text(id: &str) -> Option<String> {
    let own = config::expand(Path::new(DIR)).join(format!("{id}.toml"));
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
