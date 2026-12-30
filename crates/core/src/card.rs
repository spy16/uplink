//! The card: what you want to know of every PR, as the same rows in the same
//! order. You name the rows in `review-card.md`; the agent fills them, and a
//! draft with any other rows is refused.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::Diff;
use crate::{Result, store};

/// In the workspace root, beside `review.md`.
const FILE: &str = "review-card.md";
const STARTER: &str = include_str!("../assets/workspace/review-card.md");
/// Words of a value; a little over what the agent is told.
const VALUE: usize = 14;

// ===== public types =====

/// A row you asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub name: String,
    /// What the agent is to say there.
    pub asks: String,
}

/// A row as the agent filled it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fact {
    pub name: String,
    /// Empty when the PR changes nothing there.
    pub value: String,
    pub risk: Risk,
    /// The lines behind it, as [`Diff::find`] takes them.
    pub at: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    #[default]
    None,
    Watch,
    Bad,
}

// ===== public API =====

/// Where the rows are named, written from the starter if missing.
pub fn ensure(root: &Path) -> Result<PathBuf> {
    let path = root.join(FILE);
    if !path.exists() {
        store::write(&path, STARTER)?;
    }
    Ok(path)
}

/// The rows of `root`'s card, the starter's while it has no file. None turns
/// the card off.
pub fn slots(root: &Path) -> Vec<Slot> {
    parse(&store::read(&root.join(FILE)).unwrap_or_else(|_| STARTER.into()))
}

/// What the agent is told of the rows.
pub fn brief(slots: &[Slot]) -> String {
    if slots.is_empty() {
        return "The card has no rows: leave `facts` empty.\n".into();
    }
    let rows: Vec<String> = slots
        .iter()
        .map(|s| format!("- `{}`: {}", s.name, s.asks))
        .collect();
    format!("The card's rows, in order:\n\n{}\n", rows.join("\n"))
}

/// What is wrong with `facts` as the rows of `slots`.
pub fn shape(facts: &[Fact], slots: &[Slot]) -> Vec<String> {
    let names: Vec<&str> = facts.iter().map(|f| f.name.as_str()).collect();
    let want: Vec<&str> = slots.iter().map(|s| s.name.as_str()).collect();
    if names != want {
        return vec![format!(
            "`facts` has the rows {names:?}; the card's are {want:?}, in that order\n\n{}",
            brief(slots)
        )];
    }
    let long = facts
        .iter()
        .filter(|f| f.value.split_whitespace().count() > VALUE);
    long.map(|f| format!("fact `{}`: `value` is over {VALUE} words", f.name))
        .collect()
}

/// Where `facts` point at lines `diff` does not have.
pub fn check(facts: &[Fact], diff: &Diff) -> Vec<String> {
    let ats = facts
        .iter()
        .flat_map(|f| f.at.iter().map(move |at| (f, at)));
    ats.filter(|(_, at)| diff.find(at).is_none())
        .map(|(f, at)| format!("fact `{}`: the diff has no `{at}`", f.name))
        .collect()
}

// ===== private =====

/// Every `- Name: what to say` at the margin; a name used twice counts once.
fn parse(text: &str) -> Vec<Slot> {
    let mut out: Vec<Slot> = Vec::new();
    for line in text.lines() {
        let Some(row) = line.strip_prefix("- ").or(line.strip_prefix("* ")) else {
            continue;
        };
        let (name, asks) = row.split_once(':').unwrap_or((row, ""));
        let name = name.trim().trim_matches(['*', '`']).trim();
        if !name.is_empty() && out.iter().all(|s| s.name != name) {
            out.push(Slot {
                name: name.into(),
                asks: asks.trim_matches(['*', ' ']).into(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(name: &str) -> Fact {
        Fact {
            name: name.into(),
            ..Fact::default()
        }
    }

    #[test]
    fn a_card_has_your_rows_in_your_order_and_no_other() {
        let slots = parse(
            "# Card\n\nText: not a row.\n\n- Load: calls\n- **Undo**: how\n- Tests\n  - nested\n- Load: again\n",
        );
        let names: Vec<&str> = slots.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Load", "Undo", "Tests"]);
        assert_eq!(slots[1].asks, "how");
        let good = [fact("Load"), fact("Undo"), fact("Tests")];
        assert!(shape(&good, &slots).is_empty());
        for bad in [
            vec![fact("Load"), fact("Undo")],
            vec![fact("Undo"), fact("Load"), fact("Tests")],
            vec![fact("Load"), fact("Rollback"), fact("Tests")],
            [&good[..], &[fact("Cost")]].concat(),
        ] {
            let said = shape(&bad, &slots).concat();
            assert!(said.contains(r#"["Load", "Undo", "Tests"]"#), "{said}");
        }
        assert!(shape(&[], &parse("no rows")).is_empty(), "the card is off");
        assert_eq!(parse(STARTER).len(), 7);
    }
}
