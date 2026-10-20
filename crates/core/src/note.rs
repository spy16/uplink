//! Notes — the thinking space. Prose, no lifecycle, no states.
//!
//! **A note's id is its filename stem**, unique across `notes/`. The agent
//! organises the tree and may move a note anywhere; it may not rename one.
//! That single rule is what lets a link in a unit be an ordinary relative
//! markdown link — clickable on GitHub — and still be repairable: only the
//! directory part can rot, and uplink finds the file again by its stem.

use std::path::{Path, PathBuf};

use crate::{Error, Result};

// ===== public types =====

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// The filename stem. Stable for the note's life.
    pub id: String,
    pub title: String,
    pub path: PathBuf,
}

// ===== public API =====

impl Note {
    /// The first `# ` line, falling back to the id so a note always has
    /// something to show.
    pub fn read(path: &Path) -> Result<Self> {
        let body = std::fs::read_to_string(path).map_err(|source| Error::Read {
            path: path.to_path_buf(),
            source,
        })?;
        let id = stem(path).ok_or_else(|| Error::NoSuchNote(path.display().to_string()))?;
        let title = body
            .lines()
            .find_map(|l| l.strip_prefix("# "))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(&id)
            .to_string();
        Ok(Self {
            id,
            title,
            path: path.to_path_buf(),
        })
    }

    /// The body under one `##` heading, matched on its anchor — which is what
    /// a `…/candle-gap.md#root-cause` link points at.
    pub fn section(&self, anchor: &str) -> Result<String> {
        let body = std::fs::read_to_string(&self.path).map_err(|source| Error::Read {
            path: self.path.clone(),
            source,
        })?;
        let mut out = String::new();
        let mut inside = false;
        for line in body.lines() {
            if let Some(title) = heading(line) {
                if inside {
                    break;
                }
                inside = anchorise(title) == anchor;
                continue;
            }
            if inside {
                out.push_str(line);
                out.push('\n');
            }
        }
        Ok(out.trim().to_string())
    }
}

/// Every `.md` under `dir`, at any depth. The shape of the tree is the
/// agent's business and nothing here depends on it.
pub fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "md") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// GitHub's heading anchor: lowercased, non-alphanumerics dropped, spaces to
/// hyphens.
pub fn anchorise(heading: &str) -> String {
    let mut out = String::new();
    for c in heading.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if c == ' ' || c == '-' || c == '_' {
            out.push('-');
        }
    }
    out
}

pub fn stem(path: &Path) -> Option<String> {
    path.file_stem().map(|s| s.to_string_lossy().to_string())
}

// ===== private =====

fn heading(line: &str) -> Option<&str> {
    let t = line.trim_start();
    let hashes = t.len() - t.trim_start_matches('#').len();
    (1..=6)
        .contains(&hashes)
        .then(|| t[hashes..].trim())
        .filter(|h| !h.is_empty())
}
