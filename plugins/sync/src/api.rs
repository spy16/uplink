use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use uplink_api::core::time;
use uplink_api::{Event, Host, Plugin};

pub const ID: &str = "sync";
/// How often the loop looks for a workspace that is due.
const STEP: Duration = Duration::from_secs(15);
/// How often one that does not sync is looked at, and how long its changes may
/// wait before the status bar says so.
const LOOK: i64 = 30 * 60_000;
const WAIT: i64 = 3 * 86_400_000;

/// Each workspace's last pass, by name.
static STATES: Mutex<BTreeMap<String, State>> = Mutex::new(BTreeMap::new());

pub struct Sync;

#[derive(Debug, Clone, Default)]
pub struct State {
    pub running: bool,
    /// When the last clean pass ended, in ms.
    pub synced: Option<i64>,
    /// Why the last pass failed; a clean one clears it.
    pub error: Option<String>,
    /// How many files wait to be committed, and since when, in a workspace
    /// that does not sync: only once that is too long.
    pub waiting: Option<(usize, i64)>,
    started: i64,
}

impl Plugin for Sync {
    fn id(&self) -> &'static str {
        ID
    }

    fn start(&self, host: &Arc<Host>) {
        let host = host.clone();
        std::thread::spawn(move || {
            loop {
                let names: Vec<String> = host.each().map(|(n, _)| n.to_string()).collect();
                for name in &names {
                    if due(&host, name) {
                        run(&host, name);
                    } else if !on(&host, name) {
                        look(&host, name);
                    }
                }
                std::thread::sleep(STEP);
            }
        });
    }
}

pub fn state(ws: &str) -> State {
    STATES.lock().unwrap().get(ws).cloned().unwrap_or_default()
}

/// Whether `ws` syncs at all.
pub fn on(host: &Host, ws: &str) -> bool {
    host.core(ws)
        .is_ok_and(|w| !w.switched_off(ID) && w.sync_every().is_some())
}

/// A pass on its own thread, unless one is under way.
pub fn now(host: Arc<Host>, ws: String) {
    std::thread::spawn(move || run(&host, &ws));
}

fn due(host: &Host, ws: &str) -> bool {
    let Some(every) = host
        .core(ws)
        .ok()
        .filter(|w| !w.switched_off(ID))
        .and_then(|w| w.sync_every())
    else {
        return false;
    };
    let s = state(ws);
    !s.running && time::now_ms() - s.started >= every
}

/// Sees how long the changes of a workspace that does not sync wait.
fn look(host: &Host, ws: &str) {
    let Some(w) = host.core(ws).ok().filter(|w| !w.switched_off(ID)) else {
        return;
    };
    let now = time::now_ms();
    if now - state(ws).started < LOOK {
        return;
    }
    let waiting = w.uncommitted().filter(|(_, since)| now - since >= WAIT);
    let news = {
        let mut states = STATES.lock().unwrap();
        let s = states.entry(ws.to_string()).or_default();
        s.started = now;
        std::mem::replace(&mut s.waiting, waiting) != waiting
    };
    if news {
        host.publish(Event::Plugin {
            workspace: ws.to_string(),
            plugin: ID,
        });
    }
}

fn run(host: &Host, ws: &str) {
    {
        let mut states = STATES.lock().unwrap();
        let s = states.entry(ws.to_string()).or_default();
        if s.running {
            return;
        }
        s.running = true;
        s.started = time::now_ms();
    }
    let changed = || {
        host.publish(Event::Plugin {
            workspace: ws.to_string(),
            plugin: ID,
        })
    };
    changed();
    let result = host
        .core(ws)
        .map_err(|e| e.to_string())
        .and_then(|w| w.sync().map_err(|e| e.to_string()));
    {
        let mut states = STATES.lock().unwrap();
        let s = states.entry(ws.to_string()).or_default();
        s.running = false;
        match result {
            Ok(_) => {
                s.synced = Some(time::now_ms());
                s.error = None;
                s.waiting = None;
            }
            Err(e) => {
                eprintln!("uplink: {ws}: sync: {e}");
                s.error = Some(e);
            }
        }
    }
    changed();
}
