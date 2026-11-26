//! The pieces uplink-md recognises.
//!
//! Everything carries a byte span into the source, because every write is a
//! splice at a known offset rather than a re-render of the document.

use std::fmt;

// ===== public types =====

/// A byte range into the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// Who a task is waiting on. The third case is what makes blocking work
/// without a blocked state: until the step is ticked, the unit reads as owed
/// by that person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    You,
    Agent,
    Person(String),
}

/// What an open task is beyond its words, set by whoever wrote it. It ends
/// when the task is ticked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Cannot wait.
    Urgent,
    /// Work is stopped until this is done.
    Blocked,
    Review,
    Merge,
    Deploy,
}

/// A pull request mentioned in the document. `url` is present when it was
/// written as a link; a bare `feed#141` carries none until `expand_refs` is
/// given something that can build one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub repo: String,
    pub number: u32,
    pub url: Option<String>,
    pub span: Span,
}

/// One line of the plan, under `## Tasks`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub done: bool,
    pub actor: Actor,
    pub mark: Option<Mark>,
    /// The line with the actor and mark tokens removed; refs are left in place as
    /// written, so re-emitting is a concatenation.
    pub text: String,
    pub refs: Vec<Ref>,
    pub indent: usize,
    /// The whole line, newline excluded.
    pub line: Span,
    /// Just `[ ]` or `[x]` — ticking is a one-byte splice inside this.
    pub marker: Span,
}

/// A line under `## PRs`: one ref, and what it must merge after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrEntry {
    pub pr: Ref,
    pub after: Vec<Ref>,
    pub line: Span,
}

/// A `[text](target)` link. Under `## Notes` the target is a path; uplink
/// repairs it by filename stem when a note moves, so nothing here has to be
/// an id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteLink {
    pub text: String,
    pub target: String,
    pub span: Span,
}

/// Which known section the scanner is inside. Anything else in the file is
/// prose and uplink-md is blind to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Front,
    Tasks,
    Prs,
    Notes,
    Other,
}

// ===== public API =====

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub fn of<'a>(&self, src: &'a str) -> &'a str {
        &src[self.start..self.end]
    }

    pub fn len(&self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }
}

impl Actor {
    /// Reads a written actor. `you`/`me`/`i` and `agent`/`claude` are fixed;
    /// everything else is a person's name, free text by design — a roster
    /// would be exactly the upkeep this tool exists to remove.
    pub fn parse(raw: &str) -> Self {
        let name = raw.trim().trim_start_matches('@').trim();
        match name.to_ascii_lowercase().as_str() {
            "you" | "me" | "i" => Actor::You,
            "agent" | "claude" => Actor::Agent,
            _ => Actor::Person(name.to_string()),
        }
    }

    /// The token without its `@`.
    pub fn name(&self) -> &str {
        match self {
            Actor::You => "you",
            Actor::Agent => "agent",
            Actor::Person(n) => n,
        }
    }

    pub fn is_person(&self) -> bool {
        matches!(self, Actor::Person(_))
    }
}

impl fmt::Display for Actor {
    /// The canonical form: a code span, so GitHub renders it as a chip and the
    /// scanner never has to guess whether a word is a name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`@{}`", self.name())
    }
}

impl Mark {
    pub const ALL: [Mark; 5] = [
        Mark::Urgent,
        Mark::Blocked,
        Mark::Review,
        Mark::Merge,
        Mark::Deploy,
    ];

    pub fn parse(raw: &str) -> Option<Self> {
        let name = raw.trim().trim_start_matches('!');
        Self::ALL.into_iter().find(|m| m.name() == name)
    }

    /// The token without its `!`.
    pub fn name(&self) -> &'static str {
        match self {
            Mark::Urgent => "urgent",
            Mark::Blocked => "blocked",
            Mark::Review => "review",
            Mark::Merge => "merge",
            Mark::Deploy => "deploy",
        }
    }

    /// As a person reads it.
    pub fn label(&self) -> &'static str {
        match self {
            Mark::Urgent => "Urgent",
            Mark::Blocked => "Blocked",
            Mark::Review => "To review",
            Mark::Merge => "Ready to merge",
            Mark::Deploy => "Deploy pending",
        }
    }
}

impl fmt::Display for Mark {
    /// A code span after the actor's, so it reads as a second chip.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`!{}`", self.name())
    }
}

impl Ref {
    pub fn label(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }

    /// As it should be written: a link when we know the url, the bare label
    /// when we don't.
    pub fn render(&self) -> String {
        match &self.url {
            Some(url) => format!("[{}]({})", self.label(), url),
            None => self.label(),
        }
    }
}

impl Task {
    /// The canonical line for this task.
    pub fn render(&self) -> String {
        let mark = self.mark.map(|m| format!("{m} ")).unwrap_or_default();
        format!(
            "{}- [{}] {} {mark}{}",
            " ".repeat(self.indent),
            if self.done { "x" } else { " " },
            self.actor,
            self.text
        )
        .trim_end()
        .to_string()
    }
}
