//! The files an agent names: a path in a message that is there on this Mac
//! draws as a link, and a click opens it.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use gpui::{App, Window};

use crate::{browse, ctx};

// ===== constants =====

/// What the side pane shows.
const PAGES: [&str; 9] = [
    "md", "html", "htm", "png", "jpg", "jpeg", "gif", "webp", "svg",
];
const LONGEST: usize = 300;

// ===== public API =====

/// Each path as it was written, and the file it names.
pub type Paths = HashMap<String, PathBuf>;

/// Adds the paths in `text` that exist, looked for in `dirs` in turn.
pub fn find(text: &str, dirs: &[PathBuf], into: &mut Paths) {
    let spans = text.split('`').skip(1).step_by(2);
    for word in spans.chain(text.split_whitespace()).map(trim) {
        let likely = word.len() <= LONGEST
            && (word.contains('/') || word.contains('.'))
            && word.contains(char::is_alphanumeric)
            && !word.contains("://")
            && !word.contains(['\n', '<', '>', '`']);
        if likely
            && !into.contains_key(word)
            && let Some(path) = resolve(word, dirs)
        {
            into.insert(word.to_string(), path);
        }
    }
}

/// The file `word` names: `src/a.rs`, `~/notes/b.md` or `/etc/hosts`, with a
/// line or a heading after it or not.
pub fn resolve(word: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let path = word.split('#').next()?;
    let line = |s: &str| s.bytes().all(|c| c.is_ascii_digit() || c == b'-');
    let mut path = path;
    while let Some((rest, _)) = path.rsplit_once(':').filter(|(_, n)| line(n)) {
        path = rest;
    }
    if path.is_empty() {
        return None;
    }
    if let Some(rest) = path.strip_prefix("~/") {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        return Some(home.join(rest)).filter(|p| p.exists());
    }
    // An absolute path joined to a folder is itself.
    dirs.iter().map(|d| d.join(path)).find(|p| p.exists())
}

/// `word` without the punctuation around it in a sentence.
pub fn trim(word: &str) -> &str {
    word.trim_start_matches(['(', '"', '\'', '*', '[', '“', '‘'])
        .trim_end_matches([
            '.', ',', ';', ':', ')', '!', '?', '*', '"', '\'', ']', '”', '’', '…',
        ])
}

/// Opens a file: a page or a picture of the workspace in the side pane,
/// anything else in its own app, a folder in the Finder. What would run is
/// only shown there.
pub fn open(path: &Path, window: &mut Window, cx: &mut App) {
    let root = ctx::host(cx)
        .core(&ctx::workspace(cx))
        .ok()
        .and_then(|w| w.root().canonicalize().ok());
    let real = path.canonicalize().unwrap_or(path.to_path_buf());
    let page = real
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PAGES.contains(&e.to_ascii_lowercase().as_str()));
    if page && root.is_some_and(|r| real.starts_with(r)) {
        return browse(&format!("file://{}", real.display()), window, cx);
    }
    let runs = match std::fs::metadata(&real) {
        Ok(m) if m.is_dir() => real.extension().is_some(),
        Ok(m) => m.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    };
    cx.background_executor()
        .spawn(async move {
            let open = |flag: Option<&str>| {
                let status = Command::new("/usr/bin/open").args(flag).arg(&real).status();
                status.is_ok_and(|s| s.success())
            };
            // `-R` shows it in the Finder; `-t` is for a file no app claims.
            let _ = if runs {
                open(Some("-R"))
            } else {
                open(None) || open(Some("-t"))
            };
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_that_exist_are_found_as_written() {
        let dir = std::env::temp_dir().join(format!("uplink-paths-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("repo/src")).unwrap();
        std::fs::write(dir.join("repo/src/a b.rs"), "").unwrap();
        std::fs::write(dir.join("repo/src/cart.rs"), "").unwrap();
        std::fs::write(dir.join("notes.md"), "").unwrap();
        let dirs = [dir.clone(), dir.join("repo")];
        let mut found = Paths::new();
        find(
            "The loop is in `src/cart.rs:42:7`, see (notes.md#why), **notes.md**.\n\
             Not `src/gone.rs`, and/or, v0.1.0, https://x.io/notes.md; `src/a b.rs`",
            &dirs,
            &mut found,
        );
        let mut names: Vec<&str> = found.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["notes.md", "notes.md#why", "src/a b.rs", "src/cart.rs:42:7"]
        );
        assert_eq!(found["src/cart.rs:42:7"], dir.join("repo/src/cart.rs"));
        std::fs::remove_file(dir.join("repo/src/a b.rs")).unwrap();
        std::fs::remove_file(dir.join("repo/src/cart.rs")).unwrap();
        std::fs::remove_file(dir.join("notes.md")).unwrap();
    }
}
