use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use uplink_api::core::workspace::INTERNAL;
use uplink_api::core::{Workspace, control, store, time};
use uplink_api::{Host, Lane, Plugin, Row, Target};

pub use crate::line::{deadline, parse, repeats, start};
pub use crate::run::run_now;

// ===== constants =====

pub const ID: &str = "todo";
const DIR: &str = ".uplink/todo";
const FILE: &str = "todo.toml";
const LOCK: &str = "todo.lock";
/// What happened lately. This machine's own, and out of git by its name.
const LOG: &str = "todo.state.json";
const SKILLS: &[(&str, &str)] = &[(
    "uplink-todo",
    include_str!("../assets/uplink-todo/SKILL.md"),
)];
pub(crate) const DAY: i64 = 86_400_000;
pub(crate) const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// How long the log goes back.
const KEEP: i64 = 7 * DAY;

// ===== public types =====

pub struct Todos;

/// One thing to do at a time: the person's, an agent's when it has `tell`, or
/// the system's when it has `run`. Times are Unix milliseconds, RFC 3339 on
/// disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    pub id: u32,
    pub title: String,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub priority: Priority,
    /// It cannot be done before this; an agent's or the system's happens then.
    #[serde(default, with = "stamp", skip_serializing_if = "Option::is_none")]
    pub after: Option<i64>,
    /// It is late from here on.
    #[serde(default, with = "stamp", skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
    /// Who asked: `@alex`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Where they asked, or what it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The unit it belongs to; an agent's goes to that unit's agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// What the unit's agent is told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tell: Option<String>,
    /// The shell command that runs, in the unit's folder when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// Cron, or `@every 1h`: once done it moves on to its next time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<String>,
    /// It stops repeating after this.
    #[serde(default, with = "stamp", skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// uplink could not tell or run it the last time.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    #[serde(default, with = "stamp", skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
}

/// Who does a todo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    You,
    Agent,
    System,
}

/// One thing that happened to a todo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub at: i64,
    pub what: What,
    /// As it was then, which is what an undo puts back.
    pub todo: Todo,
    /// The end of what its command printed, or why it did not happen.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Done,
    /// Told to its unit's agent.
    Told,
    Ran,
    Failed,
    /// Its unit was closed.
    Skipped,
    Deleted,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Look at a PR, a document, a design.
    Review,
    /// Someone waits for a reply.
    Answer,
    #[default]
    Do,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    High,
    #[default]
    Normal,
    Low,
}

/// When a todo is for, in the order the list shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// Late, or it failed.
    Overdue,
    Now,
    /// Later today.
    Today,
    Tomorrow,
    /// Within seven days.
    Week,
    Later,
}

// ===== public API =====

impl Todo {
    pub fn owner(&self) -> Owner {
        match (&self.tell, &self.run) {
            (Some(_), _) => Owner::Agent,
            (_, Some(_)) => Owner::System,
            _ => Owner::You,
        }
    }

    /// When the person is late with it: past its deadline, or past the day it
    /// was for.
    pub fn late_at(&self) -> Option<i64> {
        self.before.or(self.after.map(|a| day(a) + DAY))
    }

    pub fn group(&self, now: i64) -> Group {
        let late = match self.owner() {
            Owner::You => self.late_at().is_some_and(|at| at <= now),
            _ => self.failed,
        };
        match self.after {
            _ if late => Group::Overdue,
            Some(after) if after > now => match (after - day(now)) / DAY {
                0 => Group::Today,
                1 => Group::Tomorrow,
                2..=6 => Group::Week,
                _ => Group::Later,
            },
            _ => Group::Now,
        }
    }

    /// `17:00 – 20:00`, `after Fri 09:00`, `since 09:00`, `by tomorrow 18:00`,
    /// and for what uplink does `17:00`; empty for one with no times.
    pub fn when(&self, now: i64) -> String {
        match (self.after, self.before) {
            (Some(a), _) if self.owner() != Owner::You => moment(a, now),
            (Some(a), Some(b)) if a > now && day(a) == day(b) => {
                format!("{} – {}", moment(a, now), clock(b))
            }
            (Some(a), Some(b)) if a > now => format!("{} – {}", moment(a, now), moment(b, now)),
            (_, Some(b)) => format!("by {}", moment(b, now)),
            (Some(a), None) if a > now => format!("after {}", moment(a, now)),
            (Some(a), None) => format!("since {}", moment(a, now)),
            (None, None) => String::new(),
        }
    }

    /// How it repeats, in words: `every Fri 17:00`, `every 3h until Fri`.
    pub fn repeats(&self, now: i64) -> Option<String> {
        let every = repeats(self.repeat.as_deref()?);
        Some(match self.until {
            Some(at) => format!("{every} until {}", self::until(at, now)),
            None => every,
        })
    }

    /// Makes it repeat, `friday 5pm`, `weekday`, `2h until friday` or cron, and
    /// puts it on its first time. A day with no time takes the time it has.
    /// Nothing stops it repeating.
    pub fn every(&mut self, raw: &str, now: i64) -> Result<()> {
        if raw.trim().is_empty() {
            (self.repeat, self.until) = (None, None);
            return Ok(());
        }
        let lower = raw.to_lowercase();
        let (raw, until) = match lower.split_once(" until ") {
            Some((every, end)) => match crate::line::end(end, now) {
                Some(at) => (every, Some(at)),
                None => bail!("not a time: {end}"),
            },
            None => (raw, None),
        };
        let repeat = crate::line::cadence(raw, self.after)
            .with_context(|| format!("not a repeat: {raw}. Say friday 5pm, weekday, 2h or cron"))?;
        let from = self.after.filter(|a| *a > now);
        let at = crate::line::next(&repeat, from, now).context("it never comes")?;
        if until.is_some_and(|until| until < at) {
            bail!("it would end before its first time");
        }
        while self.before.is_some_and(|b| b <= at) {
            self.before = self.before.map(|b| b + DAY);
        }
        (self.after, self.repeat, self.until) = (Some(at), Some(repeat), until);
        Ok(())
    }

    /// Moves a repeating todo on to its first time after `past`, with its
    /// deadline as far behind; false for one that does not repeat, or not any
    /// more.
    pub(crate) fn advance(&mut self, past: i64) -> bool {
        let next = self
            .repeat
            .as_deref()
            .and_then(|r| crate::line::next(r, None, past));
        let ended = |at: &i64| self.until.is_some_and(|until| *at > until);
        let Some(at) = next.filter(|at| !ended(at)) else {
            (self.repeat, self.until) = (None, None);
            return false;
        };
        self.before = self.before.map(|b| at + b - self.after.unwrap_or(b));
        self.after = Some(at);
        true
    }

    fn tidy(&mut self) -> Result<()> {
        self.title = self.title.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.title.is_empty() {
            bail!("a todo needs a title");
        }
        if let (Some(a), Some(b)) = (self.after, self.before)
            && a >= b
        {
            bail!("it can only start before it is due");
        }
        match self.owner() {
            Owner::You => {}
            _ if self.tell.is_some() && self.run.is_some() => {
                bail!("it tells an agent or runs a command, not both")
            }
            _ if self.after.is_none() => bail!("uplink needs to know when: --after or --every"),
            _ if self.before.is_some() => bail!("only a todo of the person's has a deadline"),
            _ => {}
        }
        if let Some(link) = &self.link
            && !["https://", "http://"].iter().any(|s| link.starts_with(s))
        {
            bail!("not a web address: {link}");
        }
        Ok(())
    }
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Review, Kind::Answer, Kind::Do];

    pub fn name(&self) -> &'static str {
        match self {
            Kind::Review => "review",
            Kind::Answer => "answer",
            Kind::Do => "do",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == raw)
    }
}

impl Priority {
    pub const ALL: [Priority; 3] = [Priority::High, Priority::Normal, Priority::Low];

    pub fn name(&self) -> &'static str {
        match self {
            Priority::High => "high",
            Priority::Normal => "normal",
            Priority::Low => "low",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == raw)
    }
}

impl Group {
    pub fn title(&self) -> &'static str {
        match self {
            Group::Overdue => "Overdue",
            Group::Now => "Now",
            Group::Today => "Later today",
            Group::Tomorrow => "Tomorrow",
            Group::Week => "This week",
            Group::Later => "Later",
        }
    }
}

impl What {
    pub fn name(&self) -> &'static str {
        match self {
            What::Done => "done",
            What::Told => "told",
            What::Ran => "ran",
            What::Failed => "failed",
            What::Skipped => "skipped",
            What::Deleted => "deleted",
        }
    }
}

/// Every todo in the order to do them: by group, then what is late first,
/// then by priority, then by time.
pub fn list(host: &Host, ws: &str) -> Result<Vec<Todo>> {
    let mut todos = read(host.core(ws)?)?;
    sort(&mut todos, time::now_ms());
    Ok(todos)
}

pub fn sort(todos: &mut [Todo], now: i64) {
    let tonight = day(now) + DAY;
    todos.sort_by_key(|t| {
        let group = t.group(now);
        let late = t.late_at().unwrap_or(i64::MAX);
        let starts = match group {
            Group::Overdue | Group::Now => 0,
            _ => t.after.unwrap_or(0),
        };
        (group, starts, late > tonight, t.priority, late, t.id)
    });
}

/// What happened in the last week, the latest first.
pub fn log(host: &Host, ws: &str) -> Result<Vec<Entry>> {
    let mut log = read_log(host.core(ws)?);
    log.reverse();
    Ok(log)
}

/// Adds `todo` under an id of its own, which it returns.
pub fn add(host: &Host, ws: &str, todo: Todo) -> Result<u32> {
    put(host.core(ws)?, todo)
}

/// [`add`], for a workspace no host knows yet.
pub fn put(w: &Workspace, mut todo: Todo) -> Result<u32> {
    open_unit(w, &todo)?;
    todo.tidy()?;
    let _lock = lock(w)?;
    let mut todos = read(w)?;
    push(w, &mut todos, todo);
    let id = todos.last().map_or(0, |t| t.id);
    write(w, todos)?;
    Ok(id)
}

pub fn edit(
    host: &Host,
    ws: &str,
    id: u32,
    change: impl FnOnce(&mut Todo) -> Result<()>,
) -> Result<()> {
    let w = host.core(ws)?;
    let _lock = lock(w)?;
    let mut todos = read(w)?;
    let i = find(&todos, id)?;
    let todo = &mut todos[i];
    let unit = todo.unit.clone();
    change(todo)?;
    if todo.unit != unit {
        open_unit(w, todo)?;
    }
    todo.tidy()?;
    write(w, todos)
}

/// The person is done with it: it leaves, or moves on to its next time. Of
/// what uplink does, that is only for one that failed.
pub fn done(host: &Host, ws: &str, id: u32) -> Result<()> {
    let w = host.core(ws)?;
    let _lock = lock(w)?;
    let mut todos = read(w)?;
    let i = find(&todos, id)?;
    let was = todos[i].clone();
    match was.owner() {
        Owner::You => {
            // Ticked early, it moves past the time it was ticked for.
            let past = time::now_ms().max(was.after.unwrap_or(0));
            if !todos[i].advance(past) {
                todos.remove(i);
            }
        }
        _ if !was.failed => bail!("uplink does {id} itself; `uplink todo rm {id}` drops it"),
        _ if was.repeat.is_some() => todos[i].failed = false,
        _ => drop(todos.remove(i)),
    }
    write(w, todos)?;
    note(w, was, What::Done, String::new())
}

/// Puts a todo back as it was before it was done or deleted: at `at` in the
/// log, or the last time.
pub fn undo(host: &Host, ws: &str, id: u32, at: Option<i64>) -> Result<()> {
    let w = host.core(ws)?;
    let _lock = lock(w)?;
    let mut log = read_log(w);
    let i = log
        .iter()
        .rposition(|e| {
            e.todo.id == id
                && matches!(e.what, What::Done | What::Deleted)
                && at.is_none_or(|at| e.at == at)
        })
        .with_context(|| format!("nothing to undo for {id}; `uplink todo log` lists the week"))?;
    let mut todos = read(w)?;
    todos.retain(|t| t.id != id);
    todos.push(log.remove(i).todo);
    write(w, todos)?;
    write_log(w, &log)
}

pub fn remove(host: &Host, ws: &str, id: u32) -> Result<()> {
    let w = host.core(ws)?;
    let _lock = lock(w)?;
    let mut todos = read(w)?;
    let i = find(&todos, id)?;
    let was = todos.remove(i);
    write(w, todos)?;
    note(w, was, What::Deleted, String::new())
}

// ===== trait impls =====

impl Plugin for Todos {
    fn id(&self) -> &'static str {
        ID
    }

    fn tick(&self, ws: &Workspace) -> bool {
        crate::run::pass(ws).unwrap_or_else(|e| {
            eprintln!("uplink: todo: {e:#}");
            false
        })
    }

    /// What failed is on the person until it runs clean or they say so.
    fn rows(&self, ws: &Workspace) -> Vec<Row> {
        let todos = match read(ws) {
            Ok(todos) => todos,
            Err(e) => return vec![row("file", "The todo list cannot be read", &e, None)],
        };
        let log = read_log(ws);
        todos
            .iter()
            .filter(|t| t.failed)
            .map(|t| {
                let last = log.iter().rfind(|e| e.todo.id == t.id);
                let why = last.and_then(|e| e.output.lines().last()).unwrap_or("");
                let title = format!("Failed: {}", t.title);
                row(&t.id.to_string(), &title, &why, last.map(|e| e.at))
            })
            .collect()
    }

    fn watches(&self) -> &[&'static str] {
        &[DIR]
    }

    fn skills(&self) -> &[(&'static str, &'static str)] {
        SKILLS
    }
}

// ===== private =====

/// Fails when `todo` names a unit that is not open. Only for a new name: a
/// todo outlives its unit.
fn open_unit(ws: &Workspace, todo: &Todo) -> Result<()> {
    match todo.unit.as_deref() {
        Some(slug) if slug != control::NAME => ws.unit(slug).map(drop)?,
        _ => {}
    }
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    todo: Vec<Todo>,
}

fn path(ws: &Workspace) -> PathBuf {
    ws.root().join(DIR).join(FILE)
}

pub(crate) fn internal(ws: &Workspace, file: &str) -> PathBuf {
    ws.root().join(INTERNAL).join(file)
}

pub(crate) fn lock(ws: &Workspace) -> Result<std::fs::File> {
    Ok(store::lock(&internal(ws, LOCK))?)
}

pub(crate) fn read(ws: &Workspace) -> Result<Vec<Todo>> {
    let path = path(ws);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file: File =
        toml::from_str(&store::read(&path)?).with_context(|| path.display().to_string())?;
    Ok(file.todo)
}

pub(crate) fn write(ws: &Workspace, todo: Vec<Todo>) -> Result<()> {
    Ok(store::write(&path(ws), &toml::to_string(&File { todo })?)?)
}

/// Appends `todo` under an id neither the list nor the log has.
pub(crate) fn push(ws: &Workspace, todos: &mut Vec<Todo>, mut todo: Todo) {
    let logged = read_log(ws).into_iter().map(|e| e.todo.id);
    let ids = todos.iter().map(|t| t.id).chain(logged);
    todo.id = ids.max().unwrap_or(0) + 1;
    todo.added = Some(time::now_ms());
    todos.push(todo);
}

pub(crate) fn read_log(ws: &Workspace) -> Vec<Entry> {
    store::read(&internal(ws, LOG))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write_log(ws: &Workspace, log: &[Entry]) -> Result<()> {
    Ok(store::write(
        &internal(ws, LOG),
        &serde_json::to_string(log)?,
    )?)
}

/// Logs what happened to `todo`, and lets go of what is over a week old.
pub(crate) fn note(ws: &Workspace, todo: Todo, what: What, output: String) -> Result<()> {
    let at = time::now_ms();
    let mut log = read_log(ws);
    log.retain(|e| at - e.at < KEEP);
    log.push(Entry {
        at,
        what,
        todo,
        output,
    });
    write_log(ws, &log)
}

pub(crate) fn find(todos: &[Todo], id: u32) -> Result<usize> {
    todos
        .iter()
        .position(|t| t.id == id)
        .with_context(|| format!("no todo {id}; `uplink todo ls` lists them"))
}

fn row(key: &str, title: &str, why: &impl std::fmt::Display, since: Option<i64>) -> Row {
    Row {
        id: format!("{ID}:{key}"),
        lane: Lane::YourTurn,
        title: title.into(),
        context: why.to_string(),
        detail: None,
        who: "you".into(),
        progress: None,
        since,
        asking: false,
        fresh: false,
        mark: None,
        live: false,
        working: false,
        week: false,
        pinned: false,
        kind: uplink_api::Kind::Failed,
        target: Target::Plugin {
            plugin: ID,
            key: "list".into(),
        },
    }
}

pub(crate) fn day(ms: i64) -> i64 {
    time::day_start_local(ms)
}

fn clock(ms: i64) -> String {
    let (_, _, _, h, m) = time::civil_local(ms);
    format!("{h:02}:{m:02}")
}

/// `17:00`, `tomorrow 09:00`, `Fri 09:00`, `12 Jan 09:00`.
fn moment(ms: i64, now: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let clock = clock(ms);
    match (day(ms) - day(now)) / DAY {
        0 => clock,
        1 => format!("tomorrow {clock}"),
        2..=6 => format!("{} {clock}", DAYS[time::weekday_local(ms) as usize]),
        _ => {
            let (_, month, day, ..) = time::civil_local(ms);
            format!("{day} {} {clock}", MONTHS[month as usize - 1])
        }
    }
}

/// The last day something repeats, and the time when it is not the whole day.
fn until(ms: i64, now: i64) -> String {
    match (moment(ms, now), clock(ms)) {
        (_, c) if c == "23:59" && day(ms) == day(now) => "tonight".into(),
        (m, c) if c == "23:59" => m.trim_end_matches(&c).trim_end().to_string(),
        (m, _) => m,
    }
}

mod stamp {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
    use uplink_api::core::time;

    pub fn serialize<S: Serializer>(ms: &Option<i64>, s: S) -> Result<S::Ok, S::Error> {
        ms.map(time::to_rfc3339).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        let raw = Option::<String>::deserialize(d)?;
        raw.map(|s| {
            time::from_rfc3339(&s).ok_or_else(|| D::Error::custom(format!("not a time: {s}")))
        })
        .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    /// Noon today, so nothing here crosses midnight.
    fn noon() -> i64 {
        time::day_start_local(time::now_ms()) + 12 * HOUR
    }

    fn todo(id: u32, after: Option<i64>, before: Option<i64>, priority: Priority) -> Todo {
        Todo {
            id,
            title: "t".into(),
            after,
            before,
            priority,
            ..Todo::default()
        }
    }

    #[test]
    fn the_list_runs_by_time_then_priority() {
        use Priority::{High, Low, Normal};
        let now = noon();
        let mut todos = vec![
            todo(1, Some(now + DAY), None, High),
            todo(2, None, None, Low),
            todo(3, None, Some(now + 3 * DAY), Normal),
            todo(4, None, None, High),
            todo(5, None, Some(now + HOUR), Low),
            todo(6, None, Some(now - HOUR), Normal),
            todo(7, Some(now + 5 * HOUR), Some(now + 8 * HOUR), Normal),
            todo(8, Some(now - HOUR), None, Normal),
            todo(10, Some(now - DAY), None, Normal),
            todo(9, Some(now + 30 * DAY), None, High),
        ];
        sort(&mut todos, now);
        let got: Vec<(u32, Group)> = todos.iter().map(|t| (t.id, t.group(now))).collect();
        assert_eq!(
            got,
            [
                (10, Group::Overdue),
                (6, Group::Overdue),
                (8, Group::Now),
                (5, Group::Now),
                (4, Group::Now),
                (3, Group::Now),
                (2, Group::Now),
                (7, Group::Today),
                (1, Group::Tomorrow),
                (9, Group::Later),
            ]
        );
    }

    #[test]
    fn a_todo_survives_the_file_and_cannot_end_before_it_starts() {
        let now = noon();
        let mut t = todo(3, Some(now), Some(now + HOUR), Priority::High);
        t.from = Some("@alex".into());
        let body = toml::to_string(&File {
            todo: vec![t.clone()],
        })
        .unwrap();
        assert_eq!(toml::from_str::<File>(&body).unwrap().todo, [t.clone()]);
        assert!(t.tidy().is_ok());
        t.before = Some(now - HOUR);
        assert!(t.tidy().is_err());
    }

    #[test]
    fn a_repeating_todo_keeps_its_window() {
        let now = noon();
        let mut t = todo(
            1,
            Some(now + 5 * HOUR),
            Some(now + 8 * HOUR),
            Priority::Normal,
        );
        t.every("day", now).unwrap();
        assert_eq!(t.repeat.as_deref(), Some("0 17 * * *"));
        assert_eq!(t.after, Some(now + 5 * HOUR));
        assert!(t.advance(now + 6 * HOUR));
        assert_eq!(t.after, Some(now + 5 * HOUR + DAY));
        assert_eq!(t.before, Some(now + 8 * HOUR + DAY));
        let at = t.after.unwrap();
        assert!(t.advance(at), "ticked early");
        assert_eq!(t.after, Some(at + DAY));
        assert!(t.every("blue moon", now).is_err());
    }

    #[test]
    fn a_repeat_can_end() {
        let now = noon();
        let mut t = todo(1, None, None, Priority::Normal);
        t.every("3h until tomorrow", now).unwrap();
        assert_eq!(t.repeats(now).unwrap(), "every 3h until tomorrow");
        assert!(t.advance(now + 30 * HOUR), "15:00 on the day it ends");
        assert!(!t.advance(now + 34 * HOUR), "past midnight");
        assert_eq!((t.repeat.clone(), t.until), (None, None));
        let fresh = |raw: &str| {
            let mut t = todo(1, None, None, Priority::Normal);
            t.every(raw, now).map(|()| t.repeats(now).unwrap())
        };
        assert_eq!(fresh("2h until 5pm").unwrap(), "every 2h until 17:00");
        assert!(fresh("6h until 5pm").is_err(), "ends before it starts");
        assert!(fresh("2h until whenever").is_err());
    }

    #[test]
    fn what_uplink_does_needs_a_time() {
        let now = noon();
        let mut t = todo(1, None, None, Priority::Normal);
        t.run = Some("true".into());
        assert!(t.tidy().is_err());
        t.after = Some(now);
        assert!(t.tidy().is_ok());
        t.tell = Some("hi".into());
        assert!(t.tidy().is_err(), "an agent or a command, not both");
    }

    #[test]
    fn a_link_is_a_web_address() {
        let link = |url: &str| {
            let mut t = todo(1, None, None, Priority::Normal);
            t.link = Some(url.into());
            t.tidy().is_ok()
        };
        assert!(link("https://acme.slack.com/archives/C1/p2"));
        assert!(!link("file:///Applications/Notes.app"));
    }
}
