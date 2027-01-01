//! The core's screens: the board and a unit with its agent. Contributed
//! through [`UiPlugin`] like any plugin, but always on.

mod avatar;
mod board;
mod commands;
mod unit;

use gpui::{App, KeyBinding, Window, actions, prelude::*};
use gpui_kit::assets::IconName as AnyIcon;
use uplink_api::core::control;
use uplink_api::{Kind, Lane, Row, Target};

use crate::{
    AnyScreen, Command, Page, Route, UiPlugin, boards, ctx, fmt, navigate, switch_workspace,
    widgets,
};

pub use board::BoardScreen;
pub use unit::UnitScreen;

pub const ID: &str = "units";

actions!(
    units,
    [
        Open, NewUnit, NextOnYou, Defer, AddTask, Start, Close, Surface, ToggleWeek, NextFilter,
        FocusOnly, OpenPr1, OpenPr2, OpenPr3, OpenPr4
    ]
);

pub struct Core;

impl UiPlugin for Core {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        let board = boards::get(cx);
        let on_you = Some(board::count(&board, Lane::YourTurn));
        let mut pinned: Vec<&Row> = board
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .filter(|r| r.pinned && r.id != format!("unit:{}", control::NAME))
            .collect();
        pinned.sort_by(|a, b| a.id.cmp(&b.id));
        let mut out = vec![Page {
            route: board_route(),
            title: "Board".into(),
            icon: AnyIcon::Inbox,
            pinned: false,
            badge: on_you,
            live: None,
            alert: false,
        }];
        out.extend(pinned.into_iter().map(|r| Page {
            route: unit_route(r.id.trim_start_matches("unit:")),
            title: r.title.clone().into(),
            icon: AnyIcon::Folder,
            pinned: true,
            badge: (r.lane == Lane::YourTurn).then_some(1),
            live: Some(r.live),
            alert: false,
        }));
        out
    }

    fn open(&self, route: &Route, window: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        let path = route.path.as_ref();
        if path == "board" {
            return Some(Box::new(cx.new(|cx| BoardScreen::new(window, cx))));
        }
        let slug = path.strip_prefix("unit/")?.to_string();
        Some(Box::new(cx.new(|cx| UnitScreen::new(slug, window, cx))))
    }

    fn install(&self, cx: &mut App) {
        cx.on_action(|_: &NewUnit, cx| crate::in_window(cx, commands::new_unit));
        cx.on_action(|_: &NextOnYou, cx| crate::in_window(cx, next_on_you));
    }

    fn commands(&self, cx: &App) -> Vec<Command> {
        let mut out = vec![
            Command::new("Units", "New unit…", commands::new_unit)
                .key("⌘N")
                .icon(AnyIcon::Plus),
            Command::new("Units", "Next on you", next_on_you)
                .key("⌘⇧J")
                .icon(AnyIcon::ArrowRight),
        ];
        out.extend(rows(cx, |r| r.lane != Lane::Deferred, "Open"));
        let host = ctx::host(cx);
        let here = ctx::workspace(cx);
        for ws in host.workspaces().into_iter().filter(|w| *w.name != *here) {
            let name = ws.name.clone();
            out.push(
                Command::new(
                    "Workspaces",
                    format!("Switch to {name}"),
                    move |window, cx| switch_workspace(name.clone().into(), window, cx),
                )
                .icon(AnyIcon::ChevronsUpDown),
            );
        }
        out
    }

    fn search(&self, prefix: char, cx: &App) -> Vec<Command> {
        match prefix {
            '>' => rows(
                cx,
                |r| r.lane != Lane::Deferred && r.kind == Kind::Unit,
                "Unit",
            ),
            '#' => rows(cx, |r| r.lane == Lane::Deferred, "Deferred"),
            _ => Vec::new(),
        }
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        vec![
            KeyBinding::new("enter", Open, Some("Board && !Input")),
            KeyBinding::new("d", Defer, Some("Board && !Input")),
            KeyBinding::new("t", AddTask, Some("Board && !Input")),
            KeyBinding::new("s", Start, Some("Board && !Input")),
            KeyBinding::new("x", Close, Some("Board && !Input")),
            KeyBinding::new("u", Surface, Some("Board && !Input")),
            KeyBinding::new("f", NextFilter, Some("Board && !Input")),
            KeyBinding::new("p", ToggleWeek, Some("Board && !Input")),
            KeyBinding::new("shift-f", FocusOnly, Some("Board && !Input")),
            KeyBinding::new("1", OpenPr1, Some("Board && !Input")),
            KeyBinding::new("2", OpenPr2, Some("Board && !Input")),
            KeyBinding::new("3", OpenPr3, Some("Board && !Input")),
            KeyBinding::new("4", OpenPr4, Some("Board && !Input")),
            KeyBinding::new("cmd-n", NewUnit, Some("Shell")),
            KeyBinding::new("cmd-shift-j", NextOnYou, None),
            KeyBinding::new("cmd-enter", unit::StartAgent, Some("Unit")),
            KeyBinding::new("ctrl-1", unit::AgentTab, Some("Unit")),
            KeyBinding::new("ctrl-2", unit::ShellTab, Some("Unit")),
        ]
    }
}

/// The board's rows that `keep` keeps, each opening its item. A deferred one
/// says when it comes back.
fn rows(cx: &App, keep: impl Fn(&Row) -> bool, group: &'static str) -> Vec<Command> {
    boards::get(cx)
        .sections
        .iter()
        .flat_map(|s| &s.rows)
        .filter(|r| keep(r))
        .cloned()
        .map(|row| {
            let target = row.target.clone();
            let icon = match row.kind {
                Kind::Unit => AnyIcon::Terminal,
                Kind::Pr => AnyIcon::GitPullRequest,
                Kind::Ready => AnyIcon::CircleCheck,
                Kind::Failed => AnyIcon::TriangleAlert,
            };
            let command = Command::new(group, row.title, move |window, cx| {
                open_target(&target, window, cx)
            })
            .icon(icon);
            if row.lane == Lane::Deferred {
                command.aside(row.since.map_or("indefinitely".into(), fmt::ago))
            } else {
                command.lane(row.lane)
            }
        })
        .collect()
}

/// The first unit on you, opened.
/// Opens the row on you after the one it last opened, so a row that stays
/// first does not hold it. In focus mode, only units pinned for the week.
fn next_on_you(window: &mut Window, cx: &mut App) {
    let board = boards::get(cx);
    let focus = focus_only(cx);
    let rows: Vec<&Row> = board
        .sections
        .iter()
        .filter(|s| focus || s.lane == Lane::YourTurn)
        .flat_map(|s| &s.rows)
        .filter(|r| !r.working && (!focus || r.week))
        .collect();
    let last = cx.try_global::<Jumped>().and_then(|j| j.0.as_deref());
    let at = last
        .and_then(|id| rows.iter().position(|r| r.id == id))
        .map_or(0, |i| (i + 1) % rows.len());
    let Some(row) = rows.get(at) else {
        return;
    };
    let target = row.target.clone();
    cx.set_global(Jumped(Some(row.id.clone())));
    open_target(&target, window, cx);
}

/// The board shows only the units pinned for the week.
pub(super) fn focus_only(cx: &App) -> bool {
    cx.try_global::<Focused>().is_some_and(|f| f.0)
}

/// Shows a board row's item.
pub fn open_target(target: &Target, window: &mut Window, cx: &mut App) {
    match target {
        Target::Unit(slug) => navigate(unit_route(slug), window, cx),
        Target::Plugin { plugin, key } => navigate(Route::new(plugin, key.clone()), window, cx),
    }
}

pub fn board_route() -> Route {
    Route::new(ID, "board")
}

/// A unit's title, if it is on the board.
pub fn unit_title(slug: &str, cx: &App) -> Option<gpui::SharedString> {
    let id = format!("unit:{slug}");
    let board = boards::get(cx);
    let mut rows = board.sections.iter().flat_map(|s| &s.rows);
    rows.find(|r| r.id == id).map(|r| r.title.clone().into())
}

/// A unit's sign, `size` px square: the emoji its title starts with, else its
/// creature, still.
pub fn blip(slug: &str, size: f32, cx: &App) -> gpui::AnyElement {
    match unit_title(slug, cx)
        .as_deref()
        .and_then(widgets::split_emoji)
    {
        Some((sign, _)) => widgets::emoji(sign, size).into_any_element(),
        None => avatar::blob(slug, size, None, false, cx),
    }
}

/// Where a unit's page lives.
pub fn unit_route(slug: &str) -> Route {
    Route::new(ID, format!("unit/{slug}"))
}

/// The unit a route is the page of.
pub fn slug_of(route: &Route) -> Option<&str> {
    (route.plugin == ID)
        .then(|| route.path.strip_prefix("unit/"))
        .flatten()
}

/// The row [`next_on_you`] last opened.
struct Jumped(Option<String>);

impl gpui::Global for Jumped {}

struct Focused(bool);

impl gpui::Global for Focused {}

fn toggle_focus_only(cx: &mut App) {
    let on = !focus_only(cx);
    cx.set_global(Focused(on));
}
