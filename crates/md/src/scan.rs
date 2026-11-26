//! The scanner. Line-oriented, because every operation is a line splice and
//! the document shape is ours rather than arbitrary markdown.
//!
//! Two rules keep it from guessing:
//!
//! - **Section-scoped.** A checkbox only counts under `## Tasks`; a link only
//!   counts as a note under `## Notes`. Everywhere else they are prose.
//! - **Actors are code spans.** `` `@alex` `` is unambiguous where a bare
//!   `alex:` is not — `fix:` has the same shape and is not a person.
//!
//! Looser forms are still accepted on the way in; the writer normalises them,
//! so a wrong reading is visible in the file rather than silent.

use crate::config::Config;
use crate::front::{self, Frontmatter};
use crate::model::{Actor, Mark, NoteLink, PrEntry, Ref, Section, Span, Task};

// ===== constants =====

/// Word before a `#number` that makes it a ref rather than a tag.
const REPO_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._/-";
const TAG_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789/_-";
/// Bare actor words that need no `@` to be certain.
const KNOWN_ACTORS: &[&str] = &["you", "me", "i", "agent", "claude"];

// ===== public types =====

#[derive(Debug, Default)]
pub struct Parts {
    pub front: Frontmatter,
    pub front_span: Option<Span>,
    pub title: Option<String>,
    pub title_span: Option<Span>,
    /// `## Tasks` from its heading to the next section.
    pub tasks_span: Option<Span>,
    pub tasks: Vec<Task>,
    pub prs: Vec<PrEntry>,
    pub notes: Vec<NoteLink>,
    pub tags: Vec<String>,
    /// The last line of `## Tasks`, which is where a new one is appended.
    pub tasks_tail: Option<Span>,
}

// ===== public API =====

pub fn scan(src: &str, config: &Config) -> Parts {
    let mut p = Parts::default();
    let mut at = 0;

    if let Some((block, end)) = front::split(src) {
        p.front = Frontmatter::parse(block);
        p.front_span = Some(Span::new(0, end));
        at = end;
    }

    let mut section = Section::Front;
    let mut fenced = false;
    let mut tasks_from = None;

    for line in src[at..].split('\n') {
        let start = at;
        at += line.len() + 1;
        let trimmed = line.trim();

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }

        if let Some(level) = heading(trimmed) {
            if level == 1 && p.title.is_none() {
                p.title = Some(trimmed[1..].trim().to_string());
                p.title_span = Some(Span::new(start, start + line.len()));
            } else if level >= 2 {
                if let Some(from) = tasks_from.take() {
                    p.tasks_span = Some(Span::new(from, start));
                }
                section = config.section(&trimmed[level..]);
                if section == Section::Tasks && p.tasks_span.is_none() {
                    tasks_from = Some(start);
                }
            }
            continue;
        }

        scan_tags(line, &mut p.tags);

        match section {
            Section::Tasks => {
                if !trimmed.is_empty() {
                    p.tasks_tail = Some(Span::new(start, start + line.len()));
                }
                if let Some(t) = task(line, start) {
                    p.tasks.push(t);
                }
            }
            Section::Prs => {
                if let Some(e) = pr_entry(line, start) {
                    p.prs.push(e);
                }
            }
            Section::Notes => {
                for (text, target, span) in links(line, start) {
                    p.notes.push(NoteLink { text, target, span });
                }
            }
            Section::Front | Section::Other => {}
        }
    }

    if let Some(from) = tasks_from {
        p.tasks_span = Some(Span::new(from, src.len()));
    }
    p
}

/// Every PR ref in a stretch of text, links first so a bare scan never
/// double-counts one that was already written as a link.
pub fn refs(text: &str, off: usize) -> Vec<Ref> {
    let mut out = Vec::new();
    let mut taken: Vec<(usize, usize)> = Vec::new();

    for (label, target, span) in links(text, off) {
        taken.push((span.start - off, span.end - off));
        let parsed = split_label(&label).or_else(|| from_url(&target));
        if let Some((repo, number)) = parsed {
            out.push(Ref {
                repo,
                number,
                url: Some(target),
                span,
            });
        }
    }

    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'#' || taken.iter().any(|(s, e)| i >= *s && i < *e) {
            i += 1;
            continue;
        }
        let repo_start = back_while(text, i, REPO_CHARS);
        let digits_end = fwd_while(text, i + 1, "0123456789");
        if repo_start == i || digits_end == i + 1 {
            i += 1;
            continue;
        }
        let repo = &text[repo_start..i];
        if let Ok(number) = text[i + 1..digits_end].parse::<u32>() {
            out.push(Ref {
                repo: repo.to_string(),
                number,
                url: None,
                span: Span::new(off + repo_start, off + digits_end),
            });
        }
        i = digits_end;
    }

    out.sort_by_key(|r| r.span.start);
    out
}

// ===== private =====

/// `# ` through `###### `, returning the level.
fn heading(line: &str) -> Option<usize> {
    let hashes = fwd_while(line, 0, "#");
    if hashes == 0 || hashes > 6 {
        return None;
    }
    line[hashes..].starts_with(' ').then_some(hashes)
}

fn task(line: &str, off: usize) -> Option<Task> {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    let bullet = rest.as_bytes().first()?;
    if !matches!(bullet, b'-' | b'*' | b'+') {
        return None;
    }
    let after = rest.get(1..)?;
    if !after.starts_with(' ') {
        return None;
    }
    let lead = after.len() - after.trim_start().len();
    let marked = &after[lead..];
    let m = marked.as_bytes();
    if m.len() < 3 || m[0] != b'[' || m[2] != b']' {
        return None;
    }
    let done = match m[1] {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };

    let marker_start = off + indent + 1 + lead;
    let body_in_line = indent + 1 + lead + 3;
    let body = line[body_in_line..].trim_start();
    let body_off = off + line.len() - body.len();

    let (actor, text) = split_actor(body);
    let (mark, text) = split_mark(text.trim_start());
    Some(Task {
        done,
        actor,
        mark,
        text: text.trim().to_string(),
        refs: refs(body, body_off),
        indent,
        line: Span::new(off, off + line.len()),
        marker: Span::new(marker_start, marker_start + 3),
    })
}

/// Pulls a leading actor off a task body, accepting the canonical code span
/// and the shapes someone actually types. An unrecognised leading word is not
/// an actor — `fix: the parser crashes` is a task, not Fix's problem.
fn split_actor(body: &str) -> (Actor, &str) {
    if let Some(rest) = body.strip_prefix('`')
        && let Some(end) = rest.find('`')
    {
        let inner = &rest[..end];
        if let Some(name) = inner.strip_prefix('@') {
            return (Actor::parse(name), &rest[end + 1..]);
        }
    }
    if let Some(rest) = body.strip_prefix('@') {
        let end = fwd_while(rest, 0, TAG_CHARS);
        if end > 0 {
            return (Actor::parse(&rest[..end]), &rest[end..]);
        }
    }
    if let Some(rest) = body.strip_prefix("**")
        && let Some(end) = rest.find("**")
    {
        let inner = rest[..end].trim().trim_start_matches('@');
        if !inner.is_empty() && !inner.contains(' ') {
            return (Actor::parse(inner), &rest[end + 2..]);
        }
    }
    if let Some((head, rest)) = body.split_once(':') {
        let word = head.trim();
        if KNOWN_ACTORS.contains(&word.to_ascii_lowercase().as_str()) {
            return (Actor::parse(word), rest);
        }
    }
    (Actor::You, body)
}

/// Pulls a `` `!mark` `` off what follows the actor. A code span that names
/// no mark is the task's own words.
fn split_mark(text: &str) -> (Option<Mark>, &str) {
    let span = text.strip_prefix('`').and_then(|rest| rest.split_once('`'));
    match span {
        Some((inner, rest)) if inner.starts_with('!') => match Mark::parse(inner) {
            Some(mark) => (Some(mark), rest),
            None => (None, text),
        },
        _ => (None, text),
    }
}

fn pr_entry(line: &str, off: usize) -> Option<PrEntry> {
    let all = refs(line, off);
    let first = all.first()?.clone();
    let cut = find_word(line, "after").map(|i| off + i);
    let after = match cut {
        Some(c) => all
            .iter()
            .filter(|r| r.span.start > c)
            .cloned()
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    Some(PrEntry {
        pr: first,
        after,
        line: Span::new(off, off + line.len()),
    })
}

/// `[text](target)` occurrences with their spans.
pub(crate) fn links(text: &str, off: usize) -> Vec<(String, String, Span)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        let Some(close) = text[i..].find("](").map(|p| i + p) else {
            break;
        };
        let Some(end) = text[close + 2..].find(')').map(|p| close + 2 + p) else {
            break;
        };
        out.push((
            text[i + 1..close].to_string(),
            text[close + 2..end].to_string(),
            Span::new(off + i, off + end + 1),
        ));
        i = end + 1;
    }
    out
}

fn split_label(label: &str) -> Option<(String, u32)> {
    let (repo, number) = label.rsplit_once('#')?;
    if repo.is_empty() || !repo.chars().all(|c| REPO_CHARS.contains(c)) {
        return None;
    }
    Some((repo.to_string(), number.parse().ok()?))
}

/// `…/<owner>/<repo>/pull/<n>` — the repo segment is what people say out loud.
fn from_url(url: &str) -> Option<(String, u32)> {
    let (head, tail) = url.rsplit_once("/pull/")?;
    let number = fwd_while(tail, 0, "0123456789");
    let repo = head.rsplit('/').next()?;
    if repo.is_empty() || number == 0 {
        return None;
    }
    Some((repo.to_string(), tail[..number].parse().ok()?))
}

/// `#tag`, skipping code spans and link targets so a ref or a url never
/// becomes one. All-digit runs are refs, not tags.
fn scan_tags(line: &str, out: &mut Vec<String>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'`' => {
                i = line[i + 1..].find('`').map_or(bytes.len(), |p| i + p + 2);
            }
            b'(' if i > 0 && bytes[i - 1] == b']' => {
                i = line[i..].find(')').map_or(bytes.len(), |p| i + p + 1);
            }
            b'#' if i == 0 || bytes[i - 1].is_ascii_whitespace() => {
                let end = fwd_while(line, i + 1, TAG_CHARS);
                let tag = &line[i + 1..end];
                if !tag.is_empty() && tag.chars().any(|c| c.is_ascii_alphabetic()) {
                    let tag = tag.to_string();
                    if !out.contains(&tag) {
                        out.push(tag);
                    }
                }
                i = end.max(i + 1);
            }
            _ => i += 1,
        }
    }
}

fn find_word(text: &str, word: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(p) = lower[from..].find(word).map(|p| from + p) {
        let before = p == 0 || lower.as_bytes()[p - 1].is_ascii_whitespace();
        let after = lower
            .as_bytes()
            .get(p + word.len())
            .is_none_or(|c| c.is_ascii_whitespace());
        if before && after {
            return Some(p);
        }
        from = p + word.len();
    }
    None
}

fn fwd_while(s: &str, from: usize, set: &str) -> usize {
    let bytes = s.as_bytes();
    let mut i = from;
    while i < bytes.len() && set.contains(bytes[i] as char) {
        i += 1;
    }
    i
}

fn back_while(s: &str, from: usize, set: &str) -> usize {
    let bytes = s.as_bytes();
    let mut i = from;
    while i > 0 && set.contains(bytes[i - 1] as char) {
        i -= 1;
    }
    i
}
