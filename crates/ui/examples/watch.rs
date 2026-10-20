//! Spike 3: `notify` watchers on several directories, each settling after its
//! own quiet period, with the result drawn in a window.
//!
//! `cargo run -p uplink-ui --example watch -- <label>=<dir>=<settle_ms> …`
//!
//! A file named `t-<unix_ms>` written into a watched directory is a probe: the
//! log reports how long after that timestamp the settle fired and the window
//! drew it.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    App, AppContext, Bounds, Context, Render, SharedString, Window, WindowBounds, WindowOptions,
    div, prelude::*, px, rgb, size,
};
use notify::{RecursiveMode, Watcher};

struct Watch {
    label: SharedString,
    dir: PathBuf,
    settle: Duration,
    events: u64,
    settles: u64,
    files: usize,
    /// Probe timestamp of the last settle, until a frame has drawn it.
    unshown_probe: Option<u128>,
}

struct Shell {
    watches: Vec<Watch>,
    _watchers: Vec<notify::RecommendedWatcher>,
}

impl Shell {
    fn new(specs: Vec<(String, PathBuf, Duration)>, cx: &mut Context<Self>) -> Self {
        let mut watches = Vec::new();
        let mut watchers = Vec::new();
        for (ix, (label, dir, settle)) in specs.into_iter().enumerate() {
            let (tx, rx) = async_channel::unbounded::<(Instant, u128)>();
            let mut watcher =
                notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                    if res.is_ok() {
                        let _ = tx.send_blocking((Instant::now(), now_ms()));
                    }
                })
                .expect("watcher");
            watcher
                .watch(&dir, RecursiveMode::Recursive)
                .unwrap_or_else(|e| panic!("watch {}: {e}", dir.display()));
            watchers.push(watcher);
            cx.spawn(async move |this, cx| {
                while let Ok((mut last, first_ms)) = rx.recv().await {
                    let mut events = 1;
                    // Settled once `settle` has passed since the latest event.
                    loop {
                        cx.background_executor()
                            .timer(settle.saturating_sub(last.elapsed()))
                            .await;
                        let before = events;
                        while let Ok((at, _)) = rx.try_recv() {
                            last = at;
                            events += 1;
                        }
                        if events == before && last.elapsed() >= settle {
                            break;
                        }
                    }
                    let ok = this.update(cx, |shell, cx| {
                        let w = &mut shell.watches[ix];
                        w.events += events;
                        w.settles += 1;
                        let names = list(&w.dir);
                        w.files = names.len();
                        w.unshown_probe = names
                            .iter()
                            .filter_map(|n| n.strip_prefix("t-")?.parse().ok())
                            .max();
                        if let Some(ts) = w.unshown_probe {
                            eprintln!(
                                "{} first event {}ms after probe",
                                w.label,
                                first_ms.saturating_sub(ts)
                            );
                            eprintln!(
                                "{} settled {}ms after probe ({events} events)",
                                w.label,
                                now_ms() - ts
                            );
                        }
                        cx.notify();
                    });
                    if ok.is_err() {
                        return;
                    }
                }
            })
            .detach();
            watches.push(Watch {
                files: list(&dir).len(),
                label: label.into(),
                dir,
                settle,
                events: 0,
                settles: 0,
                unshown_probe: None,
            });
        }
        Self {
            watches,
            _watchers: watchers,
        }
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        for w in &mut self.watches {
            if let Some(ts) = w.unshown_probe.take() {
                eprintln!("{} drawn {}ms after probe", w.label, now_ms() - ts);
            }
        }
        div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .bg(rgb(0x1e1f22))
            .text_color(rgb(0xd4d4d8))
            .font_family("Menlo")
            .text_sm()
            .children(self.watches.iter().map(|w| {
                format!(
                    "{:<10} settle {:>5?}  events {:>6}  settles {:>4}  files {:>4}  {}",
                    w.label,
                    w.settle,
                    w.events,
                    w.settles,
                    w.files,
                    w.dir.display()
                )
            }))
    }
}

fn list(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn main() {
    let specs: Vec<_> = std::env::args()
        .skip(1)
        .map(|arg| {
            let mut parts = arg.splitn(3, '=');
            let (Some(label), Some(dir), Some(ms)) = (parts.next(), parts.next(), parts.next())
            else {
                panic!("expected <label>=<dir>=<settle_ms>, got {arg}");
            };
            let ms = ms.parse().expect("settle_ms");
            (
                label.to_owned(),
                PathBuf::from(dir),
                Duration::from_millis(ms),
            )
        })
        .collect();
    let started = Instant::now();
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1100.), px(420.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|cx| Shell::new(specs, cx)),
        )
        .expect("open window");
        cx.activate(true);
        eprintln!("watching after {:?}", started.elapsed());
    });
}
