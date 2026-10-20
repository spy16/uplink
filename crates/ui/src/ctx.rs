//! What every screen can reach: the host and the workspace on show.

use std::sync::Arc;

use gpui::{App, Context, Global, SharedString, Task, Window};
use uplink_api::{Event, Host};

pub struct Ctx {
    pub host: Arc<Host>,
    pub workspace: SharedString,
}

impl Global for Ctx {}

pub fn host(cx: &App) -> Arc<Host> {
    cx.global::<Ctx>().host.clone()
}

/// The workspace the window shows.
pub fn workspace(cx: &App) -> SharedString {
    cx.global::<Ctx>().workspace.clone()
}

pub fn set_workspace(name: SharedString, cx: &mut App) {
    cx.global_mut::<Ctx>().workspace = name;
}

/// Calls `f` with every host event until the entity is dropped. Keep the
/// task.
pub fn subscribe<T: 'static>(
    cx: &mut Context<T>,
    f: impl Fn(&mut T, &Event, &mut Context<T>) + 'static,
) -> Task<()> {
    let rx = host(cx).subscribe();
    cx.spawn(async move |this, cx| {
        while let Ok(event) = rx.recv().await {
            if this.update(cx, |this, cx| f(this, &event, cx)).is_err() {
                break;
            }
        }
    })
}

/// [`subscribe`], for a view that needs the window to react.
pub fn subscribe_in<T: 'static>(
    window: &Window,
    cx: &mut Context<T>,
    f: impl Fn(&mut T, &Event, &mut Window, &mut Context<T>) + 'static,
) -> Task<()> {
    let rx = host(cx).subscribe();
    cx.spawn_in(window, async move |this, cx| {
        while let Ok(event) = rx.recv().await {
            if this
                .update_in(cx, |this, window, cx| f(this, &event, window, cx))
                .is_err()
            {
                break;
            }
        }
    })
}

/// Whether an event is about the workspace on show.
pub fn concerns(event: &Event, cx: &App) -> bool {
    let ws = workspace(cx);
    match event {
        Event::Units(w) | Event::Activity(w) => *w == *ws,
        Event::Plugin { workspace, .. } => *workspace == *ws,
    }
}
