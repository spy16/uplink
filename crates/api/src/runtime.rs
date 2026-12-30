//! The host's background threads, inside the app process: file watchers that
//! announce changes once they settle, the tick that brings deferrals back and
//! gives each plugin its pass, and the one loop that asks GitHub.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use uplink_core::store;
use uplink_core::workspace::UNITS;

use crate::{Event, Host};

/// A unit file is rewritten in a burst (hook, splice, save); one redraw.
const UNITS_SETTLE: Duration = Duration::from_millis(120);
/// Transcripts stream while an agent works; the activity line can lag.
const TRANSCRIPT_SETTLE: Duration = Duration::from_secs(1);
/// How often the GitHub loop checks whether a workspace is due a poll and
/// whether a unit can take its waiting feedback.
const GITHUB_STEP: Duration = Duration::from_secs(5);
/// The longest a failing poll waits before it tries again.
const GITHUB_BACKOFF: Duration = Duration::from_secs(600);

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
            // A workspace made by an older build, or for another agent, still
            // has that build's skills and ignore lines.
            let synced = ws
                .ensure_skills(&skills)
                .and_then(|_| ws.ensure_ignored())
                .and_then(|_| ws.instruct());
            if let Err(e) = synced {
                eprintln!("uplink: syncing {name}: {e}");
            }
            let units = ws.root().join(UNITS);
            let real = std::fs::canonicalize(&units).unwrap_or_else(|_| units.clone());
            let workspace = name.to_string();
            let dir = units.clone();
            watchers.extend(watch(
                &host,
                &dir,
                UNITS_SETTLE,
                move |p| Some(first(p, &real).or_else(|| first(p, &units))),
                move |slugs| Event::Units {
                    workspace: workspace.clone(),
                    slugs,
                },
            ));
            if let Some(transcripts) = ws.agent().transcripts(ws.space()) {
                let units = ws.root().join(UNITS);
                let agent = ws.agent().clone();
                let workspace = name.to_string();
                watchers.extend(watch(
                    &host,
                    &transcripts,
                    TRANSCRIPT_SETTLE,
                    move |p| Some(Some(agent.unit_of(p, &units)?)),
                    move |slugs| Event::Activity {
                        workspace: workspace.clone(),
                        slugs,
                    },
                ));
            }
            for plugin in host.plugins() {
                for dir in plugin.watches() {
                    let dir = ws.root().join(dir);
                    // A folder that is not there cannot be watched.
                    let _ = store::mkdir(&dir);
                    let event = Event::Plugin {
                        workspace: name.to_string(),
                        plugin: plugin.id(),
                    };
                    watchers.extend(watch(
                        &host,
                        &dir,
                        UNITS_SETTLE,
                        |_| Some(None),
                        move |_| event.clone(),
                    ));
                }
            }
        }
        for plugin in host.plugins() {
            plugin.start(&host);
        }
        github(host.clone());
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
        ws.settle_asking();
        let due = ws.surface_due();
        if !due.is_empty() {
            host.publish(Event::Units {
                workspace: name.to_string(),
                slugs: due.into_iter().map(|u| u.slug).collect(),
            });
        }
        for plugin in host.plugins().iter().filter(|p| !ws.switched_off(p.id())) {
            if plugin.tick(ws) {
                host.publish(Event::Plugin {
                    workspace: name.to_string(),
                    plugin: plugin.id(),
                });
            }
        }
    }
}

/// Polls GitHub for each workspace as its rate-limit budget allows, backing
/// off while it fails, and hands each unit its PR feedback once it can take
/// it.
fn github(host: Arc<Host>) {
    std::thread::spawn(move || {
        let mut failing: HashMap<String, (Instant, Duration)> = HashMap::new();
        loop {
            for (name, ws) in host.each() {
                let waiting = failing
                    .get(name)
                    .is_some_and(|(until, _)| Instant::now() < *until);
                if !waiting {
                    match ws.refresh_github(false) {
                        Ok((changed, events)) => {
                            failing.remove(name);
                            for event in events {
                                host.publish(Event::Github {
                                    workspace: name.to_string(),
                                    event,
                                });
                            }
                            if changed {
                                host.publish(Event::Prs {
                                    workspace: name.to_string(),
                                });
                            }
                        }
                        Err(e) => {
                            let wait = failing
                                .get(name)
                                .map_or(GITHUB_STEP * 3, |(_, w)| (*w * 2).min(GITHUB_BACKOFF));
                            eprintln!(
                                "uplink: {name}: GitHub: {e}; next try in {}s",
                                wait.as_secs()
                            );
                            failing.insert(name.to_string(), (Instant::now() + wait, wait));
                        }
                    }
                }
                if let Err(e) = ws.deliver_feedback() {
                    eprintln!("uplink: {name}: news for agents: {e}");
                }
            }
            std::thread::sleep(GITHUB_STEP);
        }
    });
}

/// Publishes an event once `dir` has been quiet for `settle` after a change.
/// `unit` says what a changed path is: `None` when it is not this watcher's
/// (Claude's projects folder holds every project's transcripts), else the
/// unit it belongs to, if any. `event` is made from the units seen.
fn watch(
    host: &Arc<Host>,
    dir: &Path,
    settle: Duration,
    unit: impl Fn(&Path) -> Option<Option<String>> + Send + 'static,
    event: impl Fn(Vec<String>) -> Event + Send + 'static,
) -> Option<RecommendedWatcher> {
    let (tx, rx) = mpsc::channel::<Option<String>>();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(e) = res else { return };
        for slug in e.paths.iter().filter_map(|p| unit(p)) {
            let _ = tx.send(slug);
        }
    })
    .ok()?;
    watcher.watch(dir, RecursiveMode::Recursive).ok()?;
    let host = host.clone();
    std::thread::spawn(move || {
        while let Ok(slug) = rx.recv() {
            let mut slugs: BTreeSet<String> = slug.into_iter().collect();
            while let Ok(slug) = rx.recv_timeout(settle) {
                slugs.extend(slug);
            }
            host.publish(event(slugs.into_iter().collect()));
        }
    });
    Some(watcher)
}

/// The first component of `path` under `dir`.
fn first(path: &Path, dir: &Path) -> Option<String> {
    let rest = path.strip_prefix(dir).ok()?;
    Some(rest.components().next()?.as_os_str().to_str()?.to_string())
}
