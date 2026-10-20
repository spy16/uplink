//! Spike 2: a gpui-component `List` of 500 rows in five lanes, rebuilt from a
//! changed snapshot ten times a second, with selection kept by row id.
//!
//! `cargo run -p uplink-ui --example list`. Keys: j/k, g/G, `/` to filter,
//! Esc to leave the filter. Stats go to stderr once a second.

use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, Bounds, Context, Entity, KeyBinding, ParentElement, Render, ScrollStrategy,
    SharedString, Styled, Task, Window, WindowBounds, WindowOptions, actions, div, prelude::*, px,
    size,
};
use gpui_component::{
    ActiveTheme, IndexPath, Root, h_flex,
    list::{List, ListDelegate, ListItem, ListState},
    v_flex,
};

const ROWS: usize = 500;
const TICK: Duration = Duration::from_millis(100);
const LANES: [&str; 5] = ["Your turn", "Working", "Owed", "Deferred", "Pinned"];

actions!(spike, [First, Last, Search]);

#[derive(Clone)]
struct Row {
    id: u32,
    title: SharedString,
    context: SharedString,
}

struct Board {
    /// The full snapshot, per lane, in display order.
    lanes: Vec<Vec<Row>>,
    /// `lanes` filtered by `query`; what the list shows.
    shown: Vec<Vec<Row>>,
    query: String,
    selected: Option<IndexPath>,
    selected_id: Option<u32>,
    rng: u64,
    stats: Stats,
}

#[derive(Default)]
struct Stats {
    ticks: u32,
    tick_cost: Duration,
    items_rendered: u32,
    lost_selection: u32,
}

struct Shell {
    list: Entity<ListState<Board>>,
    _ticker: Task<()>,
}

impl Board {
    fn new() -> Self {
        let mut lanes = vec![Vec::new(); LANES.len()];
        for id in 0..ROWS as u32 {
            lanes[id as usize % LANES.len()].push(Row {
                id,
                title: format!("unit-{id:03} · candle gap on resume").into(),
                context: "idle".into(),
            });
        }
        let mut board = Self {
            shown: Vec::new(),
            lanes,
            query: String::new(),
            selected: None,
            selected_id: None,
            rng: 0x9e37_79b9_7f4a_7c15,
            stats: Stats::default(),
        };
        board.refilter();
        board
    }

    fn rand(&mut self, n: usize) -> usize {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % n as u64) as usize
    }

    /// One snapshot's worth of change: activity lines, lane moves, reorders.
    fn churn(&mut self) {
        for _ in 0..20 {
            let lane = self.rand(LANES.len());
            if self.lanes[lane].is_empty() {
                continue;
            }
            let ix = self.rand(self.lanes[lane].len());
            let n = self.rand(1000);
            self.lanes[lane][ix].context = format!("Bash · cargo test #{n}").into();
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
        let len = self.lanes[0].len();
        if len > 1 {
            let (a, b) = (self.rand(len), self.rand(len));
            self.lanes[0].swap(a, b);
        }
        self.refilter();
    }

    fn refilter(&mut self) {
        let q = self.query.to_lowercase();
        self.shown = self
            .lanes
            .iter()
            .map(|lane| {
                lane.iter()
                    .filter(|r| q.is_empty() || r.title.to_lowercase().contains(&q))
                    .cloned()
                    .collect()
            })
            .collect();
    }

    fn path_of(&self, id: u32) -> Option<IndexPath> {
        self.shown.iter().enumerate().find_map(|(section, lane)| {
            lane.iter()
                .position(|r| r.id == id)
                .map(|row| IndexPath::new(row).section(section))
        })
    }

    fn row_at(&self, ix: IndexPath) -> Option<&Row> {
        self.shown.get(ix.section)?.get(ix.row)
    }
}

impl Shell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| ListState::new(Board::new(), window, cx));
        list.update(cx, |list, cx| list.focus(window, cx));
        let ticker = cx.spawn_in(window, {
            let list = list.clone();
            async move |_, cx| {
                let mut last_report = Instant::now();
                loop {
                    cx.background_executor().timer(TICK).await;
                    let ok = list.update_in(cx, |list, window, cx| {
                        let start = Instant::now();
                        let board = list.delegate_mut();
                        board.churn();
                        let path = board.selected_id.and_then(|id| board.path_of(id));
                        let lost = match (path, board.selected_id) {
                            (Some(p), Some(id)) => board.row_at(p).map(|r| r.id) != Some(id),
                            _ => false,
                        };
                        board.stats.lost_selection += lost as u32;
                        let moved = path != list.selected_index();
                        list.set_selected_index(path, window, cx);
                        if let Some(path) = path.filter(|_| moved) {
                            list.scroll_to_item(path, ScrollStrategy::Nearest, window, cx);
                        }
                        let board = list.delegate_mut();
                        board.stats.ticks += 1;
                        board.stats.tick_cost += start.elapsed();
                        cx.notify();
                    });
                    if ok.is_err() {
                        return;
                    }
                    if last_report.elapsed() >= Duration::from_secs(1) {
                        last_report = Instant::now();
                        list.update(cx, |list, _| {
                            let board = list.delegate_mut();
                            let s = std::mem::take(&mut board.stats);
                            eprintln!(
                                "ticks={} avg_tick={:?} items_rendered={} lost_selection={} selected={:?}",
                                s.ticks,
                                s.tick_cost / s.ticks.max(1),
                                s.items_rendered,
                                s.lost_selection,
                                board.selected_id.map(|id| (id, board.path_of(id))),
                            );
                        });
                    }
                }
            }
        });
        Self {
            list,
            _ticker: ticker,
        }
    }

    fn select_edge(&mut self, last: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            let board = list.delegate();
            let mut lanes = board
                .shown
                .iter()
                .enumerate()
                .filter(|(_, l)| !l.is_empty());
            let path = if last {
                lanes
                    .next_back()
                    .map(|(s, l)| IndexPath::new(l.len() - 1).section(s))
            } else {
                lanes.map(|(s, _)| IndexPath::new(0).section(s)).next()
            };
            list.set_selected_index(path, window, cx);
            list.scroll_to_selected_item(window, cx);
        });
    }
}

impl ListDelegate for Board {
    type Item = ListItem;

    fn sections_count(&self, _: &App) -> usize {
        LANES.len()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.shown[section].len()
    }

    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        self.query = query.to_owned();
        self.refilter();
        Task::ready(())
    }

    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        Some(
            h_flex()
                .px_2()
                .pt_2()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "{} · {}",
                    LANES[section],
                    self.shown[section].len()
                )),
        )
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        self.stats.items_rendered += 1;
        let row = self.row_at(ix)?;
        Some(
            ListItem::new(ix).selected(self.selected == Some(ix)).child(
                h_flex()
                    .gap_3()
                    .child(div().w(px(320.)).child(row.title.clone()))
                    .child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child(row.context.clone()),
                    ),
            ),
        )
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix;
        self.selected_id = ix.and_then(|ix| self.row_at(ix)).map(|r| r.id);
        cx.notify();
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("Board")
            .size_full()
            .bg(cx.theme().background)
            .on_action(
                cx.listener(|this, _: &First, window, cx| this.select_edge(false, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Last, window, cx| this.select_edge(true, window, cx)))
            .on_action(cx.listener(|this, _: &Search, window, cx| {
                this.list.update(cx, |list, cx| {
                    list.set_searchable(true, cx);
                    list.focus(window, cx);
                });
            }))
            .child(List::new(&self.list).flex_1())
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_component::init(cx);
        cx.bind_keys([
            KeyBinding::new("j", gpui_base::actions::SelectDown, Some("List && !Input")),
            KeyBinding::new("k", gpui_base::actions::SelectUp, Some("List && !Input")),
            KeyBinding::new("g", First, Some("Board && !Input")),
            KeyBinding::new("shift-g", Last, Some("Board && !Input")),
            KeyBinding::new("/", Search, Some("Board && !Input")),
        ]);
        let bounds = Bounds::centered(None, size(px(900.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| {
                let shell = cx.new(|cx| Shell::new(window, cx));
                cx.new(|cx| Root::new(shell, window, cx))
            },
        )
        .expect("open window");
        cx.activate(true);
    });
}
