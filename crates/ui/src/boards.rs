//! Each workspace's board, built off the main thread whenever its files
//! change. The board screen, the sidebar and the palette read it; none of
//! them builds one.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui::{App, BorrowAppContext, Global, SystemNotification, SystemNotificationAction};
use uplink_api::{Board, Event, Kind, Row, Target};

use crate::{Route, ctx, shell};

/// The system notification's button that marks a reminder done.
const DONE: &str = "done";

#[derive(Default)]
pub struct Boards(HashMap<String, Arc<Board>>);

impl Global for Boards {}

/// The board of the workspace on show; empty until its first build lands.
pub fn get(cx: &App) -> Arc<Board> {
    cx.try_global::<Boards>()
        .and_then(|b| b.0.get(&*ctx::workspace(cx)).cloned())
        .unwrap_or_default()
}

/// Reminders that rang and wait on you, in every workspace, oldest first:
/// each with its workspace's name.
pub fn reminders(cx: &App) -> Vec<(String, Row)> {
    let Some(boards) = cx.try_global::<Boards>() else {
        return Vec::new();
    };
    let mut out: Vec<(String, Row)> = boards
        .0
        .iter()
        .flat_map(|(ws, b)| rung(b).map(move |r| (ws.clone(), r.clone())))
        .collect();
    out.sort_by_key(|(_, r)| r.since);
    out.dedup_by(|a, b| a.0 == b.0 && a.1.id == b.1.id);
    out
}

/// Marks reminder `row` of workspace `ws` done, off the main thread.
pub fn done(ws: String, row: &Row, cx: &mut App) {
    let Target::Plugin { plugin, .. } = row.target else {
        return;
    };
    cx.dismiss_system_notification(&tag(&ws, &row.id));
    let key = row
        .id
        .strip_prefix(&format!("{plugin}:"))
        .unwrap_or(&row.id)
        .to_string();
    let host = ctx::host(cx);
    cx.background_executor()
        .spawn(async move {
            match host.core(&ws).map(|w| w.done_reminder(&key)) {
                Ok(Ok(())) => host.publish(Event::Plugin {
                    workspace: ws,
                    plugin,
                }),
                Ok(Err(e)) => eprintln!("uplink: {ws}: reminder {key}: {e}"),
                Err(e) => eprintln!("uplink: {ws}: {e}"),
            }
        })
        .detach();
}

/// Opens the page reminder `row` of workspace `ws` belongs to, in front.
pub fn open(ws: String, row: &Row, cx: &mut App) {
    let Target::Plugin { plugin, key } = &row.target else {
        return;
    };
    let route = Route::new(plugin, key.clone());
    cx.activate(true);
    let Some(window) = cx.windows().into_iter().next() else {
        return;
    };
    let _ = window.update(cx, |_, window, cx| {
        window.activate_window();
        shell::switch_workspace(ws.into(), window, cx);
        shell::navigate(route, window, cx);
    });
}

/// Builds every workspace's board, then a workspace's again after each burst
/// of its events. A reminder that starts ringing posts a system notification.
pub fn install(cx: &mut App) {
    cx.set_global(Boards::default());
    cx.on_system_notification_response(|response, cx| {
        let Some((ws, row)) = reminders(cx)
            .into_iter()
            .find(|(ws, r)| tag(ws, &r.id) == *response.tag)
        else {
            return;
        };
        match response.action_id.as_deref() {
            Some(DONE) => done(ws, &row, cx),
            _ => open(ws, &row, cx),
        }
    });
    let host = ctx::host(cx);
    let rx = host.subscribe();
    let mut due: BTreeSet<String> = host.workspaces().into_iter().map(|w| w.name).collect();
    cx.spawn(async move |cx| {
        loop {
            for ws in std::mem::take(&mut due) {
                let (h, name) = (host.clone(), ws.clone());
                let built = cx
                    .background_executor()
                    .spawn(async move { h.units(&name).map(|u| u.board()) })
                    .await;
                let Ok(board) = built else { continue };
                cx.update(|cx| {
                    let before: BTreeSet<String> = cx
                        .try_global::<Boards>()
                        .and_then(|b| b.0.get(&ws))
                        .map(|b| rung(b).map(|r| r.id.clone()).collect())
                        .unwrap_or_default();
                    let mut after = BTreeSet::new();
                    for r in rung(&board) {
                        if after.insert(r.id.clone()) && !before.contains(&r.id) {
                            notify(&ws, r, cx);
                        }
                    }
                    let changed = before != after;
                    cx.update_global::<Boards, _>(|b, _| b.0.insert(ws.clone(), Arc::new(board)));
                    if changed || *ctx::workspace(cx) == *ws {
                        shell::refresh_pages(cx);
                    }
                });
            }
            let Ok(event) = rx.recv().await else { break };
            due.insert(event.workspace().to_string());
            while let Ok(event) = rx.try_recv() {
                due.insert(event.workspace().to_string());
            }
        }
    })
    .detach();
}

fn rung(board: &Board) -> impl Iterator<Item = &Row> {
    board
        .sections
        .iter()
        .flat_map(|s| &s.rows)
        .filter(|r| r.kind == Kind::Reminder)
}

fn notify(ws: &str, row: &Row, cx: &App) {
    cx.show_system_notification(SystemNotification {
        tag: tag(ws, &row.id).into(),
        title: row.title.clone().into(),
        body: format!("{} · {ws}", row.context).into(),
        actions: vec![SystemNotificationAction {
            id: DONE.into(),
            label: "Done".into(),
        }],
    });
}

fn tag(ws: &str, id: &str) -> String {
    format!("{ws}/{id}")
}
