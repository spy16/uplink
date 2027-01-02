//! A Claude Code transcript read as a conversation: what you said, what
//! Claude said, thought and ran, and what each tool returned. It is read as it
//! grows; a line Claude adds in a shape this does not know is passed over.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use serde_json::Value;

use crate::time;

// ===== constants =====

/// A tool's output beyond this is cut: a file read can run to megabytes.
const MAX_OUTPUT: usize = 20_000;
const ASK_TOOL: &str = "AskUserQuestion";
const INTERRUPTED: &str = "Interrupted";
/// What Claude Code writes as yours when you stop it.
pub(crate) const STOPPED: &str = "[Request interrupted";
/// A subagent quiet this long is taken as dead: a session killed mid-run
/// never marks its agents finished.
const STALE: Duration = Duration::from_secs(600);
/// How much of a subagent's log is read for its latest call.
const TAIL: u64 = 64 * 1024;

// ===== public types =====

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    You(String, Vec<Picture>),
    /// Markdown.
    Says(String),
    Thinking(String),
    Tool(Tool),
    /// A slash command, a compaction, an interruption.
    Note(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub input: Value,
    pub result: Option<Outcome>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub ok: bool,
    pub text: String,
}

/// An image you sent.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// `image/png` and the like.
    pub media: String,
    pub bytes: Arc<[u8]>,
}

/// A subagent at work.
#[derive(Debug, Clone, PartialEq)]
pub struct Agent {
    pub description: String,
    /// Its `subagent_type`.
    pub kind: String,
    /// When it started, in ms.
    pub since: i64,
    /// Its latest tool call.
    pub doing: Option<Tool>,
}

/// One question of an `AskUserQuestion` call.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub text: String,
    pub header: String,
    pub multi: bool,
    /// Label, then what it means.
    pub options: Vec<(String, String)>,
}

pub struct Transcript {
    path: PathBuf,
    read: u64,
    /// A line Claude has started but not finished writing.
    partial: Vec<u8>,
    pub entries: Vec<Entry>,
    /// Messages sent while Claude works, not yet taken in.
    pub queued: Vec<String>,
    /// When the turn under way started, in ms; None between turns.
    pub since: Option<i64>,
    /// Where each tool call is in `entries`, for its result.
    calls: HashMap<String, usize>,
}

// ===== public API =====

impl Transcript {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            read: 0,
            partial: Vec::new(),
            entries: Vec::new(),
            queued: Vec::new(),
            since: None,
            calls: HashMap::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads what was written since the last call, and says the first
    /// entry that changed. A file that shrank is read again from the start.
    pub fn read(&mut self) -> std::io::Result<Option<usize>> {
        let mut f = match std::fs::File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let len = f.metadata()?.len();
        let shrank = len < self.read;
        if shrank {
            *self = Self::new(std::mem::take(&mut self.path));
        }
        if len == self.read {
            return Ok(shrank.then_some(0));
        }
        f.seek(SeekFrom::Start(self.read))?;
        let mut buf = std::mem::take(&mut self.partial);
        let n = f.take(len - self.read).read_to_end(&mut buf)?;
        self.read += n as u64;
        let complete = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        self.partial = buf.split_off(complete);
        let before = self.entries.len();
        let mut first = shrank.then_some(0);
        for line in String::from_utf8_lossy(&buf).lines() {
            if let Some(at) = self.add(line) {
                first = Some(first.map_or(at, |f: usize| f.min(at)));
            }
        }
        if self.entries.len() > before {
            first = Some(first.map_or(before, |f| f.min(before)));
        }
        Ok(first)
    }

    /// The question Claude waits on: its last `AskUserQuestion` with no
    /// answer yet.
    pub fn question(&self) -> Option<&Tool> {
        self.entries
            .iter()
            .rev()
            .find_map(|e| match e {
                Entry::Tool(t) if t.name == ASK_TOOL => Some(t),
                _ => None,
            })
            .filter(|t| t.asks())
    }

    /// The subagents at work, oldest first, from the `subagents` folder
    /// Claude Code keeps beside the transcript.
    pub fn agents(&self) -> Vec<Agent> {
        let Ok(dir) = std::fs::read_dir(self.path.with_extension("").join("subagents")) else {
            return Vec::new();
        };
        let mut agents: Vec<Agent> = dir.flatten().filter_map(|e| agent(&e.path())).collect();
        agents.sort_by_key(|a| a.since);
        agents
    }

    /// Adds one line; says the earlier entry it changed, if any.
    fn add(&mut self, line: &str) -> Option<usize> {
        let v = serde_json::from_str::<Value>(line).ok()?;
        if v["isSidechain"] == true {
            return None;
        }
        match v["type"].as_str() {
            Some("user") => self.user(&v),
            Some("assistant") => {
                self.assistant(&v);
                None
            }
            Some("system") if v["subtype"] == "compact_boundary" => {
                self.entries
                    .push(Entry::Note("Conversation compacted".into()));
                None
            }
            Some("system") if v["subtype"] == "turn_duration" => {
                self.since = None;
                None
            }
            // Claude Code takes queued messages of yours before its own
            // notifications, which begin with a tag.
            Some("queue-operation") => {
                let content = v["content"].as_str().unwrap_or_default();
                match v["operation"].as_str() {
                    Some("enqueue") if !content.starts_with('<') => {
                        self.queued.push(content.to_string())
                    }
                    Some("dequeue") if !self.queued.is_empty() => {
                        self.queued.remove(0);
                    }
                    Some("remove") => self.queued.retain(|q| q != content),
                    Some("popAll") => self.queued.clear(),
                    _ => {}
                }
                None
            }
            Some("attachment") => {
                let a = &v["attachment"];
                if a["type"] == "queued_command"
                    && a["origin"]["kind"] == "human"
                    && let Some(text) = a["prompt"].as_str()
                {
                    self.entries.extend(said(text, Vec::new()));
                }
                None
            }
            _ => None,
        }
    }

    fn user(&mut self, v: &Value) -> Option<usize> {
        if v["isMeta"] == true || v["isCompactSummary"] == true {
            return None;
        }
        let human = v["origin"]["kind"].as_str().unwrap_or("human") == "human";
        let (text, pictures, changed) = match &v["message"]["content"] {
            Value::String(text) => (text.clone(), Vec::new(), None),
            Value::Array(blocks) => {
                let (mut text, mut pictures, mut changed) = (Vec::new(), Vec::new(), None);
                for b in blocks {
                    match b["type"].as_str() {
                        Some("tool_result") => changed = changed.or(self.result(b)),
                        Some("text") => text.push(b["text"].as_str().unwrap_or_default()),
                        Some("image") => pictures.extend(picture(&b["source"])),
                        _ => {}
                    }
                }
                (text.join("\n"), pictures, changed)
            }
            _ => return None,
        };
        if let Some(entry) = said(&text, pictures).filter(|_| human) {
            self.since = match entry {
                Entry::Note(ref n) if n == INTERRUPTED => None,
                _ => self
                    .since
                    .or_else(|| v["timestamp"].as_str().and_then(time::from_rfc3339)),
            };
            self.entries.push(entry);
        }
        changed
    }

    fn assistant(&mut self, v: &Value) {
        let Some(blocks) = v["message"]["content"].as_array() else {
            return;
        };
        for b in blocks {
            let text = |key: &str| b[key].as_str().unwrap_or_default().to_string();
            match b["type"].as_str() {
                Some("text") if !text("text").trim().is_empty() => {
                    self.entries.push(Entry::Says(text("text")))
                }
                Some("thinking") => self.entries.push(Entry::Thinking(text("thinking"))),
                Some("redacted_thinking") => self.entries.push(Entry::Thinking(String::new())),
                Some("tool_use") => {
                    self.calls.insert(text("id"), self.entries.len());
                    self.entries.push(Entry::Tool(Tool {
                        id: text("id"),
                        name: text("name"),
                        input: b["input"].clone(),
                        result: None,
                    }));
                }
                _ => {}
            }
        }
    }

    fn result(&mut self, b: &Value) -> Option<usize> {
        let at = *self.calls.get(b["tool_use_id"].as_str()?)?;
        let Some(Entry::Tool(t)) = self.entries.get_mut(at) else {
            return None;
        };
        t.result = Some(Outcome {
            ok: b["is_error"] != true,
            text: clip(output(&b["content"])),
        });
        Some(at)
    }
}

impl Tool {
    /// Whether it is a question to you with no answer yet.
    pub fn asks(&self) -> bool {
        self.name == ASK_TOOL && self.result.is_none()
    }
}

/// The questions of an `AskUserQuestion` call's input.
pub fn questions(input: &Value) -> Vec<Question> {
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    input["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|q| Question {
            text: s(&q["question"]),
            header: s(&q["header"]),
            multi: q["multiSelect"] == true,
            options: q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|o| (s(&o["label"]), s(&o["description"])))
                .collect(),
        })
        .collect()
}

/// The keys that answer `questions` in Claude's dialog with `picks`, each
/// question's chosen options by index. A digit picks an option, and on a
/// single choice moves on; a multiple choice moves on with →. Several
/// questions end on a Submit tab, where 1 submits; one multiple choice ends
/// on a Submit row.
pub fn answer_keys(questions: &[Question], picks: &[Vec<usize>]) -> Vec<String> {
    let mut keys = Vec::new();
    for (q, chosen) in questions.iter().zip(picks) {
        keys.extend(chosen.iter().map(|i| (i + 1).to_string()));
        if q.multi {
            keys.push("Right".into());
        }
    }
    match questions {
        [q] if q.multi => keys.push("Enter".into()),
        [_] => {}
        _ => keys.push("1".into()),
    }
    keys
}

// ===== private =====

/// The agent a `<id>.meta.json` describes, unless it is finished.
fn agent(meta: &Path) -> Option<Agent> {
    let id = meta.file_name()?.to_str()?.strip_suffix(".meta.json")?;
    let m: Value = serde_json::from_slice(&std::fs::read(meta).ok()?).ok()?;
    if m["finished"] == true {
        return None;
    }
    let log = meta.with_file_name(format!("{id}.jsonl"));
    let quiet = std::fs::metadata(&log).ok()?.modified().ok()?.elapsed();
    if quiet.unwrap_or_default() > STALE {
        return None;
    }
    let first = BufReader::new(std::fs::File::open(&log).ok()?)
        .lines()
        .next()?
        .ok()?;
    let since = serde_json::from_str::<Value>(&first).ok()?["timestamp"]
        .as_str()
        .and_then(time::from_rfc3339)?;
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    Some(Agent {
        description: s(&m["description"]),
        kind: s(&m["agentType"]),
        since,
        doing: last_call(&log),
    })
}

/// The latest tool call in a log.
fn last_call(log: &Path) -> Option<Tool> {
    let mut f = std::fs::File::open(log).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    String::from_utf8_lossy(&buf)
        .lines()
        .rev()
        .find_map(|line| {
            let v = serde_json::from_str::<Value>(line).ok()?;
            let b = v["message"]["content"]
                .as_array()?
                .iter()
                .rfind(|b| b["type"] == "tool_use")?;
            Some(Tool {
                id: b["id"].as_str().unwrap_or_default().to_string(),
                name: b["name"].as_str().unwrap_or_default().to_string(),
                input: b["input"].clone(),
                result: None,
            })
        })
}

/// What you typed, as an entry: a slash command is a note; what Claude Code
/// adds around a message, and its `[Image #n]` marks, are dropped.
fn said(text: &str, pictures: Vec<Picture>) -> Option<Entry> {
    if let Some(name) = between(text, "<command-name>", "</command-name>") {
        let args = between(text, "<command-args>", "</command-args>").unwrap_or_default();
        return Some(Entry::Note(format!("{name} {args}").trim().to_string()));
    }
    if text.starts_with("<local-command-") || text.starts_with("<task-notification>") {
        return None;
    }
    let text = strip(text, "<system-reminder>", "</system-reminder>");
    let text = strip(&text, "[Image #", "]");
    let text = text.trim();
    if text.starts_with(STOPPED) {
        return Some(Entry::Note(INTERRUPTED.into()));
    }
    if text.is_empty() && pictures.is_empty() {
        return None;
    }
    Some(Entry::You(text.to_string(), pictures))
}

/// An image block's source, when it carries the image.
fn picture(source: &Value) -> Option<Picture> {
    let data = source["data"].as_str()?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some(Picture {
        media: source["media_type"]
            .as_str()
            .unwrap_or("image/png")
            .to_string(),
        bytes: bytes.into(),
    })
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    let end = text[start..].find(close)? + start;
    Some(text[start..end].trim())
}

/// `text` without each `open … close` span.
fn strip(text: &str, open: &str, close: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(open) {
        out.push_str(&rest[..start]);
        match rest[start..].find(close) {
            Some(end) => rest = &rest[start + end + close.len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// A tool result's content, which is a string or a list of blocks.
fn output(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|b| match b["type"].as_str() {
                Some("text") => b["text"].as_str().unwrap_or_default().to_string(),
                Some("image") => "[image]".into(),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn clip(mut s: String) -> String {
    if s.len() > MAX_OUTPUT {
        let mut at = MAX_OUTPUT;
        while !s.is_char_boundary(at) {
            at -= 1;
        }
        let more = s.len() - at;
        s.truncate(at);
        s.push_str(&format!("\n… {more} more bytes"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINES: &str = r#"{"type":"user","message":{"role":"user","content":"Ask me"},"uuid":"u1"}
{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"plan"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{"questions":[{"question":"Color?","header":"Color","multiSelect":false,"options":[{"label":"red","description":"Red"},{"label":"green","description":"Green"}]}]}}]}}
{"type":"file-history-snapshot","snapshot":{}}
{"type":"user","isMeta":true,"message":{"content":"<local-command-caveat>x</local-command-caveat>"}}
"#;

    fn transcript(text: &str) -> (Transcript, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("uplink-transcript-{}", crate::session::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        std::fs::write(&path, text).unwrap();
        (Transcript::new(path.clone()), path)
    }

    fn append(path: &Path, s: &str) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        f.write_all(s.as_bytes()).unwrap();
    }

    #[test]
    fn reads_a_conversation_and_its_open_question() {
        let (mut t, _) = transcript(LINES);
        assert_eq!(t.read().unwrap(), Some(0));
        assert_eq!(t.entries[0], Entry::You("Ask me".into(), Vec::new()));
        assert_eq!(t.entries[1], Entry::Thinking("plan".into()));
        assert_eq!(t.entries.len(), 3);
        let q = questions(&t.question().unwrap().input);
        assert_eq!(q[0].options[1], ("green".into(), "Green".into()));
    }

    #[test]
    fn a_result_written_later_answers_its_call() {
        let (mut t, path) = transcript(LINES);
        t.read().unwrap();
        let result = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"green"}]}]}}"#;
        // Half a line first: Claude writes in chunks.
        let (head, tail) = result.split_at(40);
        append(&path, head);
        assert_eq!(t.read().unwrap(), None);
        append(&path, &format!("{tail}\n"));
        assert_eq!(t.read().unwrap(), Some(2));
        assert!(t.question().is_none());
        let Entry::Tool(tool) = &t.entries[2] else {
            panic!("not a tool")
        };
        assert_eq!(tool.result.as_ref().unwrap().text, "green");
    }

    #[test]
    fn a_turn_runs_until_its_duration_and_a_queued_message_until_taken_in() {
        let (mut t, path) = transcript(
            r#"{"type":"user","timestamp":"2026-12-09T13:27:49.000Z","message":{"content":"go"}}
{"type":"queue-operation","operation":"enqueue","content":"<task-notification>x"}
{"type":"queue-operation","operation":"enqueue","content":"and this"}
{"type":"queue-operation","operation":"enqueue","content":"and that"}
{"type":"queue-operation","operation":"dequeue"}
"#,
        );
        t.read().unwrap();
        assert!(t.since.is_some());
        assert_eq!(t.queued, ["and that"]);
        append(
            &path,
            r#"{"type":"queue-operation","operation":"remove","content":"and that"}
{"type":"system","subtype":"turn_duration"}
"#,
        );
        t.read().unwrap();
        assert!(t.since.is_none());
        assert!(t.queued.is_empty());
    }

    #[test]
    fn agents_at_work_are_the_unfinished_ones() {
        let (t, path) = transcript("");
        let dir = path.with_extension("").join("subagents");
        std::fs::create_dir_all(&dir).unwrap();
        let log = r#"{"type":"user","timestamp":"2026-12-09T13:00:00.000Z","message":{"content":"go"}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Grep","input":{"pattern":"x"}}]}}
"#;
        for (id, meta) in [
            (
                "a1",
                r#"{"description":"Map the code","agentType":"Explore"}"#,
            ),
            ("a2", r#"{"description":"Done","finished":true}"#),
        ] {
            std::fs::write(dir.join(format!("{id}.meta.json")), meta).unwrap();
            std::fs::write(dir.join(format!("{id}.jsonl")), log).unwrap();
        }
        let agents = t.agents();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].description, "Map the code");
        assert_eq!(
            agents[0].doing.as_ref().map(|d| d.name.as_str()),
            Some("Grep")
        );
    }

    #[test]
    fn what_claude_code_adds_is_not_yours() {
        let said = |text| said(text, Vec::new());
        assert_eq!(
            said("<command-name>/clear</command-name>\n<command-args></command-args>"),
            Some(Entry::Note("/clear".into()))
        );
        assert_eq!(said("<local-command-stdout>x</local-command-stdout>"), None);
        assert_eq!(
            said("[Image #1] fix it<system-reminder>ignore</system-reminder>"),
            Some(Entry::You("fix it".into(), Vec::new()))
        );
    }

    #[test]
    fn answer_keys_follow_the_dialog() {
        let q = |multi| Question {
            text: String::new(),
            header: String::new(),
            multi,
            options: Vec::new(),
        };
        assert_eq!(answer_keys(&[q(false)], &[vec![1]]), ["2"]);
        assert_eq!(
            answer_keys(&[q(true)], &[vec![0, 2]]),
            ["1", "3", "Right", "Enter"]
        );
        assert_eq!(
            answer_keys(&[q(false), q(true)], &[vec![1], vec![0, 2]]),
            ["2", "1", "3", "Right", "1"]
        );
    }
}
