//! What a draft says a PR changes once it is live, and its diff split by
//! what it does. The agent writes both; [`check`] holds them to the diff.

use serde::{Deserialize, Serialize};

use crate::diff::Diff;

/// What the agent is told to write.
pub const FORMAT: &str = include_str!("../assets/card.md");
const FACTS: std::ops::RangeInclusive<usize> = 2..=7;
const PLAIN: std::ops::RangeInclusive<usize> = 2..=12;
/// Chunks a person can be asked to look at.
const MOST_CHUNKS: usize = 7;
/// A fact has to fit a phone: characters of `delta`, and words of `what`,
/// `detail` and a chunk's `why`. A little over what the agent is told.
const DELTA: usize = 14;
const WHAT: usize = 7;
const DETAIL: usize = 20;
const WHY: usize = 18;
/// Missing spans one refusal names.
const NAMED: usize = 30;

// ===== public types =====

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    /// What behaves differently, in a sentence or two.
    pub headline: String,
    pub facts: Vec<Fact>,
    /// How much it affects: 3 is everything.
    pub reach: Gauge,
    /// How hard it is to take back: 3 cannot be undone.
    pub undo: Gauge,
    /// How much no test covers: 3 is all of it.
    pub proof: Gauge,
    /// What a reader would worry about that the PR leaves alone.
    pub untouched: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fact {
    /// `2×`, `+3`, `5 s → 30 s`.
    pub delta: String,
    pub what: String,
    pub detail: String,
    pub basis: Basis,
    pub risk: Risk,
    /// The lines behind it, as [`Diff::find`] takes them.
    pub at: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gauge {
    /// 1 to 3.
    pub level: u8,
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chunk {
    /// What now happens.
    pub title: String,
    pub why: String,
    pub level: Level,
    pub at: Vec<String>,
    /// It as pseudocode.
    pub plain: Vec<Step>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub op: Mark,
    pub text: String,
    pub at: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Basis {
    /// The lines prove it.
    Counted,
    #[default]
    Estimated,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Bad,
    Watch,
    #[default]
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// A mistake here would cost something.
    #[default]
    Read,
    Glance,
    /// Tests, generated code, renames.
    Skip,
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
    /// Something the code gets wrong or leaves out.
    #[serde(rename = "!")]
    Wrong,
}

// ===== public API =====

/// What is wrong with a card and its chunks before any diff is read.
pub fn shape(card: &Card, chunks: &[Chunk]) -> Vec<String> {
    let mut bad = Vec::new();
    let blank = |s: &str| s.trim().is_empty();
    if blank(&card.headline) {
        bad.push("card: `headline` is empty".into());
    }
    if !FACTS.contains(&card.facts.len()) {
        bad.push(format!("card: {} to {} facts", FACTS.start(), FACTS.end()));
    }
    for (i, f) in card.facts.iter().enumerate() {
        if blank(&f.delta) || blank(&f.what) || blank(&f.detail) || f.at.is_empty() {
            bad.push(format!(
                "fact {}: needs `delta`, `what`, `detail` and `at`",
                i + 1
            ));
        }
        if f.delta.chars().count() > DELTA {
            bad.push(format!(
                "fact {}: `delta` is over {DELTA} characters",
                i + 1
            ));
        }
        for (name, text, most) in [("what", &f.what, WHAT), ("detail", &f.detail, DETAIL)] {
            if words(text) > most {
                bad.push(format!("fact {}: `{name}` is over {most} words", i + 1));
            }
        }
    }
    for (name, g) in [
        ("reach", &card.reach),
        ("undo", &card.undo),
        ("proof", &card.proof),
    ] {
        if !(1..=3).contains(&g.level) || blank(&g.why) {
            bad.push(format!("card: `{name}` needs a `level` 1 to 3 and a `why`"));
        }
    }
    if chunks.iter().filter(|c| c.level != Level::Skip).count() > MOST_CHUNKS {
        bad.push(format!("chunks: at most {MOST_CHUNKS} that are not `skip`"));
    }
    for (i, c) in chunks.iter().enumerate() {
        if blank(&c.title) || c.at.is_empty() {
            bad.push(format!("chunk {}: needs a `title` and `at`", i + 1));
        }
        if words(&c.why) > WHY {
            bad.push(format!("chunk {}: `why` is over {WHY} words", i + 1));
        }
        if c.level != Level::Skip && !PLAIN.contains(&c.plain.len()) {
            bad.push(format!(
                "chunk {}: {} to {} lines of `plain`",
                i + 1,
                PLAIN.start(),
                PLAIN.end()
            ));
        }
    }
    bad
}

/// Where a card and its chunks point at lines `diff` does not have, and the
/// changes no chunk holds.
pub fn check(card: &Card, chunks: &[Chunk], diff: &Diff) -> Vec<String> {
    let facts = card.facts.iter().enumerate();
    let facts = facts.flat_map(|(i, f)| f.at.iter().map(move |at| (format!("fact {}", i + 1), at)));
    let chunk = chunks.iter().enumerate().flat_map(|(i, c)| {
        let steps = c.plain.iter().flat_map(|s| &s.at);
        c.at.iter()
            .chain(steps)
            .map(move |at| (format!("chunk {}", i + 1), at))
    });
    let mut bad: Vec<String> = facts
        .chain(chunk)
        .filter(|(_, at)| diff.find(at).is_none())
        .map(|(who, at)| format!("{who}: the diff has no `{at}`"))
        .collect();
    let left = missing(chunks, diff);
    if !left.is_empty() {
        let named = left[..left.len().min(NAMED)].join(", ");
        let more = match left.len().saturating_sub(NAMED) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        bad.push(format!("in no chunk: {named}{more}"));
    }
    bad
}

/// The changes no chunk holds.
pub fn missing(chunks: &[Chunk], diff: &Diff) -> Vec<String> {
    diff.missing(chunks.iter().flat_map(|c| &c.at).map(String::as_str))
}

// ===== private =====

fn words(s: &str) -> usize {
    s.split_whitespace().count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::tests::sample;

    fn chunk(at: &[&str]) -> Chunk {
        Chunk {
            title: "t".into(),
            level: Level::Skip,
            at: at.iter().map(|s| s.to_string()).collect(),
            ..Chunk::default()
        }
    }

    #[test]
    fn a_card_is_held_to_the_diff() {
        let d = sample();
        let mut card = Card::default();
        let all = [chunk(&["a.go", "b.go"]), chunk(&["logo.png"])];
        assert!(check(&card, &all, &d).is_empty());
        assert_eq!(check(&card, &all[..1], &d), ["in no chunk: logo.png"]);
        card.facts.push(Fact {
            at: vec!["a.go:90".into()],
            ..Fact::default()
        });
        assert_eq!(
            check(&card, &all, &d),
            ["fact 1: the diff has no `a.go:90`"]
        );
    }

    #[test]
    fn the_format_the_agent_is_shown_is_one_the_app_takes() {
        let json = FORMAT.split("```").nth(1).unwrap();
        let json = json.strip_prefix("json").unwrap();
        #[derive(Deserialize)]
        struct Shown {
            card: Card,
            chunks: Vec<Chunk>,
        }
        let shown: Shown = serde_json::from_str(&format!("{{{json}}}")).unwrap();
        assert_eq!(shape(&shown.card, &shown.chunks), Vec::<String>::new());
    }
}
