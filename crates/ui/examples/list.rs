//! Spike 2: `uplink_ui::list::List` with 500 rows in five lanes, rebuilt from
//! a changed snapshot ten times a second.
//!
//! `cargo run -p uplink-ui --example list`. Keys: j/k, g/G, `/` to type a
//! filter, Esc to clear it. Stats go to stderr once a second.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Context, Entity, KeyBinding, KeyDownEvent, Render, SharedString, Task,
    Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};
use uplink_ui::list::{List, Row, Section, SelectFirst, SelectLast, SelectNext, SelectPrev};

const ROWS: u32 = 500;
const TICK: Duration = Duration::from_millis(100);
const LANES: [&str; 5] = ["Your turn", "Working", "Owed", "Deferred", "Pinned"];

actions!(spike, [Filter]);

#[derive(Clone)]
struct Unit {
    id: u32,
    title: SharedString,
    activity: SharedString,
}

struct Shell {
    lanes: Vec<Vec<Unit>>,
    query: Option<String>,
    list: Entity<List<Unit>>,
    rng: u64,
    ticks: u32,
    tick_cost: Duration,
    _ticker: Task<()>,
}

impl Shell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut lanes = vec![Vec::new(); LANES.len()];
        for id in 0..ROWS {
            lanes[id as usize % LANES.len()].push(Unit {
                id,
                title: format!("unit-{id:03} · candle gap on resume").into(),
                activity: "idle".into(),
            });
        }
        let list = cx.new(|cx| List::new(px(30.), cx));
        window.focus(&list.read(cx).focus_handle(), cx);
        let ticker = cx.spawn(async move |this, cx| {
            let mut report = Instant::now();
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    return;
                }
                if report.elapsed() >= Duration::from_secs(1) {
                    report = Instant::now();
                    let _ = this.update(cx, |this, cx| {
                        eprintln!(
                            "ticks={} avg_tick={:?} selected={:?}",
                            this.ticks,
                            this.tick_cost / this.ticks.max(1),
                            this.list.read(cx).selected(),
                        );
                        this.ticks = 0;
                        this.tick_cost = Duration::ZERO;
                    });
                }
            }
        });
        let mut shell = Self {
            lanes,
            query: None,
            list,
            rng: 0x9e37_79b9_7f4a_7c15,
            ticks: 0,
            tick_cost: Duration::ZERO,
            _ticker: ticker,
        };
        shell.publish(cx);
        shell
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let start = Instant::now();
        self.churn();
        self.publish(cx);
        self.ticks += 1;
        self.tick_cost += start.elapsed();
    }

    /// One snapshot's worth of change: activity lines, lane moves, a reorder.
    fn churn(&mut self) {
        for _ in 0..20 {
            let lane = self.rand(LANES.len());
            if let Some(n) = self.lanes[lane].len().checked_sub(1) {
                let ix = self.rand(n + 1);
                let run = self.rand(1000);
                self.lanes[lane][ix].activity = format!("Bash · cargo test #{run}").into();
            }
        }
        for _ in 0..3 {
            let (from, to) = (self.rand(LANES.len()), self.rand(LANES.len()));
            if self.lanes[from].is_empty() {
                continue;
            }
            let ix = self.rand(self.lanes[from].len());
            let row = self.lanes[from].remove(ix);
            let at = self.rand(self.lanes[to].len() + 1);
            self.lanes[to].insert(at, row);
        }
        if self.lanes[0].len() > 1 {
            let (a, b) = (
                self.rand(self.lanes[0].len()),
                self.rand(self.lanes[0].len()),
            );
            self.lanes[0].swap(a, b);
        }
    }

    fn publish(&mut self, cx: &mut Context<Self>) {
        let query = self.query.clone().unwrap_or_default();
        let sections = LANES
            .iter()
            .zip(&self.lanes)
            .map(|(title, lane)| Section {
                title: (*title).into(),
                rows: lane
                    .iter()
                    .filter(|u| u.title.contains(query.as_str()))
                    .cloned()
                    .collect(),
            })
            .collect();
        self.list
            .update(cx, |list, cx| list.set_sections(sections, cx));
    }

    fn rand(&mut self, n: usize) -> usize {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % n as u64) as usize
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.query.as_mut() else {
            return;
        };
        match event.keystroke.key.as_str() {
            "escape" => self.query = None,
            "backspace" => {
                query.pop();
            }
            _ => match event.keystroke.key_char.as_deref() {
                Some(text) => query.push_str(text),
                None => return,
            },
        }
        cx.stop_propagation();
        self.publish(cx);
        cx.notify();
    }
}

impl Row for Unit {
    type Id = u32;

    fn id(&self) -> u32 {
        self.id
    }

    fn render(&self, selected: bool, _: &mut Window, _: &mut App) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .when(selected, |el| el.bg(rgb(0x2f3542)))
            .child(div().w(px(320.)).child(self.title.clone()))
            .child(div().opacity(0.6).child(self.activity.clone()))
            .into_any_element()
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let context = if self.query.is_some() {
            "Board filtering"
        } else {
            "Board"
        };
        div()
            .key_context(context)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &Filter, _, cx| {
                this.query = Some(String::new());
                cx.notify();
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1f22))
            .text_color(rgb(0xd4d4d8))
            .text_sm()
            .when_some(self.query.clone(), |el, q| {
                el.child(div().px_2().py_1().bg(rgb(0x2b2d31)).child(format!("/{q}")))
            })
            .child(div().flex_1().min_h_0().child(self.list.clone()))
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        let unless_filtering = Some("List && !filtering");
        cx.bind_keys([
            KeyBinding::new("j", SelectNext, unless_filtering),
            KeyBinding::new("k", SelectPrev, unless_filtering),
            KeyBinding::new("down", SelectNext, Some("List")),
            KeyBinding::new("up", SelectPrev, Some("List")),
            KeyBinding::new("g", SelectFirst, unless_filtering),
            KeyBinding::new("shift-g", SelectLast, unless_filtering),
            KeyBinding::new("/", Filter, unless_filtering),
        ]);
        let bounds = Bounds::centered(None, size(px(900.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Shell::new(window, cx)),
        )
        .expect("open window");
        cx.activate(true);
    });
}
