//! The pieces every screen builds with, drawn from the [`appearance`] tokens.
//!
//! [`appearance`]: crate::appearance

use gpui::{App, Div, IntoElement, div, prelude::*, px};

use crate::appearance::{self, Surface};

/// A surface floating over the art: fill, rounding, border and shadow, or in
/// a hairline frame a square fill that the caller splits with hairlines.
pub fn panel(surface: Surface, cx: &App) -> Div {
    let a = appearance::get(cx);
    let el = div().bg(a.surface(surface)).shadow(a.panel_shadow());
    if a.hairline() {
        return el;
    }
    let radius = match surface {
        Surface::Overlay => a.frame.radius.overlay,
        _ => a.frame.radius.panel,
    };
    el.rounded(px(radius))
        .border(px(a.frame.panel.border_width))
        .border_color(a.frame.panel.border.0)
}

/// Panels one above the other, apart by the frame's gap or split by a
/// hairline.
pub fn stack(panels: impl IntoIterator<Item = Div>, cx: &App) -> Div {
    let a = appearance::get(cx);
    let hairline = a.frame.panel.hairline.0;
    let split = a.hairline();
    div()
        .flex()
        .flex_col()
        .gap(px(a.frame.layout.panel_gap))
        .children(panels.into_iter().enumerate().map(|(i, p)| {
            if split && i > 0 {
                p.border_t_1().border_color(hairline)
            } else {
                p
            }
        }))
}

/// One key, drawn like a physical one.
pub fn keycap(key: &str, cx: &App) -> Div {
    let a = appearance::get(cx);
    let k = &a.base.keycap;
    a.text(div(), &a.base.text_style.keycap)
        .h(px(k.height))
        .min_w(px(k.min_width))
        .px(px(k.padding_x))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(a.frame.radius.chip))
        .bg(k.fill.0)
        .border(px(k.border_width))
        .border_b(px(k.border_bottom_width))
        .border_color(k.border.0)
        .text_color(a.base.text.secondary.0)
        .child(key.to_string())
}

/// The keys of a hint, `J K` as two caps.
pub fn keycaps(keys: &str, cx: &App) -> Div {
    div()
        .flex()
        .gap(px(3.))
        .children(keys.split_whitespace().map(|k| keycap(k, cx)))
}

/// `[keys] Label`, for the hint bar and anywhere a key is explained.
pub fn hint(keys: &str, label: &str, cx: &App) -> impl IntoElement {
    let a = appearance::get(cx);
    a.text(div(), &a.base.text_style.meta)
        .flex()
        .items_center()
        .gap(px(6.))
        .text_color(a.base.text.secondary.0)
        .when(!keys.is_empty(), |el| el.child(keycaps(keys, cx)))
        .child(label.to_string())
}
