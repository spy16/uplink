use anyhow::Result;
use uplink_api::core::schedule::Schedule;
use uplink_api::core::{Workspace, time};
use uplink_api::{Host, Kind, Lane, Plugin, Row, Target};

pub const ID: &str = "schedules";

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
}

impl Plugin for Schedules {
    fn id(&self) -> &'static str {
        ID
    }

    fn tick(&self, ws: &Workspace) -> bool {
        ws.run_schedules().is_ok_and(|fired| !fired.is_empty())
    }

    /// A failed run stays on you until the entry runs clean.
    fn rows(&self, ws: &Workspace) -> Vec<Row> {
        views(ws)
            .into_iter()
            .filter(|s| s.enabled && s.ok == Some(false))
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
                pinned: false,
                kind: Kind::Failed,
                target: Target::Plugin {
                    plugin: ID,
                    key: "list".into(),
                },
            })
            .collect()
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
    })?;
    Ok(entry.key())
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
                key,
                title: s.title,
                when: s.crontab,
                command: s.command,
                enabled: s.enabled,
            }
        })
        .collect()
}
