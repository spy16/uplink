//! What a task asks of the person, read from its mark and its words.
//!
//! An agent wrote the words for a person, so this only sorts a list and saves
//! typing: an answer is shown in full before it is given.

use uplink_md::{Mark, Task};

// ===== constants =====

/// First words that say what a task is.
const DECIDES: &[&str] = &[
    "decide", "pick", "choose", "confirm", "ok", "approve", "say", "which", "answer",
];
const MERGES: &[&str] = &["merge", "land"];
const READS: &[&str] = &["review", "re-review", "read", "eyeball"];
const SHIPS: &[&str] = &[
    "deploy", "release", "ship", "install", "restart", "run", "rerun", "re-run", "roll", "sync",
    "tag", "publish", "push", "rotate", "apply",
];
/// Of [`DECIDES`]: those a yes answers.
const AGREES: &[&str] = &["ok", "approve", "confirm"];
/// How a question that yes or no answers starts.
const ASKS: &[&str] = &[
    "should", "do", "does", "did", "is", "are", "can", "could", "shall", "will", "would", "may",
    "whether", "if",
];
/// What comes before the first of two ways in a question.
const LEADS: &[&str] = &[
    "should we ",
    "should i ",
    "should it ",
    "should the agent ",
    "do we ",
    "do you want to ",
    "do you want ",
    "shall we ",
    "shall i ",
    "whether to ",
    "between ",
];
/// More answers than this, or longer ones, are a sentence that was misread.
const MOST: usize = 6;
const LONGEST: usize = 90;

// ===== public types =====

/// What a task asks, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ask {
    Decide,
    Merge,
    Review,
    /// Something to deploy, release or run.
    Ship,
    Other,
    /// Someone else's step comes first.
    Later,
}

// ===== public API =====

impl Ask {
    pub fn of(task: &Task) -> Self {
        let first = first_word(&task.text);
        match task.mark {
            Some(Mark::Review) => Ask::Review,
            Some(Mark::Merge) => Ask::Merge,
            Some(Mark::Deploy) => Ask::Ship,
            // `approve web#12` is a review, not a question.
            _ if first == "approve" && !task.refs.is_empty() => Ask::Review,
            _ if DECIDES.contains(&&*first) => Ask::Decide,
            _ if MERGES.contains(&&*first) => Ask::Merge,
            _ if READS.contains(&&*first) => Ask::Review,
            _ if SHIPS.contains(&&*first) => Ask::Ship,
            _ if task.text.trim_end().ends_with('?') => Ask::Decide,
            _ => Ask::Other,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Ask::Decide => "To decide",
            Ask::Merge => "To merge",
            Ask::Review => "To review",
            Ask::Ship => "To ship",
            Ask::Other => "Other tasks",
            Ask::Later => "After someone else's step",
        }
    }
}

/// The answers a task names: `Postgres or SQLite`, `A, B or C`, `(a) … (b) …`,
/// `(keep / drop)`. Empty when it names none that can be told apart.
pub fn ways(text: &str) -> Vec<String> {
    let lettered = lettered(text);
    if fair(&lettered) {
        return lettered;
    }
    let inside = text
        .split('(')
        .skip(1)
        .filter_map(|s| s.split(')').next())
        .map(|s| pieces(s, " / "))
        .find(|p| fair(p));
    if let Some(ways) = inside {
        return ways;
    }
    let clause = clause(text);
    let said = match clause.rsplit_once(": ") {
        Some((_, after)) => after,
        None if DECIDES.contains(&&*first_word(clause)) => after_first(clause),
        None => clause,
    };
    let low = said.to_lowercase();
    let lead = LEADS.iter().find(|l| low.starts_with(**l));
    if lead.is_none() && ASKS.contains(&&*first_word(said)) {
        return Vec::new();
    }
    let said = said.get(lead.map_or(0, |l| l.len())..).unwrap_or(said);
    for between in [" or ", " vs ", " / "] {
        let mut ways = pieces(&said.replace(&format!(",{between}"), between), between);
        // `A, B or C`, when A and B are as short as names.
        if let [first, _] = &ways[..] {
            let names = pieces(first, ", ");
            if names.len() > 1 && names.iter().all(|n| n.split(' ').count() <= 3) {
                ways.splice(0..1, names);
            }
        }
        if fair(&ways) {
            return ways;
        }
    }
    Vec::new()
}

/// Whether yes or no answers it.
pub fn yes_no(text: &str) -> bool {
    let low = text.to_lowercase();
    let said = clause(&low);
    let said = said.rsplit_once(": ").map_or(said, |(_, after)| after);
    let asks = match first_word(said) {
        w if DECIDES.contains(&&*w) => first_word(after_first(said)),
        w => w,
    };
    if low.matches('?').count() > 1 || low.contains(" say") || low.contains(" or ") {
        return false;
    }
    AGREES.contains(&&*first_word(&low)) || ASKS.contains(&&*asks)
}

// ===== private =====

fn first_word(text: &str) -> String {
    let word = text.split_whitespace().next().unwrap_or_default();
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

fn after_first(text: &str) -> &str {
    text.trim_start()
        .split_once(char::is_whitespace)
        .map_or("", |(_, rest)| rest.trim_start())
}

/// The first sentence, or what comes before its semicolon or dash.
fn clause(text: &str) -> &str {
    let text = text.trim();
    let ends = ["; ", ". ", "? ", " — "];
    let end = ends.iter().filter_map(|e| text.find(e)).min();
    text[..end.unwrap_or(text.len())].trim_end_matches(['?', '.'])
}

fn pieces(text: &str, between: &str) -> Vec<String> {
    text.split(between).map(tidy).collect()
}

fn tidy(way: &str) -> String {
    way.trim()
        .trim_matches(|c: char| ",;.?".contains(c))
        .to_string()
}

fn fair(ways: &[String]) -> bool {
    let apart = ways.iter().enumerate().all(|(i, w)| !ways[..i].contains(w));
    (2..=MOST).contains(&ways.len())
        && apart
        && ways
            .iter()
            .all(|w| !w.is_empty() && w.chars().count() <= LONGEST)
}

/// What follows each of `(a)`, `(b)`, … or `(1)`, `(2)`, ….
fn lettered(text: &str) -> Vec<String> {
    let low = text.to_ascii_lowercase();
    for from in *b"a1" {
        let marks: Vec<usize> = (0..MOST as u8)
            .map_while(|i| low.find(&format!("({})", (from + i) as char)))
            .collect();
        if marks.len() < 2 || !marks.is_sorted() {
            continue;
        }
        let ends = marks[1..].iter().copied().chain([text.len()]);
        return marks
            .iter()
            .zip(ends)
            .map(|(at, end)| {
                let way = tidy(&text[at + 3..end]);
                let way = way.trim_end_matches(" or").trim_end_matches(" and");
                tidy(way)
            })
            .collect();
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(line: &str) -> Ask {
        let doc = uplink_md::Doc::parse(format!("# T\n\n## Tasks\n\n- [ ] `@you` {line}\n"));
        Ask::of(&doc.tasks()[0])
    }

    #[test]
    fn a_task_is_sorted_by_its_mark_then_its_first_word() {
        assert_eq!(ask("decide the store: Postgres or SQLite"), Ask::Decide);
        assert_eq!(ask("keep the old route for a week?"), Ask::Decide);
        assert_eq!(ask("Merge web#12, then tell me"), Ask::Merge);
        assert_eq!(ask("approve web#12"), Ask::Review);
        assert_eq!(ask("approve the plan"), Ask::Decide);
        assert_eq!(ask("read DESIGN.md and veto decisions"), Ask::Review);
        assert_eq!(ask("deploy after 15:30"), Ask::Ship);
        assert_eq!(ask("order the board with the battery"), Ask::Other);
    }

    #[test]
    fn the_answers_a_task_names() {
        let is = |text: &str, want: &[&str]| assert_eq!(ways(text), want, "{text}");
        is("decide Postgres or SQLite", &["Postgres", "SQLite"]);
        is(
            "pick the store: Postgres, SQLite, or a flat file; it is hard to change",
            &["Postgres", "SQLite", "a flat file"],
        );
        is(
            "should we keep the flag or remove it?",
            &["keep the flag", "remove it"],
        );
        is(
            "what to do with it (keep / drop / defer)",
            &["keep", "drop", "defer"],
        );
        is(
            "choose: (a) one table per day, or (b) one big table",
            &["one table per day", "one big table"],
        );
        is("decide codex.bypassHookTrust (on: hooks run)", &[]);
        is("is the daily run or the hourly one late?", &[]);
        is("pick a hostname for the hub", &[]);
        is("read src/main.rs and/or the tests", &[]);
    }

    #[test]
    fn yes_or_no_answers_only_what_asks_one_thing() {
        assert!(yes_no("approve the plan, including a new repo"));
        assert!(yes_no("decide whether to drop the old table"));
        assert!(yes_no("can the old route go?"));
        assert!(!yes_no(
            "OK the plan, and say: can the keyboard stay, and is it for you?"
        ));
        assert!(!yes_no("pick a hostname"));
        assert!(!yes_no("which region?"));
        assert!(!yes_no("should we keep it or drop it?"));
    }
}
