use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use uplink_api::core::workspace::INTERNAL;
use uplink_api::core::{Workspace, store, time, when};
use uplink_api::{Host, Plugin};

// ===== constants =====

pub const ID: &str = "todo";
const DIR: &str = ".uplink/todo";
const FILE: &str = "todo.toml";
const LOCK: &str = "todo.lock";
const SKILLS: &[(&str, &str)] = &[(
    "uplink-todo",
    include_str!("../assets/uplink-todo/SKILL.md"),
)];
const DAY: i64 = 86_400_000;
/// How long a done todo stays in the file.
const KEEP: i64 = 30 * DAY;
/// A deadline that names a day and no time is the end of the working day.
const DAY_ENDS: &str = "6pm";
/// The most words a time runs to: `tomorrow 9:30 am`.
const MOST_WORDS: usize = 3;

// ===== public types =====

pub struct Todos;

/// One thing the person has to do. Times are Unix milliseconds, RFC 3339 on
/// disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    pub id: u32,
    pub title: String,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub priority: Priority,
    /// It cannot be done before this.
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
    /// The unit it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, with = "stamp", skip_serializing_if = "Option::is_none")]
    pub added: Option<i64>,
    #[serde(default, with = "stamp", skip_serializing_if = "Option::is_none")]
    pub done: Option<i64>,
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

/// When a todo can be done, in the order the list shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Overdue,
    Now,
    /// Later today.
    Today,
    Tomorrow,
    /// Within seven days.
    Week,
    Later,
    Done,
}

// ===== public API =====

impl Todo {
    pub fn group(&self, now: i64) -> Group {
        let midnight = time::day_start_local(now);
        match (self.after, self.before) {
            _ if self.done.is_some() => Group::Done,
            (_, Some(before)) if before <= now => Group::Overdue,
            (Some(after), _) if after > now => match (after - midnight) / DAY {
                0 => Group::Today,
                1 => Group::Tomorrow,
                2..=6 => Group::Week,
                _ => Group::Later,
            },
            _ => Group::Now,
        }
    }

    /// `17:00 – 20:00`, `after Fri 09:00`, `by tomorrow 18:00`; empty for one
    /// with no times.
    pub fn when(&self, now: i64) -> String {
        match (self.after.filter(|a| *a > now), self.before) {
            (Some(a), Some(b)) if day(a) == day(b) => format!("{} – {}", moment(a, now), clock(b)),
            (Some(a), Some(b)) => format!("{} – {}", moment(a, now), moment(b, now)),
            (Some(a), None) => format!("after {}", moment(a, now)),
            (None, Some(b)) => format!("by {}", moment(b, now)),
            (None, None) => String::new(),
        }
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
            Group::Done => "Done",
        }
    }
}

/// Every todo in the order to do them: by group, then what is due today, then
/// by priority, then by time. Done ones are last, the latest first.
pub fn list(host: &Host, ws: &str) -> Result<Vec<Todo>> {
    let mut todos = read(host.core(ws)?)?;
    sort(&mut todos, time::now_ms());
    Ok(todos)
}

pub fn sort(todos: &mut [Todo], now: i64) {
    let tonight = time::day_start_local(now) + DAY;
    todos.sort_by_key(|t| {
        let group = t.group(now);
        let due = t.before.unwrap_or(i64::MAX);
        let starts = match group {
            Group::Today | Group::Tomorrow | Group::Week | Group::Later => t.after.unwrap_or(0),
            Group::Done => -t.done.unwrap_or(0),
            Group::Overdue | Group::Now => 0,
        };
        (group, starts, due >= tonight, t.priority, due, t.id)
    });
}

/// Adds `todo` under an id of its own, which it returns.
pub fn add(host: &Host, ws: &str, mut todo: Todo) -> Result<u32> {
    let w = host.core(ws)?;
    open_unit(w, &todo)?;
    todo.tidy()?;
    let _lock = lock(w)?;
    let mut todos = read(w)?;
    todo.id = todos.iter().map(|t| t.id).max().unwrap_or(0) + 1;
    todo.added = Some(time::now_ms());
    let id = todo.id;
    todos.push(todo);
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
    let todo = todos
        .iter_mut()
        .find(|t| t.id == id)
        .with_context(|| missing(id))?;
    let unit = todo.unit.clone();
    change(todo)?;
    if todo.unit != unit {
        open_unit(w, todo)?;
    }
    todo.tidy()?;
    write(w, todos)
}

pub fn set_done(host: &Host, ws: &str, id: u32, done: bool) -> Result<()> {
    edit(host, ws, id, |t| {
        t.done = done.then(time::now_ms);
        Ok(())
    })
}

pub fn remove(host: &Host, ws: &str, id: u32) -> Result<()> {
    let w = host.core(ws)?;
    let _lock = lock(w)?;
    let mut todos = read(w)?;
    let before = todos.len();
    todos.retain(|t| t.id != id);
    if todos.len() == before {
        bail!(missing(id));
    }
    write(w, todos)
}

/// A start: `5pm`, `tomorrow 9am`, `friday`, `2h`, RFC 3339; nothing for none.
pub fn start(raw: &str, now: i64) -> Result<Option<i64>> {
    when::parse(raw, now).map_err(anyhow::Error::msg)
}

/// A deadline, spelt like a start; a day alone is the end of it.
pub fn deadline(raw: &str, now: i64) -> Result<Option<i64>> {
    match when::parse(&format!("{} {DAY_ENDS}", raw.trim()), now) {
        Ok(Some(at)) if !raw.trim().is_empty() => Ok(Some(at)),
        _ => start(raw, now),
    }
}

/// A todo as typed on one line: `deploy mdp after 5pm before 8pm !high`.
/// `after`, `at` and `on` start it, `before` and `by` end it, when a time
/// follows; else they are words of the title.
pub fn parse(line: &str, now: i64) -> Todo {
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut todo = Todo::default();
    let mut title = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let word = words[i].to_lowercase();
        let rest = &words[i + 1..];
        i += 1;
        let found = match word.as_str() {
            "after" | "at" | "on" => leading(rest, |s| start(s, now)),
            "before" | "by" => leading(rest, |s| deadline(s, now)),
            w => {
                match w.strip_prefix('!').and_then(Priority::parse) {
                    Some(p) => todo.priority = p,
                    None => title.push(words[i - 1]),
                }
                continue;
            }
        };
        match found {
            Some((n, at)) => {
                match word.as_str() {
                    "before" | "by" => todo.before = Some(at),
                    _ => todo.after = Some(at),
                }
                i += n;
            }
            None => title.push(words[i - 1]),
        }
    }
    todo.kind = match title.first().map(|w| w.to_lowercase()).as_deref() {
        Some("review") => Kind::Review,
        Some("answer" | "reply" | "respond") => Kind::Answer,
        _ => Kind::Do,
    };
    todo.title = title.join(" ");
    todo
}

// ===== trait impls =====

impl Plugin for Todos {
    fn id(&self) -> &'static str {
        ID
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
    if let Some(slug) = &todo.unit {
        ws.unit(slug)?;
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

fn lock(ws: &Workspace) -> Result<std::fs::File> {
    Ok(store::lock(&ws.root().join(INTERNAL).join(LOCK))?)
}

fn read(ws: &Workspace) -> Result<Vec<Todo>> {
    let path = path(ws);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file: File =
        toml::from_str(&store::read(&path)?).with_context(|| path.display().to_string())?;
    Ok(file.todo)
}

fn write(ws: &Workspace, mut todo: Vec<Todo>) -> Result<()> {
    let now = time::now_ms();
    todo.retain(|t| t.done.is_none_or(|at| now - at < KEEP));
    Ok(store::write(&path(ws), &toml::to_string(&File { todo })?)?)
}

fn missing(id: u32) -> String {
    format!("no todo {id}; `uplink todo ls` lists them")
}

/// The longest run of leading words that `read` takes for a time, and it. A
/// bare number is not one: `on 2 pods`.
fn leading(words: &[&str], read: impl Fn(&str) -> Result<Option<i64>>) -> Option<(usize, i64)> {
    (1..=MOST_WORDS.min(words.len())).rev().find_map(|n| {
        let raw = words[..n].join(" ");
        if raw.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        Some((n, read(&raw).ok()??))
    })
}

fn day(ms: i64) -> i64 {
    time::day_start_local(ms)
}

fn clock(ms: i64) -> String {
    let (_, _, _, h, m) = time::civil_local(ms);
    format!("{h:02}:{m:02}")
}

/// `17:00`, `tomorrow 09:00`, `Fri 09:00`, `12 Jan 09:00`.
fn moment(ms: i64, now: i64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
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
            todo(9, Some(now + 30 * DAY), None, High),
        ];
        todos[7].done = Some(now);
        sort(&mut todos, now);
        let got: Vec<(u32, Group)> = todos.iter().map(|t| (t.id, t.group(now))).collect();
        assert_eq!(
            got,
            [
                (6, Group::Overdue),
                (5, Group::Now),
                (4, Group::Now),
                (3, Group::Now),
                (2, Group::Now),
                (7, Group::Today),
                (1, Group::Tomorrow),
                (9, Group::Later),
                (8, Group::Done),
            ]
        );
    }

    #[test]
    fn a_line_reads_as_a_todo() {
        let now = noon();
        let t = parse("Deploy mdp after 5pm before 8pm !high", now);
        assert_eq!(t.title, "Deploy mdp");
        assert_eq!(
            (t.after, t.before),
            (Some(now + 5 * HOUR), Some(now + 8 * HOUR))
        );
        assert_eq!((t.priority, t.kind), (Priority::High, Kind::Do));
        assert_eq!(t.when(now), "17:00 – 20:00");

        let t = parse("review mdp#12 by tomorrow", now);
        assert_eq!((t.title.as_str(), t.kind), ("review mdp#12", Kind::Review));
        assert_eq!(t.before, Some(now + DAY + 6 * HOUR));
        assert_eq!(t.when(now), "by tomorrow 18:00");

        let t = parse("look at the graph after the release on 2 pods", now);
        assert_eq!(t.title, "look at the graph after the release on 2 pods");
        assert_eq!((t.after, t.before), (None, None));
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
