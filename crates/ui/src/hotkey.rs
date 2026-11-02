//! A chord that shows or hides the app from any app.

use std::str::FromStr;

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use gpui::App;

/// Registers `chord`, spelled as the app spells chords (`cmd-shift-u`).
/// Pressing it hides the app when it is in front, else brings it there.
pub fn install(chord: &str, cx: &mut App) {
    let hotkey = match HotKey::from_str(&chord.replace('-', "+")) {
        Ok(h) => h,
        Err(e) => return eprintln!("uplink: hotkey {chord:?}: {e}"),
    };
    let manager = match GlobalHotKeyManager::new() {
        Ok(m) => m,
        Err(e) => return eprintln!("uplink: hotkey: {e}"),
    };
    if let Err(e) = manager.register(hotkey) {
        return eprintln!("uplink: hotkey {chord:?}: {e}");
    }
    let (tx, rx) = async_channel::unbounded();
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state == HotKeyState::Pressed {
            let _ = tx.try_send(());
        }
    }));
    cx.spawn(async move |cx| {
        // The chord stays registered while the manager lives.
        let _manager = manager;
        while rx.recv().await.is_ok() {
            cx.update(toggle);
        }
    })
    .detach();
}

fn toggle(cx: &mut App) {
    let front = cx.windows().into_iter().any(|w| {
        w.update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false)
    });
    if front {
        cx.hide();
    } else {
        cx.activate(true);
    }
}
