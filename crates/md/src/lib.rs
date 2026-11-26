//! **uplink-md** — the markdown an uplink unit is written in.
//!
//! A unit is one `README.md`, committed to git and readable on GitHub. This
//! crate is the only thing that reads or writes it.
//!
//! ```text
//! ---                          ← frontmatter: uplink's runtime, nothing a human reads
//! state: open
//! working: true
//! session: d8eed3fc
//! ---
//!
//! # Candle gap on resume       ← title
//!
//! The aggregator keys on …     ← brief, and any prose the agent likes  #feed
//!
//! ## Tasks
//! - [x] `@agent` write the aggregation [feed#134](https://github.com/…/134)
//! - [ ] `@alex` review [feed#141](https://github.com/…/141)
//! - [ ] `@you` `!deploy` roll it out after 15:30
//!
//! ## PRs
//! - [feed#141](…) after [feed#134](…)
//!
//! ## Notes
//! - [candle-gap § Root cause](../../notes/market-data/candle-gap.md#root-cause)
//! ```
//!
//! Two properties hold everything together:
//!
//! - **Above the closing `---` is uplink's, below it is the agent's.** Ownership
//!   is a byte offset, not a rule someone has to remember. Prose is never
//!   re-serialised — writes are splices at known spans, so an agent's
//!   paragraphs survive any number of ticks byte for byte.
//! - **Liberal in, canonical out.** Loose shapes are accepted on the way in,
//!   and [`Doc::normalise`] rewrites whatever was recognised. A misreading is
//!   therefore visible in the file instead of silently changing state.

mod config;
pub mod front;
mod model;
mod scan;

pub use config::Config;
pub use front::Frontmatter;
pub use model::{Actor, Mark, NoteLink, PrEntry, Ref, Section, Span, Task};

// ===== public types =====

/// A parsed unit file. Holds its own source, so every accessor is a borrow and
/// every mutation is a splice followed by a re-scan.
#[derive(Debug)]
pub struct Doc {
    src: String,
    parts: scan::Parts,
    config: Config,
}

// ===== public API =====

/// Every `[text](target)` in `text`, with spans into it.
pub fn links(text: &str) -> Vec<NoteLink> {
    scan::links(text, 0)
        .into_iter()
        .map(|(text, target, span)| NoteLink { text, target, span })
        .collect()
}

impl Doc {
    /// Never fails. Anything unrecognised is prose, which is the point: a
    /// malformed unit still shows up on the board with whatever parsed.
    pub fn parse(src: impl Into<String>) -> Self {
        Self::parse_with(src, Config::default())
    }

    /// Parses against a workspace's own vocabulary. The config is kept on the
    /// `Doc`, so every later write re-scans with the same headings it was read
    /// with — otherwise a splice could silently reclassify a section.
    pub fn parse_with(src: impl Into<String>, config: Config) -> Self {
        let src = src.into();
        let parts = scan::scan(&src, &config);
        Self { src, parts, config }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn source(&self) -> &str {
        &self.src
    }

    pub fn into_string(self) -> String {
        self.src
    }

    pub fn front(&self) -> &Frontmatter {
        &self.parts.front
    }

    pub fn title(&self) -> Option<&str> {
        self.parts.title.as_deref()
    }

    /// Everything below the frontmatter but the title, verbatim, cut around
    /// the tasks section: what is above it and what is below it.
    pub fn prose(&self) -> (String, String) {
        let start = self.parts.front_span.map_or(0, |s| s.end);
        let end = self.src.len();
        let (above, below) = match self.parts.tasks_span {
            Some(t) => ((start, t.start), (t.end, end)),
            None => ((start, end), (end, end)),
        };
        let cut = |(from, to): (usize, usize)| {
            let mut s = self.src[from..to].to_string();
            if let Some(t) = self
                .parts
                .title_span
                .filter(|t| t.start >= from && t.end <= to)
            {
                s.replace_range(t.start - from..t.end - from, "");
            }
            s.trim().to_string()
        };
        (cut(above), cut(below))
    }

    pub fn tasks(&self) -> &[Task] {
        &self.parts.tasks
    }

    pub fn prs(&self) -> &[PrEntry] {
        &self.parts.prs
    }

    pub fn notes(&self) -> &[NoteLink] {
        &self.parts.notes
    }

    pub fn tags(&self) -> &[String] {
        &self.parts.tags
    }

    /// Done over total.
    pub fn progress(&self) -> (usize, usize) {
        (
            self.parts.tasks.iter().filter(|t| t.done).count(),
            self.parts.tasks.len(),
        )
    }

    /// The first unticked task — what the unit is actually waiting on, and
    /// whose turn it is.
    pub fn next_task(&self) -> Option<(usize, &Task)> {
        self.parts.tasks.iter().enumerate().find(|(_, t)| !t.done)
    }

    /// Ticks a task. One byte, spliced inside its `[ ]`.
    pub fn tick(&mut self, index: usize) -> bool {
        self.set_done(index, true)
    }

    pub fn untick(&mut self, index: usize) -> bool {
        self.set_done(index, false)
    }

    pub fn set_done(&mut self, index: usize, done: bool) -> bool {
        let Some(task) = self.parts.tasks.get(index) else {
            return false;
        };
        if task.done == done {
            return true;
        }
        let span = task.marker;
        self.splice(&[(span, if done { "[x]" } else { "[ ]" }.to_string())]);
        true
    }

    /// Sets or clears a task's mark, rewriting its line in the canonical form.
    pub fn set_mark(&mut self, index: usize, mark: Option<Mark>) -> bool {
        let Some(task) = self.parts.tasks.get(index) else {
            return false;
        };
        let line = Task {
            mark,
            ..task.clone()
        };
        self.splice(&[(line.line, line.render())]);
        true
    }

    /// Appends a task, creating `## Tasks` if the file has none.
    pub fn add_task(&mut self, actor: Actor, text: &str) {
        let line = format!("- [ ] {} {}", actor, text.trim());
        match self.parts.tasks_tail {
            Some(tail) => {
                let at = Span::new(tail.end, tail.end);
                self.splice(&[(at, format!("\n{line}"))]);
            }
            None => {
                let mut add = String::new();
                if !self.src.is_empty() && !self.src.ends_with('\n') {
                    add.push('\n');
                }
                if !self.src.trim_end().is_empty() {
                    add.push('\n');
                }
                add.push_str("## ");
                add.push_str(self.config.tasks_heading());
                add.push_str("\n\n");
                add.push_str(&line);
                add.push('\n');
                let end = Span::new(self.src.len(), self.src.len());
                self.splice(&[(end, add)]);
            }
        }
    }

    pub fn set_front(&mut self, key: &str, value: impl Into<String>) {
        self.parts.front.set(key, value);
        self.write_front();
    }

    pub fn remove_front(&mut self, key: &str) {
        self.parts.front.remove(key);
        self.write_front();
    }

    /// Turns bare `feed#141` into a link wherever `url` can supply one. This is
    /// how a typed shorthand becomes clickable on GitHub without anyone
    /// writing a url by hand.
    pub fn expand_refs(&mut self, url: impl Fn(&str, u32) -> Option<String>) {
        let mut edits = Vec::new();
        let bare = self
            .parts
            .tasks
            .iter()
            .flat_map(|t| t.refs.iter())
            .chain(
                self.parts
                    .prs
                    .iter()
                    .flat_map(|e| std::iter::once(&e.pr).chain(e.after.iter())),
            )
            .filter(|r| r.url.is_none());
        for r in bare {
            if let Some(u) = url(&r.repo, r.number) {
                edits.push((r.span, format!("[{}]({})", r.label(), u)));
            }
        }
        self.splice(&edits);
    }

    /// Rewrites everything recognised into its canonical form and leaves
    /// everything else alone. Idempotent — running it twice changes nothing.
    pub fn normalise(&mut self) {
        let edits: Vec<_> = self
            .parts
            .tasks
            .iter()
            .map(|t| (t.line, t.render()))
            .collect();
        self.splice(&edits);
        self.write_front();
    }
}

// ===== private =====

impl Doc {
    /// Applies edits back to front, so earlier spans stay valid while later
    /// ones are replaced, then re-scans. Re-scanning is cheaper than keeping
    /// spans correct by hand, and a unit file is small.
    fn splice(&mut self, edits: &[(Span, String)]) {
        if edits.is_empty() {
            return;
        }
        let mut edits = edits.to_vec();
        edits.sort_by_key(|(s, _)| std::cmp::Reverse(s.start));
        for (span, text) in edits {
            let end = span.end.min(self.src.len());
            let start = span.start.min(end);
            self.src.replace_range(start..end, &text);
        }
        self.parts = scan::scan(&self.src, &self.config);
    }

    fn write_front(&mut self) {
        let rendered = self.parts.front.render();
        match self.parts.front_span {
            // Dropping the last key drops the block, and the blank line that
            // separated it from the title goes with it.
            Some(span) if rendered.is_empty() => {
                let mut end = span.end;
                while self.src[end..].starts_with('\n') {
                    end += 1;
                }
                self.splice(&[(Span::new(span.start, end), rendered)]);
            }
            Some(span) => self.splice(&[(span, rendered)]),
            None if rendered.is_empty() => {}
            None => {
                let mut block = rendered;
                if !self.src.starts_with('\n') && !self.src.is_empty() {
                    block.push('\n');
                }
                self.splice(&[(Span::new(0, 0), block)]);
            }
        }
    }
}
