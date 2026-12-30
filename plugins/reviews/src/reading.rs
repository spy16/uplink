//! A draft laid over its PR's diff: each chunk with its rows and the comments
//! that land in it, and whatever the agent left out as a chunk of its own.

use std::collections::BTreeSet;

use uplink_api::core::card::{self, Chunk, Level};
use uplink_api::core::diff::{Diff, File, Op};
use uplink_api::core::review::Draft;

/// Unchanged lines shown on each side of a chunk's own.
const CONTEXT: usize = 2;

#[derive(Debug, Clone, Default)]
pub struct Reading {
    pub diff: Diff,
    /// In the agent's order, the ones to skip last.
    pub parts: Vec<Part>,
    /// The draft's comments that land in no chunk.
    pub loose: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Part {
    pub chunk: Chunk,
    /// The agent left these changes out of its chunks.
    pub left_out: bool,
    pub rows: Vec<Row>,
    /// Lines added and removed.
    pub size: usize,
    /// Indexes in the draft's comments.
    pub comments: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// A file starts: its index in the diff.
    File(usize),
    /// A line: its file and its index there.
    Line(usize, usize),
    /// Lines between two rows that are not shown.
    Gap,
}

impl Reading {
    pub fn new(draft: &Draft, diff: Diff) -> Self {
        let mut chunks: Vec<(Chunk, bool)> =
            draft.chunks.iter().map(|c| (c.clone(), false)).collect();
        chunks.sort_by_key(|(c, _)| c.level == Level::Skip);
        let left = card::missing(&draft.chunks, &diff);
        if !draft.chunks.is_empty() && !left.is_empty() {
            let chunk = Chunk {
                title: "Changes the agent left out".into(),
                why: "No chunk holds these lines.".into(),
                at: left,
                ..Chunk::default()
            };
            chunks.insert(0, (chunk, true));
        }
        let mut parts: Vec<Part> = chunks
            .into_iter()
            .map(|(chunk, left_out)| {
                let (rows, size) = rows(&diff, &chunk.at);
                Part {
                    chunk,
                    left_out,
                    rows,
                    size,
                    comments: Vec::new(),
                }
            })
            .collect();
        let mut loose = Vec::new();
        for (ix, c) in draft.comments.iter().enumerate() {
            let here = |p: &&mut Part| {
                p.rows.iter().any(|r| match r {
                    Row::Line(f, l) => {
                        let file = &diff.files[*f];
                        file.path == c.path && file.lines[*l].new == Some(c.line)
                    }
                    _ => false,
                })
            };
            match parts.iter_mut().find(here) {
                Some(p) => p.comments.push(ix),
                None => loose.push(ix),
            }
        }
        Self { diff, parts, loose }
    }

    /// Lines in the parts to read, and in the whole diff.
    pub fn sizes(&self) -> (usize, usize) {
        let read = self.parts.iter().filter(|p| p.chunk.level == Level::Read);
        let whole = self.diff.files.iter();
        (
            read.map(|p| p.size).sum(),
            whole.map(|f| (f.additions + f.deletions) as usize).sum(),
        )
    }

    /// The rows `ats` name, to mark a pseudocode line in the code.
    pub fn named(&self, ats: &[String]) -> BTreeSet<(usize, usize)> {
        let found = ats.iter().filter_map(|at| self.diff.find(at));
        found
            .flat_map(|f| f.lines.into_iter().map(move |l| (f.file, l)))
            .collect()
    }
}

impl Part {
    /// The files it touches, by name.
    pub fn files(&self, diff: &Diff) -> Vec<String> {
        let files = self.rows.iter().filter_map(|r| match r {
            Row::File(f) => Some(diff.files[*f].path.clone()),
            _ => None,
        });
        files.collect()
    }
}

// ===== private =====

/// The lines `ats` name with a little around them, file by file, and how many
/// of the named ones changed.
fn rows(diff: &Diff, ats: &[String]) -> (Vec<Row>, usize) {
    let mut files: Vec<(usize, BTreeSet<usize>)> = Vec::new();
    for found in ats.iter().filter_map(|at| diff.find(at)) {
        match files.iter_mut().find(|(f, _)| *f == found.file) {
            Some((_, lines)) => lines.extend(found.lines),
            None => files.push((found.file, found.lines)),
        }
    }
    let mut out = Vec::new();
    let mut size = 0;
    for (f, lines) in files {
        let file = &diff.files[f];
        size += match lines.is_empty() {
            true => (file.additions + file.deletions) as usize,
            false => lines.iter().filter(|&&l| changed(file, l)).count(),
        };
        out.push(Row::File(f));
        let mut last: Option<usize> = None;
        for l in around(file, &lines) {
            if last.is_some_and(|p| p + 1 != l) {
                out.push(Row::Gap);
            }
            out.push(Row::Line(f, l));
            last = Some(l);
        }
    }
    (out, size)
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use uplink_api::core::diff::Line;
    use uplink_api::core::review::Comment;

    /// Ten lines, the 5th added.
    fn diff() -> Diff {
        let lines = (1..=10).map(|n| Line {
            op: if n == 5 { Op::Add } else { Op::Same },
            old: (n != 5).then_some(n),
            new: Some(n),
            text: n.to_string(),
        });
        let file = |path: &str| File {
            path: path.into(),
            additions: 1,
            lines: lines.clone().collect(),
            ..File::default()
        };
        Diff {
            head: "a".into(),
            files: vec![file("a.rs"), file("b.rs")],
        }
    }

    fn draft(ats: &[&str], comments: &[(&str, u32)]) -> Draft {
        Draft {
            chunks: vec![Chunk {
                at: ats.iter().map(|s| s.to_string()).collect(),
                ..Chunk::default()
            }],
            comments: comments
                .iter()
                .map(|(path, line)| Comment {
                    path: path.to_string(),
                    line: *line,
                    ..Comment::default()
                })
                .collect(),
            ..Draft::default()
        }
    }

    #[test]
    fn a_part_shows_its_lines_with_two_around_and_what_no_chunk_holds_comes_first() {
        let r = Reading::new(&draft(&["a.rs:5"], &[]), diff());
        assert_eq!(r.parts.len(), 2);
        assert!(r.parts[0].left_out);
        assert_eq!(r.parts[0].files(&r.diff), ["b.rs"]);
        let own: Vec<Row> = (2..=6).map(|l| Row::Line(0, l)).collect();
        assert_eq!(r.parts[1].rows[0], Row::File(0));
        assert_eq!(r.parts[1].rows[1..], own);
        assert_eq!(r.parts[1].size, 1);
        assert_eq!(r.sizes(), (2, 2));
        let whole = Reading::new(&draft(&["a.rs", "b.rs"], &[]), diff());
        assert_eq!(whole.parts.len(), 1, "nothing left out");
        let bare = Reading::new(&Draft::default(), diff());
        assert!(bare.parts.is_empty(), "a draft from before chunks");
    }

    #[test]
    fn a_comment_goes_to_the_part_that_shows_its_line() {
        let d = draft(
            &["a.rs:5", "b.rs"],
            &[("a.rs", 4), ("a.rs", 9), ("b.rs", 1)],
        );
        let r = Reading::new(&d, diff());
        assert_eq!(r.parts[0].comments, [0, 2]);
        assert_eq!(r.loose, [1]);
    }
}
