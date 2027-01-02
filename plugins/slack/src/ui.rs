use gpui::{App, Window};
use uplink_api::Event;
use uplink_ui::{AnyScreen, Route, Status, UiPlugin, appearance, ctx, navigate, unit_route};

use crate::{ID, Link};

pub struct SlackUi;

impl UiPlugin for SlackUi {
    fn id(&self) -> &'static str {
        ID
    }

    /// Whether Slack is heard.
    fn status(&self, cx: &App) -> Vec<Status> {
        let status = &appearance::get(cx).base.status;
        let link = crate::link(&ctx::workspace(cx));
        let working = matches!(link, Link::Connecting | Link::Reading);
        let (text, color) = match link {
            Link::Off => return Vec::new(),
            Link::Connecting => ("Slack: connecting".to_string(), status.working.color.0),
            Link::Reading => (
                "Slack: reading what it missed".into(),
                status.working.color.0,
            ),
            Link::Up => ("Slack".into(), status.ok.color.0),
            Link::Down(why) => (format!("Slack: {why}"), status.danger.color.0),
        };
        vec![Status {
            text: text.into(),
            color,
            working,
            route: Route::new(ID, "unit"),
        }]
    }

    /// The status's click: the unit that hears Slack.
    fn open(&self, _: &Route, window: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        let config = ctx::host(cx).config().slack.clone();
        let unit = config.and_then(|s| s.unit);
        let unit = unit.unwrap_or_else(|| uplink_api::core::control::NAME.into());
        navigate(unit_route(&unit), window, cx);
        None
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
