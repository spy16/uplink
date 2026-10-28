//! Reviews: one record per PR you hand over, filled by one headless agent run
//! per round. The run returns its draft on stdout; nothing else is kept.
//!
//! ```text
//! <root>/review.md                                  your instructions to the reviewer
//! <root>/.uplink/reviews/<owner>--<repo>--<n>.json  the record: round, draft, last run's cost
//! ```
//!
//! What you submitted is GitHub's to say ([`crate::github::Pr::mine`]), so
//! the record never tracks it.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config;
use crate::github::{Key, Pr};
use crate::spawn::{self, Env};
use crate::workspace::INTERNAL;
use crate::{Error, Result, store, time};

// ===== constants =====

pub const RULES: &str = "review.md";
const RULES_BODY: &str = include_str!("../assets/workspace/review.md");
/// Under the workspace's `.uplink/`.
pub const DIR: &str = "reviews";
/// The first review and at most 3 re-reviews.
pub const MAX_ROUNDS: u32 = 4;
/// What holds whatever `review.md` says: the run publishes nothing, and its
/// draft is one GitHub accepts.
const CONTRACT: &str = include_str!("../assets/reviewer.md");
const DEFAULT_BUDGET_USD: f64 = 2.0;
/// `--max-budget-usd` bounds tokens, not a hung call.
const TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// How often a run's timeout is checked while its stream is quiet.
const POLL: Duration = Duration::from_millis(500);
/// Read-only `gh`. `gh api` cannot be held to GET by a pattern; the skill
/// forbids writes.
const TOOLS: &[&str] = &[
    "Bash(gh pr view *)",
    "Bash(gh pr diff *)",
    "Bash(gh pr checks *)",
    "Bash(gh api repos/*)",
    "Bash(gh api graphql *)",
    "Read",
    "Grep",
    "Glob",
];
const SCHEMA: &str = r#"{"type":"object","additionalProperties":false,
"required":["head","kinds","overview","summary","fails","comments"],
"properties":{
 "head":{"type":"string"},
 "kinds":{"type":"array","minItems":1,"maxItems":3,"items":{"type":"string",
  "enum":["feature","fix","performance","security","refactor","config","docs","test","chore"]}},
 "overview":{"type":"string"},
 "summary":{"type":"string"},
 "fails":{"type":"boolean"},
 "comments":{"type":"array","items":{"type":"object","additionalProperties":false,
  "required":["path","line","severity","body","excerpt_from","excerpt"],
  "properties":{
   "path":{"type":"string"},
   "line":{"type":"integer","minimum":1},
   "severity":{"type":"string","enum":["blocking","nit"]},
   "body":{"type":"string"},
   "excerpt_from":{"type":"integer","minimum":1},
   "excerpt":{"type":"array","items":{"type":"string"}}}}}}}"#;

// ===== public types =====

/// One PR under review. Its file existing is what "under review" means.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub key: Key,
    /// 1 for the first review, one more per re-review.
    pub round: u32,
    pub draft: Option<Draft>,
    /// The last run's spend and turns.
    pub cost_usd: f64,
    pub turns: u32,
    /// A run that failed at a head, so the tick does not retry it there.
    pub failed: Option<Failed>,
}

/// The agent's draft, pinned to the head it read.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub head: String,
    /// When the run finished, RFC 3339.
    pub at: String,
    /// What kind of change the PR is: `feature`, `fix`, `performance`…
    pub kinds: Vec<String>,
    /// What the PR changes and how, for you: GitHub markdown.
    pub overview: String,
    /// The review's body as it will be published.
    pub summary: String,
    /// The PR cannot merge as it is, whatever its comments say.
    pub fails: bool,
    pub comments: Vec<Comment>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub path: String,
    /// In the new file.
    pub line: u32,
    /// `blocking` · `nit`.
    pub severity: String,
    pub body: String,
    pub excerpt_from: u32,
    pub excerpt: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Failed {
    pub head: String,
    pub error: String,
}

/// What a run is asked to do.
pub enum Ask {
    Review,
    Again,
    Amend(String),
}

/// What a round needs to run away from the workspace: [`crate::Workspace::reviewer`].
pub struct Runner {
    pub root: PathBuf,
    pub env: Env,
    /// The agent's command; its interactive flags do not apply.
    pub command: String,
    pub cfg: config::Reviews,
}

/// One thing the agent did, as its stream reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The tool, or empty for something it said.
    pub tool: String,
    pub what: String,
}

/// What one run returned.
pub struct Outcome {
    pub draft: Draft,
    pub cost_usd: f64,
    pub turns: u32,
}

// ===== public API =====

/// Writes the starter instructions unless the person has some.
pub fn ensure_rules(root: &Path) -> Result<()> {
    if root.join(RULES).exists() {
        return Ok(());
    }
    store::write(&root.join(RULES), RULES_BODY)
}

pub fn read(internal: &Path, key: &str) -> Option<Record> {
    let text = store::read(&path(internal, key)?).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write(internal: &Path, record: &Record) -> Result<()> {
    let path = path(internal, &record.key).ok_or_else(|| Error::Invalid {
        what: "a PR".into(),
        value: record.key.clone(),
    })?;
    let body = serde_json::to_string_pretty(record).map_err(|e| Error::Invalid {
        what: "review record".into(),
        value: e.to_string(),
    })?;
    store::write(&path, &body)
}

pub fn delete(internal: &Path, key: &str) {
    if let Some(p) = path(internal, key) {
        let _ = std::fs::remove_file(p);
    }
}

/// Every record, in key order.
pub fn list(internal: &Path) -> Vec<Record> {
    let Ok(entries) = std::fs::read_dir(internal.join(DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<Record> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| store::read(&e.path()).ok())
        .filter_map(|t| serde_json::from_str::<Record>(&t).ok())
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// Whether the next round is due: the first, or a re-review once the author
/// has pushed past your last review and resolved every thread. Never after
/// you approved, never past [`MAX_ROUNDS`], never again at a head that failed.
pub fn needs_round(record: &Record, pr: Option<&Pr>) -> bool {
    let Some(draft) = &record.draft else {
        return record.failed.is_none();
    };
    let Some(pr) = pr else { return false };
    let Some(mine) = &pr.mine else { return false };
    let failed_here = record.failed.as_ref().is_some_and(|f| f.head == pr.head);
    mine.state != "APPROVED"
        && !pr.head.is_empty()
        && mine.commit != pr.head
        && draft.head != pr.head
        && !failed_here
        && pr.unresolved == 0
        && record.round < MAX_ROUNDS
}

/// The prompt for `ask` on `record`.
pub fn prompt(record: &Record, pr: Option<&Pr>, ask: &Ask) -> String {
    let key = &record.key;
    let draft = || {
        record
            .draft
            .as_ref()
            .and_then(|d| serde_json::to_string(d).ok())
            .unwrap_or_default()
    };
    match ask {
        Ask::Review => format!("Review {key}."),
        Ask::Again => {
            let since = pr
                .and_then(|p| p.mine.as_ref())
                .map(|m| m.commit.clone())
                .unwrap_or_default();
            format!(
                "Re-review {key}: new commits since {since}, and every thread is resolved. Your last draft: {}.",
                draft()
            )
        }
        Ask::Amend(how) => format!("Amend your draft of {key}: {how}. The draft: {}.", draft()),
    }
}

/// One headless agent run in `root`: reads the PR with `gh`, returns its
/// draft, keeps no conversation. Blocks until it ends, handing each step to
/// `on_step` as it happens.
pub fn run(
    root: &Path,
    env: &Env,
    command: &str,
    cfg: &config::Reviews,
    prompt: &str,
    mut on_step: impl FnMut(Step),
) -> std::result::Result<Outcome, String> {
    let budget = cfg.budget_usd.unwrap_or(DEFAULT_BUDGET_USD).to_string();
    ensure_rules(root).map_err(|e| e.to_string())?;
    let rules = store::read(&root.join(RULES)).map_err(|e| e.to_string())?;
    let mut cmd = spawn::command(command, env);
    cmd.current_dir(root)
        .args(["-p", "--output-format", "stream-json", "--verbose"])
        .arg("--no-session-persistence")
        .args(["--json-schema", SCHEMA])
        .args(["--permission-prompts", "none"])
        .args(["--max-budget-usd", &budget])
        .args(["--append-system-prompt", &format!("{CONTRACT}\n{rules}")])
        .arg("--allowedTools")
        .args(TOOLS);
    if let Some(model) = &cfg.model {
        cmd.args(["--model", model]);
    }
    let mut child = cmd
        .arg("--")
        .arg(prompt)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{command}: {e}"))?;
    let (tx, lines) = mpsc::channel();
    let stdout = child.stdout.take().ok_or("no stdout")?;
    std::thread::spawn(move || {
        for line in BufReader::new(stdout)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut stderr = child.stderr.take().ok_or("no stderr")?;
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let started = Instant::now();
    let mut result = None;
    loop {
        match lines.recv_timeout(POLL) {
            Ok(line) => {
                if line.contains(r#""type":"result""#) {
                    result = Some(line);
                } else {
                    steps(&line).into_iter().for_each(&mut on_step);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) if started.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("stopped after {} minutes", TIMEOUT.as_secs() / 60));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = child.wait();
    let stderr = errors.join().unwrap_or_default();
    let result = result.ok_or_else(|| match stderr.trim() {
        "" => "no result from the agent".to_string(),
        s => s.to_string(),
    })?;
    parse(result.as_bytes())
}

/// The draft in a run's final `result` event.
pub fn parse(result: &[u8]) -> std::result::Result<Outcome, String> {
    let v: serde_json::Value =
        serde_json::from_slice(result).map_err(|_| "no result from the agent".to_string())?;
    if v["is_error"].as_bool() == Some(true) || v["structured_output"].is_null() {
        let why = v["result"]
            .as_str()
            .or(v["subtype"].as_str())
            .unwrap_or("no draft");
        return Err(why.trim().to_string());
    }
    let mut draft: Draft = serde_json::from_value(v["structured_output"].clone())
        .map_err(|e| format!("draft: {e}"))?;
    draft.at = time::to_rfc3339(time::now_ms());
    Ok(Outcome {
        draft,
        cost_usd: v["total_cost_usd"].as_f64().unwrap_or_default(),
        turns: v["num_turns"].as_u64().unwrap_or_default() as u32,
    })
}

/// The steps in one line of the agent's stream: each tool it calls, named by
/// its own description where it gave one, and each thing it says.
pub fn steps(line: &str) -> Vec<Step> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return Vec::new();
    };
    if v["type"] != "assistant" {
        return Vec::new();
    }
    let first_line = |s: &str| s.trim().lines().next().unwrap_or_default().to_string();
    v["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| match c["type"].as_str()? {
            "tool_use" if c["name"] == "StructuredOutput" => Some(Step {
                tool: String::new(),
                what: "Writing the draft".into(),
            }),
            "tool_use" => {
                let input = &c["input"];
                let what = ["description", "command", "file_path", "pattern"]
                    .iter()
                    .find_map(|k| input[*k].as_str())
                    .unwrap_or_default();
                Some(Step {
                    tool: c["name"].as_str()?.to_string(),
                    what: first_line(what),
                })
            }
            "text" => Some(first_line(c["text"].as_str()?))
                .filter(|t| !t.is_empty())
                .map(|what| Step {
                    tool: String::new(),
                    what,
                }),
            _ => None,
        })
        .collect()
}

impl Runner {
    /// Runs `ask` on `key`'s record and stores what came of it: the draft, or
    /// the failure at `pr`'s head. A re-review that succeeds is the next
    /// round. Blocks for the length of the run, handing each step to
    /// `on_step`; a record forgotten meanwhile stays forgotten.
    pub fn run(
        &self,
        key: &str,
        pr: Option<&Pr>,
        ask: &Ask,
        on_step: impl FnMut(Step),
    ) -> Result<()> {
        let internal = self.root.join(INTERNAL);
        let Some(record) = read(&internal, key) else {
            return Ok(());
        };
        let text = prompt(&record, pr, ask);
        let result = run(
            &self.root,
            &self.env,
            &self.command,
            &self.cfg,
            &text,
            on_step,
        );
        let Some(mut record) = read(&internal, key) else {
            return Ok(());
        };
        match result {
            Ok(o) => {
                if matches!(ask, Ask::Again) {
                    record.round += 1;
                }
                record.draft = Some(o.draft);
                record.cost_usd = o.cost_usd;
                record.turns = o.turns;
                record.failed = None;
            }
            Err(error) => {
                record.failed = Some(Failed {
                    head: pr.map(|p| p.head.clone()).unwrap_or_default(),
                    error,
                });
            }
        }
        write(&internal, &record)
    }
}

impl Draft {
    pub fn blocking(&self) -> bool {
        self.fails || self.comments.iter().any(|c| c.severity == "blocking")
    }
}

// ===== private =====

fn path(internal: &Path, key: &str) -> Option<PathBuf> {
    let (repo, n) = key.rsplit_once('#')?;
    let (owner, name) = repo.split_once('/')?;
    Some(
        internal
            .join(DIR)
            .join(format!("{owner}--{name}--{n}.json")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::Mine;

    fn pr(head: &str, mine: Option<(&str, &str)>, unresolved: u32) -> Pr {
        Pr {
            state: "open".into(),
            title: String::new(),
            review: None,
            url: String::new(),
            author: String::new(),
            head: head.into(),
            checks: None,
            cursor: String::new(),
            failed_head: None,
            additions: 0,
            deletions: 0,
            unresolved,
            mine: mine.map(|(state, commit)| Mine {
                state: state.into(),
                commit: commit.into(),
            }),
        }
    }

    fn record(round: u32, draft_head: Option<&str>) -> Record {
        Record {
            key: "acme/feed#1".into(),
            round,
            draft: draft_head.map(|h| Draft {
                head: h.into(),
                ..Draft::default()
            }),
            ..Record::default()
        }
    }

    #[test]
    fn the_first_round_runs_once_and_not_after_a_failure() {
        assert!(needs_round(&record(1, None), None));
        let mut failed = record(1, None);
        failed.failed = Some(Failed::default());
        assert!(!needs_round(&failed, None));
    }

    #[test]
    fn a_re_review_waits_for_your_review_a_push_and_resolved_threads() {
        let r = record(1, Some("a"));
        assert!(!needs_round(&r, Some(&pr("a", None, 0))), "not submitted");
        assert!(
            !needs_round(&r, Some(&pr("a", Some(("COMMENTED", "a")), 0))),
            "no push"
        );
        assert!(
            !needs_round(&r, Some(&pr("b", Some(("COMMENTED", "a")), 1))),
            "a thread is open"
        );
        assert!(needs_round(
            &r,
            Some(&pr("b", Some(("CHANGES_REQUESTED", "a")), 0))
        ));
        assert!(
            !needs_round(&r, Some(&pr("b", Some(("APPROVED", "a")), 0))),
            "you approved"
        );
    }

    #[test]
    fn a_re_review_stops_at_the_cap_at_a_drafted_head_and_at_a_failed_one() {
        let pushed = pr("b", Some(("COMMENTED", "a")), 0);
        assert!(!needs_round(&record(MAX_ROUNDS, Some("a")), Some(&pushed)));
        assert!(
            !needs_round(&record(2, Some("b")), Some(&pushed)),
            "already drafted at this head"
        );
        let mut failed = record(1, Some("a"));
        failed.failed = Some(Failed {
            head: "b".into(),
            error: String::new(),
        });
        assert!(!needs_round(&failed, Some(&pushed)));
    }

    #[test]
    fn the_draft_comes_from_structured_output() {
        let ok = br#"{"type":"result","is_error":false,"num_turns":7,"total_cost_usd":0.42,
            "structured_output":{"head":"abc","kinds":["fix"],"overview":"o","summary":"s",
            "comments":[{"path":"x.rs","line":3,"severity":"nit","body":"b","excerpt_from":1,"excerpt":["l"]}]}}"#;
        let o = parse(ok).unwrap();
        assert_eq!(o.draft.head, "abc");
        assert_eq!(o.draft.comments.len(), 1);
        assert_eq!(o.turns, 7);
        let budget = br#"{"type":"result","subtype":"error_max_budget_usd","is_error":true}"#;
        assert_eq!(parse(budget).err().unwrap(), "error_max_budget_usd");
    }

    #[test]
    fn steps_name_each_tool_call_and_each_thing_said() {
        let line = r#"{"type":"assistant","message":{"content":[
            {"type":"text","text":"Reading the diff.\nMore."},
            {"type":"tool_use","name":"Bash","input":{"command":"gh pr diff 1","description":"Fetch the diff"}},
            {"type":"tool_use","name":"Read","input":{"file_path":"src/x.rs"}},
            {"type":"tool_use","name":"StructuredOutput","input":{}}]}}"#;
        let got = steps(line);
        let what: Vec<(&str, &str)> = got
            .iter()
            .map(|s| (s.tool.as_str(), s.what.as_str()))
            .collect();
        assert_eq!(
            what,
            [
                ("", "Reading the diff."),
                ("Bash", "Fetch the diff"),
                ("Read", "src/x.rs"),
                ("", "Writing the draft"),
            ]
        );
        assert!(steps(r#"{"type":"user","message":{}}"#).is_empty());
    }
}
