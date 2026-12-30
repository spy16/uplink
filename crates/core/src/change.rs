//! What a PR does, as the few changes you decide on one by one: each with the
//! lines that do it, whatever files they are in, and its rule as pseudocode
//! when it has one. The agent writes them; [`check`] holds them to the diff.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::diff::{Diff, File, Line, Op};
use crate::review::Comment;

/// What the agent is told to write.
pub const FORMAT: &str = include_str!("../assets/changes.md");
const MOST: usize = 8;
/// Words, a little over what the agent is told.
const TITLE: usize = 14;
const TEXT: usize = 32;
const STEP: usize = 18;
const STEPS: RangeInclusive<usize> = 2..=10;
/// Unlisted spans one refusal names.
const NAMED: usize = 30;

// ===== public types =====

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    /// What is different now.
    pub title: String,
    pub text: String,
    /// The lines that do it, as [`Diff::find`] takes them.
    pub at: Vec<String>,
    /// Its rule, for a change that holds one.
    pub steps: Vec<Step>,
    /// Yours; the agent never sets it.
    pub answer: Option<Answer>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub op: Mark,
    /// Indented two spaces per level.
    pub text: String,
    pub at: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    #[default]
    #[serde(rename = "")]
    Same,
    #[serde(rename = "+")]
    New,
    #[serde(rename = "-")]
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Approved,
    Declined,
}

/// A line GitHub takes a comment on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    pub path: String,
    pub line: u32,
    /// The line is one the PR removes, by its old number.
    pub old: bool,
}

// ===== public API =====

/// What is wrong with `changes` before any diff is read.
pub fn shape(changes: &[Change]) -> Vec<String> {
    if changes.is_empty() {
        return vec!["it has no `changes`".into()];
    }
    let mut bad = Vec::new();
    if changes.len() > MOST {
        bad.push(format!(
            "`changes`: at most {MOST}; join what one decision covers"
        ));
    }
    for (i, c) in changes.iter().enumerate() {
        let mut say = |what: String| bad.push(format!("change {}: {what}", i + 1));
        if c.title.trim().is_empty() || c.text.trim().is_empty() || c.at.is_empty() {
            say("needs `title`, `text` and `at`".into());
        }
        for (name, text, most) in [("title", &c.title, TITLE), ("text", &c.text, TEXT)] {
            if words(text) > most {
                say(format!("`{name}` is over {most} words"));
            }
        }
        if !c.steps.is_empty() && !STEPS.contains(&c.steps.len()) {
            say(format!(
                "{} to {} `steps`, or none",
                STEPS.start(),
                STEPS.end()
            ));
        }
        if c.steps.iter().any(|s| words(&s.text) > STEP) {
            say(format!("a step is over {STEP} words"));
        }
    }
    bad
}

/// Where `changes` point at lines `diff` does not have, a comment that blocks
/// no change, and changed lines nothing speaks for.
pub fn check(changes: &[Change], rest: &str, comments: &[Comment], diff: &Diff) -> Vec<String> {
    let ats = changes.iter().enumerate().flat_map(|(i, c)| {
        let steps = c.steps.iter().flat_map(|s| &s.at);
        c.at.iter().chain(steps).map(move |at| (i + 1, at))
    });
    let mut bad: Vec<String> = ats
        .filter(|(_, at)| diff.find(at).is_none())
        .map(|(n, at)| format!("change {n}: the diff has no `{at}`"))
        .collect();
    for (i, c) in comments.iter().enumerate() {
        if c.blocks() && owner(changes, c, diff).is_none() {
            bad.push(format!(
                "comment {}: it blocks, but no change's `at` holds {}:{}",
                i + 1,
                c.path,
                c.line
            ));
        }
    }
    let left = unlisted(changes, diff);
    if !left.is_empty() && rest.trim().is_empty() {
        let named = left[..left.len().min(NAMED)].join(", ");
        let more = match left.len().saturating_sub(NAMED) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        bad.push(format!(
            "in no change, and `rest` does not say what they are: {named}{more}"
        ));
    }
    bad
}

/// The changed lines in none of `changes`, spelled as [`Diff::find`] takes
/// them.
pub fn unlisted(changes: &[Change], diff: &Diff) -> Vec<String> {
    diff.missing(changes.iter().flat_map(|c| &c.at).map(String::as_str))
}

/// The change `comment` is about: the one it declines, else the first that
/// holds its line.
pub fn owner(changes: &[Change], comment: &Comment, diff: &Diff) -> Option<usize> {
    let holds = |c: &Change| {
        let mut found = c.at.iter().filter_map(|at| diff.find(at));
        found.any(|f| {
            let file = &diff.files[f.file];
            let here = |l: &Line| match comment.old {
                true => l.op == Op::Del && l.old == Some(comment.line),
                false => l.new == Some(comment.line),
            };
            file.path == comment.path
                && (file.lines.is_empty() || f.lines.iter().any(|&l| here(&file.lines[l])))
        })
    };
    comment.declines.or_else(|| changes.iter().position(holds))
}

impl Change {
    /// Where a comment on the change as a whole goes: its first new line, else
    /// its first removed one. `None` when GitHub shows no line of it.
    pub fn spot(&self, diff: &Diff) -> Option<Spot> {
        let found: Vec<_> = self.at.iter().filter_map(|at| diff.find(at)).collect();
        let lines = || {
            let each = found.iter().map(|f| (&diff.files[f.file], &f.lines));
            each.flat_map(|(file, ls)| ls.iter().map(move |&l| (file, &file.lines[l])))
        };
        let first = |op: Op| lines().find(|(_, l)| l.op == op);
        let (file, line): (&File, &Line) = first(Op::Add).or(first(Op::Del)).or(first(Op::Same))?;
        let old = line.op == Op::Del;
        Some(Spot {
            path: file.path.clone(),
            line: if old { line.old? } else { line.new? },
            old,
        })
    }
}

// ===== private =====

fn words(s: &str) -> usize {
    s.split_whitespace().count()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::card::Fact;
    use crate::diff::tests::sample;

    pub(crate) fn change(at: &[&str]) -> Change {
        Change {
            title: "t".into(),
            text: "x".into(),
            at: at.iter().map(|s| s.to_string()).collect(),
            ..Change::default()
        }
    }

    fn blocking(path: &str, line: u32) -> Comment {
        Comment {
            path: path.into(),
            line,
            severity: "blocking".into(),
            ..Comment::default()
        }
    }

    #[test]
    fn no_changed_line_goes_unsaid_and_a_blocking_comment_has_a_change() {
        let d = sample();
        let two = [change(&["a.go"]), change(&["b.go", "logo.png"])];
        assert!(check(&two, "", &[blocking("a.go", 3)], &d).is_empty());
        let one = &two[..1];
        assert_eq!(
            check(one, " ", &[], &d),
            ["in no change, and `rest` does not say what they are: b.go, logo.png"]
        );
        assert!(check(one, "new files", &[], &d).is_empty());
        assert_eq!(
            check(one, "new files", &[blocking("b.go", 1)], &d),
            ["comment 1: it blocks, but no change's `at` holds b.go:1"]
        );
        assert_eq!(
            check(&[change(&["a.go", "a.go:90"])], "r", &[], &d),
            ["change 1: the diff has no `a.go:90`"]
        );
    }

    #[test]
    fn a_change_is_commented_on_its_first_new_line_or_a_removed_one() {
        let d = sample();
        let spot = |at: &[&str]| change(at).spot(&d).map(|s| (s.path, s.line, s.old));
        assert_eq!(spot(&["a.go"]), Some(("a.go".into(), 2, false)));
        assert_eq!(spot(&["a.go:4:old"]), Some(("a.go".into(), 4, true)));
        assert_eq!(spot(&["logo.png"]), None);
    }

    #[test]
    fn the_format_the_agent_is_shown_is_one_the_app_takes() {
        let json = FORMAT.split("```").nth(1).unwrap();
        let json = json.strip_prefix("json").unwrap();
        #[derive(Deserialize)]
        struct Shown {
            changes: Vec<Change>,
            facts: Vec<Fact>,
        }
        let shown: Shown = serde_json::from_str(&format!("{{{json}}}")).unwrap();
        assert_eq!(shape(&shown.changes), Vec::<String>::new());
        assert_eq!(shown.facts.len(), 1);
    }
}
