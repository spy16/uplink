use std::collections::HashMap;

use gpui::{App, Global, KeyBinding, Window, actions};
use uplink_api::core::control;
use uplink_ui::{
    AnyScreen, Command, Page, Route, UiPlugin, ctx, navigate, prompt, unit_route, unit_title,
};

use crate::api::{self, ID};

actions!(control, [OpenControl]);

pub struct ControlUi;

fn route() -> Route {
    unit_route(control::NAME)
}

impl UiPlugin for ControlUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        vec![Page {
            route: route(),
            title: unit_title(control::NAME, cx).unwrap_or_else(|| "Control".into()),
            icon: gpui_kit::assets::IconName::RadioTower,
            pinned: true,
            badge: None,
            live: cx
                .try_global::<Working>()
                .and_then(|w| w.0.get(&*ctx::workspace(cx)).copied()),
            alert: false,
        }]
    }

    /// The page is the unit's, which the units plugin opens.
    fn open(&self, _: &Route, _: &mut Window, _: &mut App) -> Option<Box<dyn AnyScreen>> {
        None
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        vec![
            Command::new("Control", "Send to control…", |window, cx| {
                prompt(
                    "Send to control",
                    "Say it; control decides where it belongs",
                    tell,
                    window,
                    cx,
                )
            })
            .icon(gpui_kit::assets::IconName::SquarePen),
            Command::new("Control", "Open control", |window, cx| {
                navigate(route(), window, cx)
            })
            .key("⌘0")
            .icon(gpui_kit::assets::IconName::RadioTower),
        ]
    }

    fn fallback(&self, text: &str, _: &App) -> Vec<Command> {
        let text = text.to_string();
        vec![
            Command::new(
                "Control",
                format!("Send “{text}”"),
                move |window, cx| tell(text.clone(), window, cx),
            )
            .icon(gpui_kit::assets::IconName::SquarePen),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        vec![KeyBinding::new("cmd-0", OpenControl, None)]
    }

    fn install(&self, cx: &mut App) {
        cx.on_action(|_: &OpenControl, cx| {
            uplink_ui::in_window(cx, |window, cx| navigate(route(), window, cx))
        });
        watch_working(cx);
    }
}

/// Whether each workspace's control is mid-turn, asked off the main thread.
#[derive(Default)]
struct Working(HashMap<String, bool>);

impl Global for Working {}

/// Asks again after each event, and redraws the sidebar when the answer
/// changes.
fn watch_working(cx: &mut App) {
    cx.set_global(Working::default());
    let host = ctx::host(cx);
    let rx = host.subscribe();
    cx.spawn(async move |cx| {
        let mut due: Vec<String> = host.workspaces().into_iter().map(|w| w.name).collect();
        loop {
            for ws in std::mem::take(&mut due) {
                let (h, name) = (host.clone(), ws.clone());
                let live = cx
                    .background_executor()
                    .spawn(async move { api::working(&h, &name) })
                    .await;
                cx.update(|cx| {
                    let was = cx.global_mut::<Working>().0.insert(ws, live);
                    if was != Some(live) {
                        uplink_ui::refresh_pages(cx);
                    }
                });
            }
            let Ok(event) = rx.recv().await else { break };
            due.push(event.workspace().to_string());
            while let Ok(event) = rx.try_recv() {
                due.push(event.workspace().to_string());
            }
            due.sort();
            due.dedup();
        }
    })
    .detach();
}

/// Types `text` at control's prompt, off the main thread.
fn tell(text: String, window: &mut Window, cx: &mut App) {
    ctx::act(
        window,
        cx,
        move |host, ws| api::tell(host, ws, &text),
        |_, _, _| {},
    );
}
