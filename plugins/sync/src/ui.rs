use gpui::{App, Window};
use uplink_api::Event;
use uplink_api::core::time;
use uplink_ui::appearance;
use uplink_ui::{AnyScreen, Command, Route, Status, UiPlugin, ctx, fmt};

use crate::api::{self, ID};

const HOW: &str = "⌘K → Sync with git now commits them, and pushes when there is a remote. \
                   `[git] sync = \"15m\"` in .uplink/config.toml does it by itself.";

pub struct SyncUi;

impl UiPlugin for SyncUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn status(&self, cx: &App) -> Vec<Status> {
        let ws = ctx::workspace(cx);
        let a = appearance::get(cx);
        let s = api::state(&ws);
        let route = Route::new(ID, "now");
        if !api::on(&ctx::host(cx), &ws) && s.synced.is_none() && !s.running && s.error.is_none() {
            let Some((files, since)) = s.waiting else {
                return Vec::new();
            };
            let files = match files {
                1 => "1 file".to_string(),
                n => format!("{n} files"),
            };
            return vec![Status {
                text: format!("{files} not in git for {}", fmt::ago(since)).into(),
                color: a.base.status.warn.color.0,
                working: false,
                route,
            }];
        }
        let (text, color) = match (&s.error, s.synced) {
            _ if s.running => ("Syncing git".to_string(), a.base.status.working.color.0),
            (Some(e), _) => (
                format!("Git sync failed: {e}"),
                a.base.status.danger.color.0,
            ),
            (None, Some(at)) => {
                let (_, _, _, h, m) = time::civil_local(at);
                (
                    format!("Git synced {h:02}:{m:02}"),
                    a.base.status.ok.color.0,
                )
            }
            (None, None) => ("Git not synced".to_string(), a.base.text.tertiary.0),
        };
        vec![Status {
            text: text.into(),
            color,
            working: s.running,
            route,
        }]
    }

    /// The status's click: a pass now, and nowhere to go. In a workspace that
    /// does not sync it only says how to.
    fn open(&self, _: &Route, window: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        let (host, ws) = (ctx::host(cx), ctx::workspace(cx));
        if api::on(&host, &ws) {
            api::now(host, ws.to_string());
            return None;
        }
        uplink_ui::toast(HOW, window, cx);
        None
    }

    fn commands(&self, cx: &App) -> Vec<Command> {
        let ws = ctx::workspace(cx);
        if !api::on(&ctx::host(cx), &ws) && api::state(&ws).waiting.is_none() {
            return Vec::new();
        }
        vec![Command::new("Workspace", "Sync with git now", |_, cx| {
            api::now(ctx::host(cx), ctx::workspace(cx).to_string())
        })]
    }

    fn install(&self, cx: &mut App) {
        let rx = ctx::host(cx).subscribe();
        cx.spawn(async move |cx| {
            while let Ok(event) = rx.recv().await {
                if matches!(event, Event::Plugin { plugin: ID, .. }) {
                    cx.update(uplink_ui::refresh_pages);
                }
            }
        })
        .detach();
    }
}
