//! The reviewer's findings: the person's rules, and one result file per PR.
//!
//! ```text
//! <root>/review.md                              the rules — the person's, read by the agent
//! <root>/units/reviews/prs/<owner>/<repo>/<n>.json   what the agent found, pinned to a head
//! ```

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::workspace::{REVIEWER, UNITS};
use crate::{Error, Result, store};

// ===== constants =====

pub const RULES: &str = "review.md";
const RULES_BODY: &str = include_str!("../assets/workspace/review.md");
const RESULTS: &str = "prs";

// ===== public types =====

/// One PR as the reviewer judged it at `head`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Review {
    pub head: String,
    pub reviewed_at: String,
    pub files: u32,
    pub lines: u32,
    /// Only for PRs over the workspace's `tldr_lines`.
    pub tldr: Option<String>,
    /// The `## Always mine` entry the PR touches.
    pub manual: Option<String>,
    pub rules: Vec<Rule>,
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub name: String,
    pub ok: bool,
    pub note: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub path: String,
    /// In the new file.
    pub line: u32,
    /// `blocking` · `nit`.
    pub severity: String,
    pub body: String,
    pub excerpt_from: u32,
    pub excerpt: Vec<String>,
}

// ===== public API =====

/// Writes the starter rules unless the person has some.
pub fn ensure_rules(root: &Path) -> Result<()> {
    if root.join(RULES).exists() {
        return Ok(());
    }
    store::write(&root.join(RULES), RULES_BODY)
}

/// The result for `owner/repo#n`: nothing when the agent has not written
/// one, an error when it wrote one that does not parse.
pub fn read(root: &Path, key: &str) -> Option<Result<Review>> {
    let path = path(root, key)?;
    let text = store::read(&path).ok()?;
    Some(serde_json::from_str(&text).map_err(|e| Error::Invalid {
        what: path.display().to_string(),
        value: e.to_string(),
    }))
}

impl Review {
    pub fn passed(&self) -> bool {
        self.manual.is_none() && !self.rules.is_empty() && self.rules.iter().all(|r| r.ok)
    }
}

// ===== private =====

fn path(root: &Path, key: &str) -> Option<PathBuf> {
    let (repo, n) = key.split_once('#')?;
    let (owner, name) = repo.split_once('/')?;
    Some(
        root.join(UNITS)
            .join(REVIEWER)
            .join(RESULTS)
            .join(owner)
            .join(name)
            .join(format!("{n}.json")),
    )
}
