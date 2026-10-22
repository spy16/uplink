//! The host's background threads, inside the app process: file watchers that
//! announce changes once they settle, and the tick that brings deferrals
//! back and gives each plugin its pass.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use uplink_core::transcript;
use uplink_core::workspace::UNITS;

use crate::{Event, Host};

/// A unit file is rewritten in a burst (hook, splice, save); one redraw.
const UNITS_SETTLE: Duration = Duration::from_millis(120);
/// Transcripts stream while an agent works; the activity line can lag.
const TRANSCRIPT_SETTLE: Duration = Duration::from_secs(1);

/// Keeps the watchers alive; dropping it stops them.
pub struct Runtime {
    _watchers: Vec<RecommendedWatcher>,
}

impl Runtime {
    pub fn start(host: Arc<Host>) -> Self {
        let mut watchers = Vec::new();
        let skills: Vec<_> = host
            .plugins()
            .iter()
            .flat_map(|p| p.skills().iter().copied())
            .collect();
        for (name, ws) in host.each() {
            // A workspace made by an older build still has that build's skills
            // and ignore lines.
            if let Err(e) = ws.ensure_skills(&skills).and_then(|_| ws.ensure_ignored()) {
                eprintln!("uplink: syncing {name}: {e}");
            }
            let units = ws.root().join(UNITS);
            watchers.extend(watch(
                &host,
                &units,
                None,
                UNITS_SETTLE,
                Event::Units(name.to_string()),
            ));
            if let Some(projects) = transcript::projects(ws.space()) {
                watchers.extend(watch(
                    &host,
                    &projects,
                    Some(transcript::folder(&units)),
                    TRANSCRIPT_SETTLE,
                    Event::Activity(name.to_string()),
                ));
            }
            for plugin in host.plugins() {
                for dir in plugin.watches() {
                    watchers.extend(watch(
                        &host,
                        &ws.root().join(dir),
                        None,
                        UNITS_SETTLE,
                        Event::Plugin {
                            workspace: name.to_string(),
                            plugin: plugin.id(),
                        },
                    ));
                }
            }
        }
        for plugin in host.plugins() {
            plugin.start(&host);
        }
        let every = host.config().tick_every();
        std::thread::spawn(move || {
            loop {
                tick(&host);
                std::thread::sleep(every);
            }
        });
        Self {
            _watchers: watchers,
        }
    }
}

/// One pass over every workspace. Run at start, so a deferral that came due
/// while the app was shut comes back on launch.
pub fn tick(host: &Host) {
    for (name, ws) in host.each() {
        if !ws.surface_due().is_empty() {
            host.publish(Event::Units(name.to_string()));
        }
        for plugin in host.plugins() {
            if plugin.tick(ws) {
                host.publish(Event::Plugin {
                    workspace: name.to_string(),
                    plugin: plugin.id(),
                });
            }
        }
    }
}

/// Publishes `event` once `dir` has been quiet for `settle` after a change.
/// `only` keeps events whose path contains it: Claude's projects folder holds
/// every project's transcripts, and only this workspace's units matter.
fn watch(
    host: &Arc<Host>,
    dir: &Path,
    only: Option<String>,
    settle: Duration,
    event: Event,
) -> Option<RecommendedWatcher> {
    let (tx, rx) = mpsc::channel::<()>();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(e) = res else { return };
        let relevant = only.as_deref().is_none_or(|only| {
            e.paths
                .iter()
                .any(|p: &PathBuf| p.to_string_lossy().contains(only))
        });
        if relevant {
            let _ = tx.send(());
        }
    })
    .ok()?;
    watcher.watch(dir, RecursiveMode::Recursive).ok()?;
    let host = host.clone();
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            while rx.recv_timeout(settle).is_ok() {}
            host.publish(event.clone());
        }
    });
    Some(watcher)
}
