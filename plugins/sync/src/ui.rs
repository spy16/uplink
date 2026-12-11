use gpui::{App, Window};
use uplink_api::Event;
use uplink_api::core::time;
use uplink_ui::appearance;
use uplink_ui::{AnyScreen, Command, Route, Status, UiPlugin, ctx};

use crate::api::{self, ID};

pub struct SyncUi;

impl UiPlugin for SyncUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn status(&self, cx: &App) -> Vec<Status> {
        let ws = ctx::workspace(cx);
        if !api::on(&ctx::host(cx), &ws) {
            return Vec::new();
        }
        let a = appearance::get(cx);
        let s = api::state(&ws);
        let (text, color) = match (&s.error, s.synced) {
            _ if s.running => ("Syncing".to_string(), a.base.status.working.color.0),
            (Some(e), _) => (format!("Sync failed: {e}"), a.base.status.danger.color.0),
            (None, Some(at)) => {
                let (_, _, _, h, m) = time::civil_local(at);
                (format!("Synced {h:02}:{m:02}"), a.base.status.ok.color.0)
            }
            (None, None) => ("Not synced".to_string(), a.base.text.tertiary.0),
        };
        vec![Status {
            text: text.into(),
            color,
            working: s.running,
            route: Route::new(ID, "now"),
        }]
    }

    /// The status's click: a pass now, and nowhere to go.
    fn open(&self, _: &Route, _: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        api::now(ctx::host(cx), ctx::workspace(cx).to_string());
        None
    }

    fn commands(&self, cx: &App) -> Vec<Command> {
        if !api::on(&ctx::host(cx), &ctx::workspace(cx)) {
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
