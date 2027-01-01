//! How wide text stands in a conversation or a note: as each comes, until
//! you drag its edge or press ⌘⇧. and ⌘⇧,. Kept in `~/.uplink/look.json`.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{App, ClickEvent, Div, Empty, Global, Task, div, prelude::*, px};
use serde::{Deserialize, Serialize};
use uplink_api::core::config;

use crate::appearance;

// ===== constants =====

const FILE: &str = "look.json";
const LEAST: f32 = 360.;
const MOST: f32 = 1600.;
/// What ⌘⇧. adds.
const STEP: f32 = 80.;
/// Where a step starts from, while the width is not set.
const FIRST: f32 = 720.;
/// The strip at each edge to take hold of it by, outside the text.
const GRIP: f32 = 12.;
const SAVE_AFTER: Duration = Duration::from_millis(400);

// ===== public API =====

/// How wide text stands that is `usual` wide by itself.
pub fn of(usual: f32, cx: &App) -> f32 {
    set_to(cx).unwrap_or(usual)
}

/// The width you gave it, if you did.
pub fn set_to(cx: &App) -> Option<f32> {
    cx.try_global::<Measure>()
        .and_then(|m| m.kept.text_width)
        .map(|w| w.clamp(LEAST, MOST))
}

/// Gives all text this width, or each its own again.
pub fn set(width: Option<f32>, cx: &mut App) {
    let width = width.map(|w| w.clamp(LEAST, MOST).round());
    if width == set_to(cx) {
        return;
    }
    let kept = Kept { text_width: width };
    let save = cx.background_executor().clone();
    let saving = cx.background_executor().spawn(async move {
        save.timer(SAVE_AFTER).await;
        if let Ok(json) = serde_json::to_vec(&kept) {
            let _ = std::fs::write(path(), json);
        }
    });
    cx.set_global(Measure {
        kept,
        _saving: Some(saving),
    });
    cx.refresh_windows();
}

/// One step wider, or narrower.
pub fn step(wider: bool, cx: &mut App) {
    let by = if wider { STEP } else { -STEP };
    set(Some(of(FIRST, cx) + by), cx);
}

/// The width as you left it.
pub fn install(cx: &mut App) {
    let kept = std::fs::read(path())
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default();
    cx.set_global(Measure {
        kept,
        _saving: None,
    });
}

/// The two edges of a column of text in the middle of its parent, which must
/// be `relative`: drag one, or double-click it for the usual width. `pad` is
/// what the parent leaves beside the column.
pub fn edges(usual: f32, pad: f32, cx: &App) -> Div {
    let a = appearance::get(cx);
    let line = a.accent.line;
    let edge = |id: &'static str| {
        div()
            .id(id)
            .group(id)
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(GRIP))
            .flex()
            .justify_center()
            .cursor_col_resize()
            .child(
                div()
                    .w(px(2.))
                    .h_full()
                    .group_hover(id, move |el| el.bg(line)),
            )
            .on_drag(Edge, |_, _, _, cx| cx.new(|_| Empty))
            .on_click(|e: &ClickEvent, _, cx| {
                if e.click_count() == 2 {
                    set(None, cx);
                }
            })
    };
    div()
        .absolute()
        .inset_0()
        .px(px(pad))
        .flex()
        .justify_center()
        .on_drag_move::<Edge>(|e, _, cx| {
            let half = (e.event.position.x - e.bounds.center().x).abs();
            set(Some(f32::from(half) * 2.), cx);
        })
        .child(
            div()
                .relative()
                .w_full()
                .h_full()
                .max_w(px(of(usual, cx)))
                .child(edge("text-left").left(px(-GRIP)))
                .child(edge("text-right").right(px(-GRIP))),
        )
}

// ===== private =====

struct Measure {
    kept: Kept,
    _saving: Option<Task<()>>,
}

impl Global for Measure {}

#[derive(Default, Clone, Copy, Serialize, Deserialize)]
struct Kept {
    text_width: Option<f32>,
}

/// An edge under the pointer.
struct Edge;

fn path() -> PathBuf {
    config::base_path().with_file_name(FILE)
}
