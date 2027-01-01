//! What uplink does itself, when it is due: telling a unit's agent, and
//! running a command.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use uplink_api::core::schedule::{LATE_MS, Spec, late_marker};
use uplink_api::core::unit::State;
use uplink_api::core::workspace::UNITS;
use uplink_api::core::{Workspace, control, spawn, store, time};
use uplink_api::{Event, Host};

use crate::api::{self, ID, Owner, Todo, What};

/// Where schedules were before they were todos.
const SCHEDULES: &str = "schedules.toml";
/// The most of a command's output that the log keeps, in bytes.
const TAIL: usize = 2000;

/// Does every agent's and system's todo that is due; whether there was any.
/// One that was missed while the app was shut happens once, now.
pub(crate) fn pass(ws: &Workspace) -> Result<bool> {
    let imported = import(ws)?;
    let now = time::now_ms();
    // Under the lock, so a folder that cannot be written stops it here, and
    // not after it has done something it cannot take off the list.
    let due: Vec<Todo> = {
        let _lock = api::lock(ws)?;
        let mut todos = api::read(ws)?;
        todos.retain(|t| due(t, now));
        todos
    };
    for todo in &due {
        perform(ws, todo)?;
    }
    Ok(imported || !due.is_empty())
}

/// Does an agent's or the system's todo now, whatever its time; whether it
/// went well.
pub fn run_now(host: &Host, ws: &str, id: u32) -> Result<bool> {
    let w = host.core(ws)?;
    let mut todos = api::read(w)?;
    let todo = todos.remove(api::find(&todos, id)?);
    if todo.owner() == Owner::You {
        bail!("{id} is the person's to do");
    }
    let what = perform(w, &todo)?;
    host.publish(Event::Plugin {
        workspace: ws.to_string(),
        plugin: ID,
    });
    Ok(what != What::Failed)
}

fn due(todo: &Todo, now: i64) -> bool {
    todo.owner() != Owner::You
        && todo.after.is_some_and(|at| at <= now)
        && (!todo.failed || todo.repeat.is_some())
}

/// Does `todo` and logs how it went. It leaves the list, or moves on to its
/// next time; one that failed and does not repeat stays, for the person.
fn perform(ws: &Workspace, todo: &Todo) -> Result<What> {
    let (what, output) = act(ws, todo);
    let _lock = api::lock(ws)?;
    let mut todos = api::read(ws)?;
    // One the person moved while it ran keeps its new time.
    let same = |t: &Todo| t.id == todo.id && t.after == todo.after;
    if let Some(i) = todos.iter().position(same) {
        todos[i].failed = what == What::Failed;
        let stays = what != What::Skipped && todos[i].advance(time::now_ms());
        if !stays && !todos[i].failed {
            todos.remove(i);
        }
        api::write(ws, todos)?;
    }
    api::note(ws, todo.clone(), what, output)?;
    Ok(what)
}

fn act(ws: &Workspace, todo: &Todo) -> (What, String) {
    let slug = todo.unit.as_deref();
    if let Some(slug) = slug
        && slug != control::NAME
        && ws.unit(slug).map_or(true, |u| u.state() == State::Closed)
    {
        return (What::Skipped, format!("{slug} is closed"));
    }
    let now = time::now_ms();
    // One that was missed happens late, but not once it is over.
    if todo.repeat.is_some() && todo.until.is_some_and(|at| at + LATE_MS < now) {
        return (
            What::Skipped,
            "it ended before uplink was open again".into(),
        );
    }
    if let Some(text) = &todo.tell {
        let text = late_marker(text, todo.after.unwrap_or(now), now);
        let told = match slug {
            Some(slug) if slug != control::NAME => ws.prompt(slug, &text),
            _ => ws.tell_control(&text),
        };
        return match told {
            Ok(()) => (What::Told, String::new()),
            Err(e) => (What::Failed, e.to_string()),
        };
    }
    let dir = slug.map_or(ws.root().to_path_buf(), |s| ws.root().join(UNITS).join(s));
    match shell(ws, todo.run.as_deref().unwrap_or_default(), dir) {
        Ok((true, out)) => (What::Ran, out),
        Ok((false, out)) => (What::Failed, out),
        Err(e) => (What::Failed, format!("{e:#}")),
    }
}

/// Whether `command` succeeded, and the end of what it printed.
fn shell(ws: &Workspace, command: &str, dir: PathBuf) -> Result<(bool, String)> {
    let out = spawn::command("sh", &ws.space().env)
        .args(["-c", command])
        .current_dir(&dir)
        .env("UPLINK_WORKSPACE", ws.root())
        .output()
        .with_context(|| dir.display().to_string())?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    let text = text.trim();
    let mut cut = text.len().saturating_sub(TAIL);
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    Ok((out.status.success(), text[cut..].to_string()))
}

/// Takes the timers still to come from an older build's `schedules.toml`,
/// which it keeps as `schedules.toml.old`.
fn import(ws: &Workspace) -> Result<bool> {
    #[derive(Deserialize)]
    struct Old {
        #[serde(default)]
        schedule: Vec<Schedule>,
    }
    let path = api::internal(ws, SCHEDULES);
    if !path.exists() {
        return Ok(false);
    }
    let old: Old =
        toml::from_str(&store::read(&path)?).with_context(|| path.display().to_string())?;
    let _lock = api::lock(ws)?;
    let mut todos = api::read(ws)?;
    for s in old.schedule {
        if let Some(todo) = s.todo(time::now_ms()) {
            api::push(ws, &mut todos, todo);
        }
    }
    api::write(ws, todos)?;
    std::fs::rename(&path, path.with_extension("toml.old"))?;
    Ok(true)
}

#[derive(Deserialize)]
struct Schedule {
    title: String,
    crontab: String,
    command: String,
    enabled: Option<bool>,
    unit: Option<String>,
    fired_at: Option<String>,
}

impl Schedule {
    /// None for one that is off, has fired or cannot be read.
    fn todo(self, now: i64) -> Option<Todo> {
        if self.enabled == Some(false) || self.fired_at.is_some() {
            return None;
        }
        let mut todo = Todo {
            title: self.title,
            unit: self.unit,
            ..Todo::default()
        };
        match Spec::parse(&self.crontab)? {
            Spec::At(at) => todo.after = Some(at),
            _ => todo.every(&self.crontab, now).ok()?,
        }
        match sent(&self.command) {
            Some((slug, text)) => (todo.unit, todo.tell) = (Some(slug), Some(text)),
            None => todo.run = Some(self.command),
        }
        Some(todo)
    }
}

/// The unit and the text of `uplink send <unit> '<text>'`, as `uplink sched`
/// quoted it.
fn sent(command: &str) -> Option<(String, String)> {
    let (slug, text) = command
        .trim()
        .strip_prefix("uplink send ")?
        .split_once(' ')?;
    let text = text.trim().strip_prefix('\'')?.strip_suffix('\'')?;
    let parts: Vec<&str> = text.split(r"'\''").collect();
    let one = !parts.iter().any(|p| p.contains('\''));
    one.then(|| (slug.to_string(), parts.join("'")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    struct Space(PathBuf);

    impl Space {
        fn new(name: &str) -> (Self, Workspace) {
            let root =
                std::env::temp_dir().join(format!("uplink-todo-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&root).ok();
            let ws = Workspace::create(&root).unwrap();
            (Self(root), ws)
        }
    }

    impl Drop for Space {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn put(ws: &Workspace, todo: Todo) -> u32 {
        let mut todos = api::read(ws).unwrap();
        api::push(ws, &mut todos, todo);
        let id = todos.last().unwrap().id;
        api::write(ws, todos).unwrap();
        id
    }

    fn command(run: &str, repeat: Option<&str>) -> Todo {
        Todo {
            title: run.into(),
            run: Some(run.into()),
            after: Some(time::now_ms() - HOUR),
            repeat: repeat.map(str::to_string),
            ..Todo::default()
        }
    }

    #[test]
    fn a_command_runs_once_and_leaves_and_a_failed_one_stays() {
        let (_space, ws) = Space::new("run");
        put(&ws, command("echo hello", None));
        let bad = put(&ws, command("echo why >&2; false", None));
        let mine = put(
            &ws,
            Todo {
                title: "mine".into(),
                after: Some(time::now_ms() - HOUR),
                ..Todo::default()
            },
        );
        assert!(pass(&ws).unwrap());
        let left = api::read(&ws).unwrap();
        assert_eq!(left.iter().map(|t| t.id).collect::<Vec<_>>(), [bad, mine]);
        assert!(left[0].failed && !left[1].failed);
        let log = api::read_log(&ws);
        let got: Vec<_> = log.iter().map(|e| (e.what, e.output.as_str())).collect();
        assert_eq!(got, [(What::Ran, "hello"), (What::Failed, "why")]);
        assert!(!pass(&ws).unwrap(), "it does not run again by itself");
    }

    #[test]
    fn a_repeating_one_moves_on_and_catches_up_once() {
        let (_space, ws) = Space::new("repeat");
        let mut todo = command("false", Some("@every 2m"));
        todo.after = Some(time::now_ms() - 24 * HOUR);
        put(&ws, todo);
        assert!(pass(&ws).unwrap());
        assert!(!pass(&ws).unwrap());
        let left = api::read(&ws).unwrap();
        assert!(left[0].failed);
        assert!(left[0].after.unwrap() > time::now_ms());
        assert_eq!(api::read_log(&ws).len(), 1);
    }

    #[test]
    fn what_is_for_a_closed_unit_is_dropped() {
        let (_space, ws) = Space::new("closed");
        let mut todo = command("true", Some("@every 1h"));
        (todo.run, todo.tell) = (None, Some("check".into()));
        todo.unit = Some("gone".into());
        put(&ws, todo);
        assert!(pass(&ws).unwrap());
        assert!(api::read(&ws).unwrap().is_empty());
        assert_eq!(api::read_log(&ws)[0].what, What::Skipped);
    }

    #[test]
    fn an_older_builds_schedules_come_over_once() {
        let (_space, ws) = Space::new("import");
        let path = api::internal(&ws, SCHEDULES);
        let body = r#"
[[schedule]]
title = "Digest"
crontab = "0 17 * * 5"
command = "uplink send control 'what'\\''s new'"

[[schedule]]
title = "Ping"
crontab = "@ts 2099-01-01T00:00:00Z"
command = "uplink slack notify hi"
unit = "x"

[[schedule]]
title = "Fired"
crontab = "@ts 2020-01-01T00:00:00Z"
command = "false"
fired_at = "2020-01-01T00:00:01Z"

[[schedule]]
title = "Off"
crontab = "@every 1h"
command = "false"
enabled = false
"#;
        std::fs::write(&path, body).unwrap();
        assert!(import(&ws).unwrap());
        assert!(!import(&ws).unwrap());
        assert!(!path.exists() && path.with_extension("toml.old").exists());
        let got = api::read(&ws).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].tell.as_deref(), Some("what's new"));
        assert_eq!(got[0].unit.as_deref(), Some("control"));
        assert_eq!(got[0].repeat.as_deref(), Some("0 17 * * 5"));
        assert!(got[0].after.unwrap() > time::now_ms());
        assert_eq!(got[1].run.as_deref(), Some("uplink slack notify hi"));
        assert_eq!(got[1].owner(), Owner::System);
    }
}
