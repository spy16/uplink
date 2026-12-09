use std::collections::HashMap;

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, Global, KeyBinding, SharedString, Task, Window,
    actions, div, prelude::*,
};
use gpui_kit::component::IconName;
use uplink_ui::appearance::{self, Surface};
use uplink_ui::stream::AgentPane;
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, ctx, navigate, prompt, widgets,
};

use crate::api::{self, ID};

actions!(control, [OpenControl]);

pub struct ControlUi;

struct ControlScreen {
    terminal: Option<Entity<AgentPane>>,
    error: Option<SharedString>,
    focus_handle: FocusHandle,
    _starting: Task<()>,
}

fn route() -> Route {
    Route::new(ID, "session")
}

impl UiPlugin for ControlUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, cx: &App) -> Vec<Page> {
        vec![Page {
            route: route(),
            title: "control".into(),
            icon: IconName::SquareTerminal,
            pinned: true,
            badge: None,
            live: cx
                .try_global::<Up>()
                .and_then(|up| up.0.get(&*ctx::workspace(cx)).copied()),
            alert: false,
        }]
    }

    fn open(&self, _: &Route, window: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        Some(Box::new(cx.new(|cx| ControlScreen::new(window, cx))))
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
            .icon(IconName::SquareTerminal),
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
        watch_up(cx);
    }
}

impl ControlScreen {
    /// Starts control if it is down, off the main thread, then attaches.
    fn new(window: &Window, cx: &mut Context<Self>) -> Self {
        let starting = ctx::load_in(
            window,
            cx,
            |host, ws| api::up(host, ws).and_then(|_| api::attach(host, ws)),
            |this, attach, window, cx| {
                match attach.and_then(|a| AgentPane::spawn("control", a, window, cx)) {
                    Ok(t) => {
                        window.focus(&t.read(cx).focus_handle(cx), cx);
                        this.terminal = Some(t);
                    }
                    Err(e) => this.error = Some(format!("{e:#}").into()),
                }
                cx.notify();
            },
        );
        Self {
            terminal: None,
            error: None,
            focus_handle: cx.focus_handle(),
            _starting: starting,
        }
    }
}

impl Screen for ControlScreen {
    fn title(&self, _: &App) -> SharedString {
        "control".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        vec![Span::text(format!(
            "The standing agent · {}",
            ctx::workspace(cx)
        ))]
    }

    fn live(&self, _: &App) -> bool {
        self.terminal.is_some()
    }

    fn hints(&self) -> Vec<Hint> {
        Vec::new()
    }
}

impl Focusable for ControlScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.terminal {
            Some(t) => t.read(cx).focus_handle(cx),
            None => self.focus_handle.clone(),
        }
    }
}

impl Render for ControlScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        widgets::panel(Surface::Terminal, cx)
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_hidden()
            .child(match &self.terminal {
                Some(t) => t.clone().into_any_element(),
                None => div()
                    .text_color(a.base.text.secondary.0)
                    .child(self.error.clone().unwrap_or_default())
                    .into_any_element(),
            })
    }
}

/// Whether each workspace's control is up, asked of tmux off the main thread.
#[derive(Default)]
struct Up(HashMap<String, bool>);

impl Global for Up {}

/// Asks again after each event, and redraws the sidebar when the answer
/// changes.
fn watch_up(cx: &mut App) {
    cx.set_global(Up::default());
    let host = ctx::host(cx);
    let rx = host.subscribe();
    cx.spawn(async move |cx| {
        let mut due: Vec<String> = host.workspaces().into_iter().map(|w| w.name).collect();
        loop {
            for ws in std::mem::take(&mut due) {
                let (h, name) = (host.clone(), ws.clone());
                let live = cx
                    .background_executor()
                    .spawn(async move { api::live(&h, &name) })
                    .await;
                cx.update(|cx| {
                    let was = cx.global_mut::<Up>().0.insert(ws, live);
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
