//! Which headings mean something.
//!
//! uplink-md is section-scoped — a checkbox only counts under a tasks heading —
//! so the set of recognised headings *is* the schema. It belongs to the
//! workspace rather than to this crate, which is why it is passed in.
//!
//! Each list is ordered: **the first name is canonical** and the rest are
//! aliases, so a heading typo or a personal preference never silently empties
//! a section, and anything uplink-md creates uses the name you put first.

use crate::model::Section;

// ===== public types =====

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub tasks: Vec<String>,
    pub prs: Vec<String>,
    pub notes: Vec<String>,
}

// ===== public API =====

impl Config {
    /// Which section a heading opens. Case-insensitive; an unlisted heading
    /// opens [`Section::Other`], and everything under it is prose.
    pub fn section(&self, heading: &str) -> Section {
        let h = heading.trim();
        let hit = |names: &[String]| names.iter().any(|n| n.eq_ignore_ascii_case(h));
        if hit(&self.tasks) {
            Section::Tasks
        } else if hit(&self.prs) {
            Section::Prs
        } else if hit(&self.notes) {
            Section::Notes
        } else {
            Section::Other
        }
    }

    /// The heading `add_task` writes when a file has no tasks section yet.
    pub fn tasks_heading(&self) -> &str {
        self.tasks.first().map_or("Tasks", |s| s.as_str())
    }

    /// An empty list turns that section off entirely.
    pub fn with_tasks<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.tasks = names.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_prs<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.prs = names.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_notes<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.notes = names.into_iter().map(Into::into).collect();
        self
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            tasks: vec!["Tasks".into(), "Plan".into(), "Steps".into()],
            prs: vec![
                "PRs".into(),
                "PR".into(),
                "Pull requests".into(),
                "Pull-requests".into(),
            ],
            notes: vec!["Notes".into()],
        }
    }
}
