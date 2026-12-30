//! A PR's diff at one head, as GitHub computes it, and the lines a review
//! points at.
//!
//! ```text
//! <root>/.uplink/diffs/<owner>.<repo>.<n>/<head>.json    one per PR, the head last read
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::spawn::Env;
use crate::{Error, Result, github, http, store};

/// Under the workspace's `.uplink/`.
pub const DIR: &str = "diffs";
/// GitHub compares at most this many files.
const MOST_FILES: usize = 300;

// ===== public types =====

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diff {
    pub head: String,
    pub files: Vec<File>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct File {
    pub path: String,
    /// What it was called, when it was renamed.
    pub from: Option<String>,
    /// `added` · `modified` · `removed` · `renamed`.
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    /// Empty when GitHub gives no patch: a binary or very large file, or a
    /// rename that changed nothing.
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub op: Op,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Same,
    Add,
    Del,
    /// Where a hunk starts; its text is what follows the `@@`.
    Gap,
}

/// Lines of one file: its index in [`Diff::files`] and theirs in
/// [`File::lines`]. No lines when the file has none to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub file: usize,
    pub lines: BTreeSet<usize>,
}

/// As it is kept on disk: GitHub's own fields.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Raw {
    filename: String,
    previous_filename: Option<String>,
    status: String,
    additions: u32,
    deletions: u32,
    patch: Option<String>,
}

// ===== public API =====

/// The diff of `key` at `head`: the one on disk, else GitHub's, which is then
/// kept in place of the PR's earlier heads.
pub fn at(internal: &Path, key: &str, head: &str, env: &Env) -> Result<Diff> {
    if head.is_empty() || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Invalid {
            what: "a commit".into(),
            value: head.to_string(),
        });
    }
    let file = dir(internal, key).join(format!("{head}.json"));
    if let Some(raw) = store::read(&file)
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<Raw>>(&t).ok())
    {
        return Ok(Diff::of(head, raw));
    }
    let raw = fetch(key, head, env)?;
    forget(internal, key);
    let body = serde_json::to_string(&raw).map_err(|e| Error::Github(e.to_string()))?;
    store::write(&file, &body)?;
    Ok(Diff::of(head, raw))
}

/// Drops what is kept for `key`.
pub fn forget(internal: &Path, key: &str) {
    let _ = std::fs::remove_dir_all(dir(internal, key));
}

impl Diff {
    /// The lines `at` names: `path` for the whole file, `path:42` or
    /// `path:42-50` for lines of the new file with the ones removed between
    /// and next to them, `path:42-50:old` for removed lines by their old
    /// numbers. `None` when the diff has no such lines.
    pub fn find(&self, at: &str) -> Option<Found> {
        let at = at.trim();
        if let Some(file) = self.files.iter().position(|f| f.path == at) {
            let lines = (0..self.files[file].lines.len()).collect();
            return Some(Found { file, lines });
        }
        let (rest, old) = match at.strip_suffix(":old") {
            Some(rest) => (rest, true),
            None => (at, false),
        };
        let (path, range) = rest.rsplit_once(':')?;
        let (from, to) = range.split_once('-').unwrap_or((range, range));
        let range = from.parse::<u32>().ok()?..=to.parse::<u32>().ok()?;
        let file = self.files.iter().position(|f| f.path == path)?;
        let rows = &self.files[file].lines;
        let mut lines: BTreeSet<usize> = (0..rows.len())
            .filter(|&i| match old {
                true => rows[i].op == Op::Del && rows[i].old.is_some_and(|n| range.contains(&n)),
                false => rows[i].new.is_some_and(|n| range.contains(&n)),
            })
            .collect();
        let (first, last) = (*lines.first()?, *lines.last()?);
        if !old {
            let del = |i: &usize| rows[*i].op == Op::Del;
            lines.extend((first..last).filter(del));
            lines.extend((last + 1..rows.len()).take_while(del));
            if rows[first].op == Op::Add {
                lines.extend((0..first).rev().take_while(del));
            }
        }
        Some(Found { file, lines })
    }

    /// Whether GitHub takes a comment on line `line` of the new file.
    pub fn takes_comment(&self, path: &str, line: u32) -> bool {
        let file = self.files.iter().find(|f| f.path == path);
        file.is_some_and(|f| f.lines.is_empty() || f.lines.iter().any(|l| l.new == Some(line)))
    }

    /// The changes none of `ats` names, spelled so [`Diff::find`] finds them.
    pub fn missing<'a>(&self, ats: impl Iterator<Item = &'a str>) -> Vec<String> {
        let mut seen: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for found in ats.filter_map(|at| self.find(at)) {
            seen.entry(found.file).or_default().extend(found.lines);
        }
        let mut out = Vec::new();
        for (i, file) in self.files.iter().enumerate() {
            let Some(seen) = seen.get(&i) else {
                out.push(file.path.clone());
                continue;
            };
            let left: Vec<usize> = (0..file.lines.len())
                .filter(|n| matches!(file.lines[*n].op, Op::Add | Op::Del) && !seen.contains(n))
                .collect();
            for run in left.chunk_by(|a, b| a + 1 == *b) {
                out.push(file.spell(run));
            }
        }
        out
    }

    /// GitHub gave its most files, so there may be more.
    pub fn cut(&self) -> bool {
        self.files.len() >= MOST_FILES
    }

    fn of(head: &str, raw: Vec<Raw>) -> Self {
        let files = raw
            .into_iter()
            .map(|r| File {
                lines: parse(r.patch.as_deref().unwrap_or_default()),
                path: r.filename,
                from: r.previous_filename,
                status: r.status,
                additions: r.additions,
                deletions: r.deletions,
            })
            .collect();
        Self {
            head: head.to_string(),
            files,
        }
    }
}

impl File {
    /// The lines `run` as [`Diff::find`] takes them.
    fn spell(&self, run: &[usize]) -> String {
        let span = |numbers: Vec<u32>| {
            let (a, b) = (numbers.iter().min()?, numbers.iter().max()?);
            Some(match a == b {
                true => a.to_string(),
                false => format!("{a}-{b}"),
            })
        };
        let new = span(run.iter().filter_map(|&i| self.lines[i].new).collect());
        let old = span(run.iter().filter_map(|&i| self.lines[i].old).collect());
        match (new, old) {
            (Some(n), _) => format!("{}:{n}", self.path),
            (None, Some(n)) => format!("{}:{n}:old", self.path),
            (None, None) => self.path.clone(),
        }
    }
}

// ===== private =====

fn dir(internal: &Path, key: &str) -> PathBuf {
    internal.join(DIR).join(key.replace(['/', '#'], "."))
}

/// Compared from the base's tip, which GitHub does from their merge base, as
/// it does for the PR itself; pinned to `head`, whatever was pushed since.
fn fetch(key: &str, head: &str, env: &Env) -> Result<Vec<Raw>> {
    let (owner, name, number) = github::split(key).ok_or_else(|| Error::Invalid {
        what: "a PR".into(),
        value: key.to_string(),
    })?;
    let repo = format!("/repos/{owner}/{name}");
    let pr = http::read(&format!("{repo}/pulls/{number}"), None, env)?;
    let base = pr["base"]["sha"].as_str().unwrap_or_default();
    let mut compared = http::read(&format!("{repo}/compare/{base}...{head}"), None, env)?;
    match compared["files"].take() {
        Value::Array(files) => serde_json::from_value(Value::Array(files))
            .map_err(|e| Error::Github(format!("{key}: its diff: {e}"))),
        _ => Err(Error::Github(format!("{key}: no diff at {head}"))),
    }
}

/// A unified patch without its file header, as GitHub's `patch` is.
fn parse(patch: &str) -> Vec<Line> {
    let (mut old, mut new) = (0, 0);
    let mut out = Vec::new();
    for raw in patch.lines() {
        if let Some((from, to, text)) = hunk(raw) {
            (old, new) = (from, to);
            out.push(Line {
                op: Op::Gap,
                old: None,
                new: None,
                text,
            });
            continue;
        }
        let op = match raw.as_bytes().first() {
            Some(b'+') => Op::Add,
            Some(b'-') => Op::Del,
            Some(b' ') | None => Op::Same,
            // "\ No newline at end of file".
            Some(_) => continue,
        };
        let line = Line {
            op,
            old: (op != Op::Add).then_some(old),
            new: (op != Op::Del).then_some(new),
            text: raw.get(1..).unwrap_or_default().to_string(),
        };
        old += u32::from(line.old.is_some());
        new += u32::from(line.new.is_some());
        out.push(line);
    }
    out
}

/// `@@ -12,7 +12,9 @@ fn main()`: where each side starts, and what follows.
fn hunk(line: &str) -> Option<(u32, u32, String)> {
    let (ranges, text) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let start = |r: &str| r.split(',').next()?.parse().ok();
    Some((start(old)?, start(new)?, text.trim().to_string()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `a.go` changes line 2, drops old 4 and adds 5 and 6; `b.go` is new;
    /// `logo.png` has no patch.
    pub(crate) fn sample() -> Diff {
        let raw = |filename: &str, patch: Option<&str>| Raw {
            filename: filename.into(),
            patch: patch.map(str::to_string),
            ..Raw::default()
        };
        let a = "@@ -1,5 +1,6 @@ package a\n one\n-two\n+TWO\n three\n-four\n five\n+six\n+seven\n\\ No newline at end of file";
        Diff::of(
            "abc",
            vec![
                raw("a.go", Some(a)),
                raw("b.go", Some("@@ -0,0 +1,2 @@\n+x\n+y")),
                raw("logo.png", None),
            ],
        )
    }

    fn text(d: &Diff, at: &str) -> Option<Vec<String>> {
        let f = d.find(at)?;
        let lines = &d.files[f.file].lines;
        Some(f.lines.iter().map(|&i| lines[i].text.clone()).collect())
    }

    #[test]
    fn a_span_finds_new_lines_with_the_removed_ones_beside_them_and_old_lines_by_their_number() {
        let d = sample();
        assert_eq!(text(&d, "a.go:2").unwrap(), ["two", "TWO"]);
        assert_eq!(
            text(&d, "a.go:1-4").unwrap(),
            ["one", "two", "TWO", "three", "four", "five"]
        );
        assert_eq!(text(&d, "a.go:5-6").unwrap(), ["six", "seven"]);
        assert_eq!(text(&d, "a.go:4:old").unwrap(), ["four"]);
        assert_eq!(d.find("b.go").unwrap().lines.len(), 3);
        for none in ["a.go:3:old", "a.go:40", "c.go", "c.go:1", "a.go:x", ""] {
            assert!(d.find(none).is_none(), "{none}");
        }
    }

    #[test]
    fn what_no_span_names_is_missing_and_naming_it_covers_it() {
        let d = sample();
        let left = d.missing(["a.go:2", "logo.png"].into_iter());
        assert_eq!(left, ["a.go:4:old", "a.go:5-6", "b.go"]);
        let all = ["a.go:2", "logo.png"].into_iter();
        let all = all.chain(left.iter().map(String::as_str));
        assert!(d.missing(all).is_empty());
    }

    #[test]
    fn a_comment_lands_only_on_a_line_the_diff_shows() {
        let d = sample();
        assert!(d.takes_comment("a.go", 3), "context counts");
        assert!(!d.takes_comment("a.go", 7));
        assert!(!d.takes_comment("c.go", 1));
        assert!(d.takes_comment("logo.png", 1), "unknown, so not refused");
    }
}
