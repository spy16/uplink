//! Each workspace's board, built off the main thread whenever its files
//! change. The board screen, the sidebar and the palette read it; none of
//! them builds one.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui::{App, BorrowAppContext, Global};
use uplink_api::Board;

use crate::{ctx, shell};

#[derive(Default)]
pub struct Boards(HashMap<String, Arc<Board>>);

impl Global for Boards {}

/// The board of the workspace on show; empty until its first build lands.
pub fn get(cx: &App) -> Arc<Board> {
    cx.try_global::<Boards>()
        .and_then(|b| b.0.get(&*ctx::workspace(cx)).cloned())
        .unwrap_or_default()
}

/// Builds every workspace's board, then a workspace's again after each burst
/// of its events.
pub fn install(cx: &mut App) {
    cx.set_global(Boards::default());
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
                    cx.update_global::<Boards, _>(|b, _| b.0.insert(ws.clone(), Arc::new(board)));
                    if *ctx::workspace(cx) == *ws {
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
