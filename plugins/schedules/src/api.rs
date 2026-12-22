use anyhow::Result;
use uplink_api::core::schedule::Schedule;
use uplink_api::core::{Workspace, time};
use uplink_api::{Event, Host, Kind, Lane, Plugin, Row, Target};

pub const ID: &str = "schedules";
/// The route key of the reminders page.
pub const REMINDERS: &str = "reminders";

pub struct Schedules;

#[derive(Debug, Clone)]
pub struct ScheduleView {
    pub key: String,
    pub title: String,
    /// `30 9 * * 1-5`, `@every 1h`, `@ts <RFC3339>`.
    pub when: String,
    pub command: String,
    pub enabled: bool,
    /// Enabled, but its unit is closed or gone.
    pub inert: bool,
    pub next: Option<i64>,
    pub last: Option<i64>,
    pub ok: Option<bool>,
    pub output: String,
    pub remind: bool,
    /// When it rang, until you mark it done.
    pub rang: Option<i64>,
    pub unit: Option<String>,
}

impl Plugin for Schedules {
    fn id(&self) -> &'static str {
        ID
    }

    fn tick(&self, ws: &Workspace) -> bool {
        ws.run_schedules().is_ok_and(|fired| !fired.is_empty())
    }

    /// A failed run stays on you until the entry runs clean; a reminder
    /// that rang, until you mark it done.
    fn rows(&self, ws: &Workspace) -> Vec<Row> {
        let views = views(ws);
        let rang = views.iter().filter(|s| s.rang.is_some()).map(|s| Row {
            id: format!("{ID}:{}", s.key),
            lane: Lane::YourTurn,
            title: s.title.clone(),
            context: s
                .unit
                .as_ref()
                .map_or("Reminder".into(), |u| format!("Reminder · {u}")),
            detail: None,
            who: "you".into(),
            progress: None,
            since: s.rang,
            asking: false,
            fresh: true,
            mark: None,
            live: false,
            working: false,
            week: false,
            kind: Kind::Reminder,
            target: Target::Plugin {
                plugin: ID,
                key: REMINDERS.into(),
            },
        });
        let failed = views
            .iter()
            .filter(|s| s.enabled && !s.remind && s.ok == Some(false))
            .map(|s| Row {
                id: format!("{ID}:{}", s.key),
                lane: Lane::YourTurn,
                title: format!("Schedule failed: {}", s.title),
                context: s.output.lines().last().unwrap_or("").to_string(),
                detail: None,
                who: "you".into(),
                progress: None,
                since: s.last,
                asking: false,
                fresh: false,
                mark: None,
                live: false,
                working: false,
                week: false,
                kind: Kind::Failed,
                target: Target::Plugin {
                    plugin: ID,
                    key: "list".into(),
                },
            });
        rang.chain(failed).collect()
    }
}

pub fn list(host: &Host, ws: &str) -> Result<Vec<ScheduleView>> {
    Ok(views(host.core(ws)?))
}

pub fn set_enabled(host: &Host, ws: &str, key: &str, on: bool) -> Result<()> {
    host.core(ws)?.set_enabled(key, on)?;
    Ok(())
}

/// Adds an entry running `command`, scoped to `unit` when given; its key.
pub fn add(
    host: &Host,
    ws: &str,
    title: &str,
    when: &str,
    command: &str,
    unit: Option<&str>,
) -> Result<String> {
    let entry = host.core(ws)?.add_schedule(Schedule {
        title: title.trim().to_string(),
        crontab: when.trim().to_string(),
        command: command.to_string(),
        enabled: true,
        unit: unit.map(str::to_string),
        fired_at: None,
        remind: false,
    })?;
    Ok(entry.key())
}

/// Adds a reminder ringing `text` at `when`, about `unit` when given; its key.
pub fn remind(host: &Host, ws: &str, when: &str, text: &str, unit: Option<&str>) -> Result<String> {
    let entry = host.core(ws)?.add_schedule(Schedule {
        title: text.trim().to_string(),
        crontab: when.trim().to_string(),
        command: String::new(),
        enabled: true,
        unit: unit.map(str::to_string),
        fired_at: None,
        remind: true,
    })?;
    Ok(entry.key())
}

/// Marks a reminder that rang as done.
pub fn done(host: &Host, ws: &str, key: &str) -> Result<()> {
    host.core(ws)?.done_reminder(key)?;
    host.publish(Event::Plugin {
        workspace: ws.to_string(),
        plugin: ID,
    });
    Ok(())
}

pub fn remove(host: &Host, ws: &str, key: &str) -> Result<()> {
    host.core(ws)?.remove_schedule(key)?;
    Ok(())
}

/// Runs an entry now, whatever its schedule; whether it succeeded.
pub fn run_now(host: &Host, ws: &str, key: &str) -> Result<bool> {
    Ok(host.core(ws)?.run_now(key)?)
}

fn views(ws: &Workspace) -> Vec<ScheduleView> {
    let states = ws.run_states();
    let now = time::now_ms();
    ws.schedules()
        .into_iter()
        .map(|s| {
            let key = s.key();
            let state = states.get(&key);
            let last = state.and_then(|st| st.last_run);
            ScheduleView {
                inert: ws.inert(&s),
                next: s.enabled.then(|| s.next_run(last, now)).flatten(),
                last,
                ok: state.and_then(|st| st.ok),
                output: state.map(|st| st.output.clone()).unwrap_or_default(),
                remind: s.remind,
                rang: state.and_then(|st| st.rang),
                unit: s.unit,
                key,
                title: s.title,
                when: s.crontab,
                command: s.command,
                enabled: s.enabled,
            }
        })
        .collect()
}
