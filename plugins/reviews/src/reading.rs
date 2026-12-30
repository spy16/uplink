//! A draft laid over its PR's diff: each change with its lines, whatever
//! files they are in, and last the changed lines no change holds.

use std::collections::BTreeSet;
use std::sync::Arc;

use uplink_api::core::change;
use uplink_api::core::diff::{Diff, File, Op};
use uplink_api::core::review::{Comment, Draft};

/// Unchanged lines shown on each side of a part's own.
const CONTEXT: usize = 2;
/// Removed lines in a row that are one row until more is asked for.
const FOLD: usize = 8;
/// Rows shown at first, and how many more each time more is asked for.
const FIRST: usize = 60;
const MORE: usize = 200;
/// Too few rows to hide.
const FEW: usize = 10;

/// A line of the diff: its file and its index there.
pub type At = (usize, usize);

#[derive(Debug, Clone, Default)]
pub struct Reading {
    pub diff: Arc<Diff>,
    /// The changes the agent has a note on, the others, then what no change
    /// holds.
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Default)]
pub struct Part {
    /// Its index in the draft's changes; `None` for what no change holds.
    pub change: Option<usize>,
    /// Lines added and removed, and the files they are in.
    pub size: usize,
    pub files: usize,
    /// The comments to read before the code, by their index in the draft: the
    /// agent's that block. The others are in the rows.
    pub notes: Vec<usize>,
    rows: Vec<Row>,
    /// `rows` with the long runs of removed lines folded.
    folded: Vec<Row>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// A file starts: its index in the diff.
    File(usize),
    Line(At),
    /// Lines between two rows that are not shown.
    Gap,
    /// This many removed lines.
    Fold(usize),
    /// A comment of the draft, under its line.
    Comment(usize),
}

impl Reading {
    pub fn new(draft: &Draft, diff: Arc<Diff>) -> Self {
        let owners: Vec<Option<usize>> = draft
            .comments
            .iter()
            .map(|c| change::owner(&draft.changes, c, &diff))
            .collect();
        let part = |change: Option<usize>, at: &[String]| {
            let here: Vec<(usize, &Comment)> = (draft.comments.iter().enumerate())
                .filter(|(i, c)| owners[*i] == change && c.declines.is_none())
                .collect();
            let first = |c: &Comment| c.blocks() || draft.changes.is_empty();
            let (notes, small): (Vec<_>, Vec<_>) = here.into_iter().partition(|(_, c)| first(c));
            Part {
                change,
                notes: notes.into_iter().map(|(i, _)| i).collect(),
                ..Part::new(&diff, at, &small)
            }
        };
        let changes = draft.changes.iter().enumerate();
        let mut parts: Vec<Part> = changes.map(|(i, c)| part(Some(i), &c.at)).collect();
        parts.sort_by_key(|p| p.notes.is_empty());
        let rest = part(None, &change::unlisted(&draft.changes, &diff));
        if !(rest.rows.is_empty() && rest.notes.is_empty()) {
            parts.push(rest);
        }
        Self { diff, parts }
    }

    /// The lines to mark for `ats`: removed ones only for one that names no
    /// others, like `path:42:old`.
    pub fn named(&self, ats: &[String]) -> BTreeSet<At> {
        let mut out = BTreeSet::new();
        for found in ats.iter().filter_map(|at| self.diff.find(at)) {
            let lines = &self.diff.files[found.file].lines;
            let gone = |l: &usize| lines[*l].op == Op::Del;
            let only_gone = found.lines.iter().all(gone);
            let marked = found.lines.into_iter().filter(|l| only_gone || !gone(l));
            out.extend(marked.map(|l| (found.file, l)));
        }
        out
    }

    /// The part that shows the most of `lines`.
    pub fn holding(&self, lines: &BTreeSet<At>) -> Option<usize> {
        let held = |p: &Part| {
            let here = |r: &&Row| matches!(r, Row::Line(at) if lines.contains(at));
            p.rows.iter().filter(here).count()
        };
        let parts = self.parts.iter().enumerate().map(|(i, p)| (i, held(p)));
        let most = parts
            .filter(|(_, n)| *n > 0)
            .rev()
            .max_by_key(|(_, n)| *n)?;
        Some(most.0)
    }
}

impl Part {
    fn new(diff: &Diff, ats: &[String], comments: &[(usize, &Comment)]) -> Self {
        let mut files: Vec<(usize, BTreeSet<usize>)> = Vec::new();
        for found in ats.iter().filter_map(|at| diff.find(at)) {
            match files.iter_mut().find(|(f, _)| *f == found.file) {
                Some((_, lines)) => lines.extend(found.lines),
                None => files.push((found.file, found.lines)),
            }
        }
        let mut out = Self {
            files: files.len(),
            ..Self::default()
        };
        let mut placed = BTreeSet::new();
        for (f, lines) in files {
            let file = &diff.files[f];
            out.size += match lines.is_empty() {
                true => (file.additions + file.deletions) as usize,
                false => lines.iter().filter(|&&l| changed(file, l)).count(),
            };
            out.rows.push(Row::File(f));
            let mut last: Option<usize> = None;
            for l in around(file, &lines) {
                if last.is_some_and(|p| p + 1 != l) {
                    out.rows.push(Row::Gap);
                }
                out.rows.push(Row::Line((f, l)));
                last = Some(l);
                for (i, c) in comments {
                    let on = c.path == file.path && file.lines[l].new == Some(c.line);
                    if on && placed.insert(*i) {
                        out.rows.push(Row::Comment(*i));
                    }
                }
            }
        }
        let lost = comments.iter().filter(|(i, _)| !placed.contains(i));
        let lost: Vec<Row> = lost.map(|(i, _)| Row::Comment(*i)).collect();
        out.rows.splice(0..0, lost);
        out.folded = fold(&out.rows, diff);
        out
    }

    /// The rows to draw once more were asked for `more` times, and how many
    /// that leaves out.
    pub fn shown(&self, more: usize) -> (&[Row], usize) {
        let rows = if more == 0 { &self.folded } else { &self.rows };
        let most = FIRST + more * MORE;
        match rows.len() <= most + FEW {
            true => (rows, 0),
            false => (&rows[..most], rows.len() - most),
        }
    }

    /// How many times more must be asked for to show `line`.
    pub fn more_for(&self, line: At) -> usize {
        let shows = |more: &usize| {
            let (rows, left) = self.shown(*more);
            left == 0 && *more > 0 || rows.contains(&Row::Line(line))
        };
        (0..).find(shows).unwrap_or(0)
    }
}

// ===== private =====

fn changed(file: &File, line: usize) -> bool {
    matches!(file.lines[line].op, Op::Add | Op::Del)
}

/// `lines` and the unchanged ones beside them, never past a hunk's start.
fn around(file: &File, lines: &BTreeSet<usize>) -> BTreeSet<usize> {
    let same = |l: &usize| file.lines.get(*l).is_some_and(|l| l.op == Op::Same);
    let mut out: BTreeSet<usize> = lines
        .iter()
        .copied()
        .filter(|&l| file.lines[l].op != Op::Gap)
        .collect();
    for &l in lines {
        out.extend((0..l).rev().take(CONTEXT).take_while(same));
        out.extend((l + 1..file.lines.len()).take(CONTEXT).take_while(same));
    }
    out
}

fn fold(rows: &[Row], diff: &Diff) -> Vec<Row> {
    let gone = |r: &Row| matches!(*r, Row::Line((f, l)) if diff.files[f].lines[l].op == Op::Del);
    let mut out = Vec::new();
    for run in rows.chunk_by(|a, b| gone(a) && gone(b)) {
        match gone(&run[0]) && run.len() >= FOLD {
            true => out.push(Row::Fold(run.len())),
            false => out.extend_from_slice(run),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use uplink_api::core::change::Change;
    use uplink_api::core::diff::Line;

    /// `a.rs` adds its 5th line of ten; `b.rs` drops its first `gone`.
    fn diff(gone: u32) -> Arc<Diff> {
        let line = |op, old, new| Line {
            op,
            old,
            new,
            text: String::new(),
        };
        let a = (1..=10).map(|n| match n {
            5 => line(Op::Add, None, Some(n)),
            _ => line(Op::Same, Some(n), Some(n)),
        });
        let b = (1..=gone).map(|n| line(Op::Del, Some(n), None));
        let file = |path: &str, lines: Vec<Line>| File {
            path: path.into(),
            lines,
            ..File::default()
        };
        Arc::new(Diff {
            head: "a".into(),
            files: vec![file("a.rs", a.collect()), file("b.rs", b.collect())],
        })
    }

    fn draft(ats: &[&[&str]], comments: &[(&str, u32, &str)]) -> Draft {
        let change = |at: &&[&str]| Change {
            at: at.iter().map(|s| s.to_string()).collect(),
            ..Change::default()
        };
        let comment = |(path, line, severity): &(&str, u32, &str)| Comment {
            path: path.to_string(),
            line: *line,
            severity: severity.to_string(),
            ..Comment::default()
        };
        Draft {
            changes: ats.iter().map(change).collect(),
            comments: comments.iter().map(comment).collect(),
            ..Draft::default()
        }
    }

    #[test]
    fn a_change_shows_its_lines_with_two_around_and_what_none_holds_comes_last() {
        let r = Reading::new(&draft(&[&["a.rs:5"]], &[("a.rs", 5, "nit")]), diff(3));
        let (rows, left) = r.parts[0].shown(0);
        let line = |l| Row::Line((0, l));
        let want = [Row::File(0), line(2), line(3), line(4), Row::Comment(0)];
        assert_eq!(rows[..5], want);
        assert_eq!((rows.len(), left), (7, 0));
        assert_eq!(r.parts[1].change, None);
        assert_eq!((r.parts[1].size, r.parts[1].files), (3, 1));
        let whole = Reading::new(&draft(&[&["a.rs", "b.rs"]], &[]), diff(3));
        assert_eq!(whole.parts.len(), 1);
        let old = Reading::new(&draft(&[], &[("a.rs", 5, "nit")]), diff(3));
        assert_eq!(old.parts[0].notes, [0], "a draft from before changes");
    }

    #[test]
    fn a_change_the_agent_has_a_note_on_comes_first() {
        let comments = [("a.rs", 1, "nit"), ("a.rs", 5, "blocking")];
        let r = Reading::new(&draft(&[&["b.rs"], &["a.rs"]], &comments), diff(3));
        let order: Vec<_> = r.parts.iter().map(|p| p.change).collect();
        assert_eq!(order, [Some(1), Some(0)]);
        assert_eq!(r.parts[0].notes, [1]);
    }

    #[test]
    fn long_removals_fold_and_a_long_part_shows_more_when_asked() {
        let r = Reading::new(&draft(&[&["a.rs"], &["b.rs"]], &[]), diff(500));
        let part = &r.parts[1];
        assert_eq!(part.shown(0), (&[Row::File(1), Row::Fold(500)][..], 0));
        assert_eq!(part.shown(1).1, 501 - FIRST - MORE);
        assert_eq!(part.shown(3).1, 0);
        assert_eq!(part.more_for((1, 0)), 1);
        assert_eq!(part.more_for((1, 499)), 3);
        assert_eq!(r.parts[0].more_for((0, 4)), 0);
        assert_eq!(r.holding(&[(1, 499)].into()), Some(1));
    }
}
