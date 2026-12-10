//! Where the app shows besides its window: an icon in the menu bar always,
//! and one in the Dock and ⌘Tab only while the window is up.

use gpui::App;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::MainThreadMarker;
use resvg::{tiny_skia, usvg};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

/// The menu bar icon, drawn in black and shown by macOS in the bar's colour.
const GLYPH: &str = include_str!("../assets/icon/menubar.svg");
/// Its side in pixels: 18 points at 2×.
const GLYPH_SIZE: u32 = 36;

/// Puts the icon in the menu bar; a click on it shows or hides the app.
pub fn install(cx: &mut App) {
    let icon = match glyph() {
        Some(icon) => icon,
        None => return eprintln!("uplink: menu bar icon: bad glyph"),
    };
    let tray = match TrayIconBuilder::new()
        .with_icon(icon)
        .with_icon_as_template(true)
        .with_tooltip("Uplink")
        .build()
    {
        Ok(t) => t,
        Err(e) => return eprintln!("uplink: menu bar icon: {e}"),
    };
    let (tx, rx) = async_channel::unbounded();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = e
        {
            let _ = tx.try_send(());
        }
    }));
    cx.spawn(async move |cx| {
        // The icon stays in the bar while this lives.
        let _tray = tray;
        while rx.recv().await.is_ok() {
            cx.update(toggle);
        }
    })
    .detach();
}

/// Hides the app when it is in front, else brings it there.
pub fn toggle(cx: &mut App) {
    let front = cx.windows().into_iter().any(|w| {
        w.update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false)
    });
    if front {
        cx.hide();
        policy(NSApplicationActivationPolicy::Accessory);
    } else {
        policy(NSApplicationActivationPolicy::Regular);
        cx.activate(true);
    }
}

/// Regular: in the Dock and ⌘Tab. Accessory: in neither.
fn policy(policy: NSApplicationActivationPolicy) {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).setActivationPolicy(policy);
    }
}

fn glyph() -> Option<Icon> {
    let tree = usvg::Tree::from_str(GLYPH, &usvg::Options::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(GLYPH_SIZE, GLYPH_SIZE)?;
    let scale = GLYPH_SIZE as f32 / tree.size().width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Icon::from_rgba(pixmap.take(), GLYPH_SIZE, GLYPH_SIZE).ok()
}
