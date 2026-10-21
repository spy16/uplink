//! A review unit's output: the draft review and the approach write-up, both
//! in the unit's folder, plus the person's rules at the workspace root.
//!
//! ```text
//! <root>/review.md                    the rules — the person's, read by the agent
//! <root>/units/<slug>/review.json     the draft for the unit's current round
//! <root>/units/<slug>/approach.md     what the PR does and how, for the person
//! ```

use std::path::Path;

use serde::Deserialize;

use crate::{Error, Result, store};

// ===== constants =====

pub const RULES: &str = "review.md";
const RULES_BODY: &str = include_str!("../assets/workspace/review.md");
pub const DRAFT: &str = "review.json";
pub const APPROACH: &str = "approach.md";
/// The first review and at most 3 re-reviews.
pub const MAX_ROUNDS: u32 = 4;

// ===== public types =====

/// The agent's draft of one round, pinned to the head it read.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Review {
    pub round: u32,
    pub head: String,
    pub reviewed_at: String,
    pub files: u32,
    pub lines: u32,
    /// The review's body as it will be published.
    pub summary: String,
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

/// The draft in `unit_dir`: nothing when the agent has not written one, an
/// error when it wrote one that does not parse.
pub fn read(unit_dir: &Path) -> Option<Result<Review>> {
    let path = unit_dir.join(DRAFT);
    let text = store::read(&path).ok()?;
    Some(serde_json::from_str(&text).map_err(|e| Error::Invalid {
        what: path.display().to_string(),
        value: e.to_string(),
    }))
}

pub fn approach(unit_dir: &Path) -> Option<String> {
    store::read(&unit_dir.join(APPROACH)).ok()
}

impl Review {
    pub fn passed(&self) -> bool {
        self.manual.is_none() && self.rules.iter().all(|r| r.ok) && !self.blocking()
    }

    pub fn blocking(&self) -> bool {
        self.comments.iter().any(|c| c.severity == "blocking")
    }
}
