//! The core's screens: the board and a unit with its agent. Contributed
//! through [`UiPlugin`] like any plugin, but always on.

mod board;
mod commands;
mod unit;

use gpui::{App, KeyBinding, Window, actions, prelude::*};
use gpui_kit::assets::IconName as AnyIcon;
use gpui_kit::component::IconName;
use uplink_api::{Kind, Lane, Row, Target};

use crate::{AnyScreen, Command, Page, Route, UiPlugin, ctx, fmt, navigate, switch_workspace};

pub use board::BoardScreen;
pub use unit::UnitScreen;

pub const ID: &str = "units";

actions!(
    units,
    [
        Open, NewUnit, NextOnYou, Defer, AddTask, Start, Close, Surface, LeftSide, RightSide
    ]
);

pub struct Core;

impl UiPlugin for Core {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        let on_you = ctx::host(cx)
            .units(&ctx::workspace(cx))
            .map(|u| u.board().count(Lane::YourTurn))
            .ok();
        vec![Page {
            route: board_route(),
            title: "Board".into(),
            icon: IconName::Inbox,
            pinned: false,
            badge: on_you,
            live: None,
        }]
    }

    fn open(&self, route: &Route, window: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        let path = route.path.as_ref();
        if path == "board" {
            return Some(Box::new(cx.new(|cx| BoardScreen::new(window, cx))));
        }
        let slug = path.strip_prefix("unit/")?.to_string();
        Some(Box::new(cx.new(|cx| UnitScreen::new(slug, cx))))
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
            KeyBinding::new("h", LeftSide, Some("Board && !Input")),
            KeyBinding::new("left", LeftSide, Some("Board && !Input")),
            KeyBinding::new("l", RightSide, Some("Board && !Input")),
            KeyBinding::new("right", RightSide, Some("Board && !Input")),
            KeyBinding::new("cmd-n", NewUnit, None),
            KeyBinding::new("cmd-shift-j", NextOnYou, None),
            KeyBinding::new("cmd-enter", unit::StartAgent, Some("Unit")),
            KeyBinding::new("ctrl-1", unit::AgentTab, Some("Unit")),
            KeyBinding::new("ctrl-2", unit::BriefTab, Some("Unit")),
            KeyBinding::new("ctrl-3", unit::ShellTab, Some("Unit")),
            KeyBinding::new("j", unit::NextTask, Some("UnitBrief")),
            KeyBinding::new("k", unit::PrevTask, Some("UnitBrief")),
            KeyBinding::new("down", unit::NextTask, Some("UnitBrief")),
            KeyBinding::new("up", unit::PrevTask, Some("UnitBrief")),
            KeyBinding::new("space", unit::ToggleTask, Some("UnitBrief")),
            KeyBinding::new("t", unit::AddTask, Some("UnitBrief")),
        ]
    }
}

/// The board's rows that `keep` keeps, each opening its item. A deferred one
/// says when it comes back.
fn rows(cx: &App, keep: impl Fn(&Row) -> bool, group: &'static str) -> Vec<Command> {
    let host = ctx::host(cx);
    let Ok(units) = host.units(&ctx::workspace(cx)) else {
        return Vec::new();
    };
    units
        .board()
        .sections
        .into_iter()
        .flat_map(|s| s.rows)
        .filter(|r| keep(r))
        .map(|row| {
            let target = row.target.clone();
            let icon = match row.kind {
                Kind::Unit => AnyIcon::Terminal,
                Kind::Pr => AnyIcon::GitPullRequest,
                Kind::Ready => AnyIcon::CircleCheck,
                Kind::Failed => AnyIcon::TriangleAlert,
            };
            let command = Command::new(group, row.title, move |window, cx| match &target {
                Target::Unit(slug) => navigate(unit_route(slug), window, cx),
                Target::Plugin { plugin, key } => {
                    navigate(Route::new(plugin, key.clone()), window, cx)
                }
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
fn next_on_you(window: &mut Window, cx: &mut App) {
    let host = ctx::host(cx);
    let Ok(units) = host.units(&ctx::workspace(cx)) else {
        return;
    };
    let board = units.board();
    let next = board
        .sections
        .iter()
        .find(|s| s.lane == Lane::YourTurn)
        .and_then(|s| s.rows.first())
        .map(|r| r.target.clone());
    match next {
        Some(Target::Unit(slug)) => navigate(unit_route(&slug), window, cx),
        Some(Target::Plugin { plugin, key }) => navigate(Route::new(plugin, key), window, cx),
        None => {}
    }
}

pub fn board_route() -> Route {
    Route::new(ID, "board")
}

/// Where a unit's page lives.
pub fn unit_route(slug: &str) -> Route {
    Route::new(ID, format!("unit/{slug}"))
}
