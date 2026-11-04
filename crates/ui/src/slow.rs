//! Main-thread stalls, appended to `~/.uplink/logs/slow.log`: a probe that
//! notices any stall, and timers that name the section that caused one.

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::App;
use uplink_api::core::{config, time};

// ===== constants =====

/// One frame at 60 Hz.
const BUDGET: Duration = Duration::from_millis(16);
const PROBE_EVERY: Duration = Duration::from_millis(100);
/// Timers land on frame boundaries, so one frame late is not a stall.
const PROBE_BUDGET: Duration = Duration::from_millis(34);
const FILE: &str = "logs/slow.log";

// ===== public API =====

/// Runs `f`, logging it under `label` when it takes longer than a frame.
pub fn time<R>(label: &str, f: impl FnOnce() -> R) -> R {
    let started = Instant::now();
    let out = f();
    let took = started.elapsed();
    if took > BUDGET {
        log(took, label);
    }
    out
}

/// Starts the probe: a main-thread timer that logs how late it fires.
pub fn watch(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let asked = Instant::now();
            cx.background_executor().timer(PROBE_EVERY).await;
            let late = asked.elapsed().saturating_sub(PROBE_EVERY);
            if late > PROBE_BUDGET {
                log(late, "main thread blocked");
            }
        }
    })
    .detach();
}

// ===== private =====

fn log(took: Duration, label: &str) {
    let path = path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };
    let at = time::to_rfc3339(time::now_ms());
    let _ = writeln!(f, "{at}\t{:>5} ms\t{label}", took.as_millis());
}

fn path() -> PathBuf {
    config::base_path()
        .parent()
        .map_or_else(|| PathBuf::from(FILE), |dir| dir.join(FILE))
}
