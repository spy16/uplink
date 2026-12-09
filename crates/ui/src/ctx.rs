//! What every screen can reach: the host and the workspace on show.

use std::sync::Arc;

use gpui::{App, Context, Global, SharedString, Task, Window};
use uplink_api::{Event, Host};

use crate::slow;

pub struct Ctx {
    pub host: Arc<Host>,
    pub workspace: SharedString,
}

impl Global for Ctx {}

pub fn host(cx: &App) -> Arc<Host> {
    cx.global::<Ctx>().host.clone()
}

/// Whether `plugin` runs in the workspace the window shows.
pub fn on(plugin: &str, cx: &App) -> bool {
    host(cx)
        .core(&workspace(cx))
        .is_ok_and(|w| !w.switched_off(plugin))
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
            let handled = this.update(cx, |this, cx| {
                slow::time(std::any::type_name::<T>(), || f(this, &event, cx))
            });
            if handled.is_err() {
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
                .update_in(cx, |this, window, cx| {
                    slow::time(std::any::type_name::<T>(), || f(this, &event, window, cx))
                })
                .is_err()
            {
                break;
            }
        }
    })
}

/// Whether an event is about the workspace on show.
pub fn concerns(event: &Event, cx: &App) -> bool {
    *event.workspace() == *workspace(cx)
}

/// [`load`], for a view whose `apply` needs the window.
pub fn load_in<T: 'static, R: Send + 'static>(
    window: &Window,
    cx: &mut Context<T>,
    work: impl FnOnce(&Host, &str) -> R + Send + 'static,
    apply: impl FnOnce(&mut T, R, &mut Window, &mut Context<T>) + 'static,
) -> Task<()> {
    let host = host(cx);
    let ws = workspace(cx);
    cx.spawn_in(window, async move |this, cx| {
        let out = cx
            .background_executor()
            .spawn(async move { work(&host, &ws) })
            .await;
        let _ = this.update_in(cx, |this, window, cx| apply(this, out, window, cx));
    })
}

/// Whether an event is plugin `id`'s, in the workspace on show.
pub fn from_plugin(event: &Event, id: &str, cx: &App) -> bool {
    concerns(event, cx) && matches!(event, Event::Plugin { plugin, .. } if *plugin == id)
}

/// Does `work` on a background thread with the workspace on show, then
/// `done` with what it returns, in the window that asked; an error is a
/// toast there.
pub fn act<R: Send + 'static>(
    window: &Window,
    cx: &mut App,
    work: impl FnOnce(&Host, &str) -> anyhow::Result<R> + Send + 'static,
    done: impl FnOnce(R, &mut Window, &mut App) + 'static,
) {
    let host = host(cx);
    let ws = workspace(cx);
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let out = cx
            .background_executor()
            .spawn(async move { work(&host, &ws) })
            .await;
        let _ = handle.update(cx, |_, window, cx| match out {
            Ok(r) => done(r, window, cx),
            Err(e) => crate::report(Err(e), window, cx),
        });
    })
    .detach();
}

/// Runs `work` on a background thread with the workspace on show, then
/// hands what it returns to `apply`. Dropping the task drops the result.
pub fn load<T: 'static, R: Send + 'static>(
    cx: &mut Context<T>,
    work: impl FnOnce(&Host, &str) -> R + Send + 'static,
    apply: impl FnOnce(&mut T, R, &mut Context<T>) + 'static,
) -> Task<()> {
    let host = host(cx);
    let ws = workspace(cx);
    cx.spawn(async move |this, cx| {
        let out = cx
            .background_executor()
            .spawn(async move { work(&host, &ws) })
            .await;
        let _ = this.update(cx, |this, cx| apply(this, out, cx));
    })
}
