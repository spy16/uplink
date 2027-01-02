//! The pieces every screen builds with, drawn from the [`appearance`] tokens.
//!
//! [`appearance`]: crate::appearance

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, BoxShadow, Div, ElementId, FontWeight, Global, Hsla,
    IntoElement, PathBuilder, SharedString, Stateful, Transformation, canvas, div, percentage,
    point, prelude::*, pulsating_between, px,
};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::{Icon, IconName};

use uplink_api::Mark;

use crate::appearance::{self, Appearance, Surface};

const LIVE_DOT: f32 = 8.;

/// Whether the window is in front. Repeating animations redraw the whole
/// window every frame, so they run only then.
pub struct Front(pub bool);

impl Global for Front {}

/// Whether a repeating animation should run.
pub fn moving(cx: &App) -> bool {
    cx.try_global::<Front>().is_none_or(|f| f.0)
}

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
pub fn hint(keys: &str, label: &str, cx: &App) -> impl IntoElement + use<> {
    let a = appearance::get(cx);
    a.text(div(), &a.base.text_style.meta)
        .flex()
        .items_center()
        .gap(px(6.))
        .text_color(a.base.text.secondary.0)
        .when(!keys.is_empty(), |el| el.child(keycaps(keys, cx)))
        .child(label.to_string())
}

/// An icon on a small rounded tile, tinted by what it stands for.
pub fn tile(icon: impl Into<gpui_kit::assets::IconName>, color: Hsla, size: f32, cx: &App) -> Div {
    tile_of(color, size, cx).child(
        Icon::new(icon.into())
            .size(px(tile_icon(size)))
            .text_color(color),
    )
}

/// The emoji a title starts with, and the rest of it.
pub fn split_emoji(title: &str) -> Option<(&str, &str)> {
    let (sign, rest) = title.trim().split_once(char::is_whitespace)?;
    let emoji = matches!(sign.chars().next()?,
        '\u{2300}'..='\u{23ff}' | '\u{2600}'..='\u{27bf}' | '\u{2b00}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}');
    emoji.then(|| (sign, rest.trim_start()))
}

/// An emoji where an icon `size` px square would go.
pub fn emoji(sign: &str, size: f32) -> Div {
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size * 0.9))
        .line_height(px(size))
        .child(sign.to_string())
}

/// [`tile`] for something under way: its icon is a [`spinner`].
pub fn spinner_tile(id: impl Into<ElementId>, color: Hsla, size: f32, cx: &App) -> Div {
    tile_of(color, size, cx).child(spinner(id, color, tile_icon(size), cx))
}

/// Something under way with no end in sight: a ring that turns while the
/// window is in front.
pub fn spinner(id: impl Into<ElementId>, color: Hsla, size: f32, cx: &App) -> AnyElement {
    let ring = Icon::new(IconName::LoaderCircle)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color);
    if !moving(cx) {
        return ring.into_any_element();
    }
    ring.with_animation(
        id,
        Animation::new(Duration::from_millis(900)).repeat(),
        |ring, delta| ring.transform(Transformation::rotate(percentage(delta))),
    )
    .into_any_element()
}

/// A labelled button with its key, if it has one; the primary one in the
/// accent.
pub fn button(
    id: impl Into<ElementId>,
    label: &str,
    key: &str,
    primary: bool,
    cx: &App,
) -> Stateful<Div> {
    let a = appearance::get(cx);
    let cap = keycap(key, cx);
    button_of(id, label, cx)
        .cursor_pointer()
        .map(|el| {
            if primary {
                el.bg(a.accent.accent)
                    .text_color(a.accent.ink)
                    .shadow(vec![BoxShadow {
                        color: a.accent.glow,
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(12.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
            } else {
                el.bg(a.base.fill.raised.0)
                    .border_1()
                    .border_color(a.base.fill.raised.0)
                    .hover(|el| el.bg(a.base.fill.hover.0))
            }
        })
        .when(!key.is_empty(), |el| {
            el.child(if primary {
                cap.bg(a.accent.ink.alpha(0.12))
                    .border_color(a.accent.ink.alpha(0.2))
                    .text_color(a.accent.ink)
            } else {
                cap
            })
        })
}

/// A button that copies `text`, and shows a tick once it has.
pub fn copy(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Stateful<Div> {
    let id = id.into();
    div()
        .id(SharedString::from(format!("{id}-around")))
        .flex_shrink_0()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(Clipboard::new(id).value(text))
}

/// A [`button`] whose action is under way: a [`spinner`] where its key was,
/// and nothing to press.
pub fn busy_button(id: impl Into<ElementId>, label: &str, cx: &App) -> Stateful<Div> {
    let a = appearance::get(cx);
    let working = a.base.status.working;
    button_of(id, label, cx)
        .bg(a.tint(working))
        .border_1()
        .border_color(working.color.0.alpha(0.3))
        .child(spinner("spinner", working.color.0, 16., cx))
}

/// A square that is ticked in the accent when `on`.
pub fn checkbox(on: bool, size: f32, cx: &App) -> Div {
    let a = appearance::get(cx);
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(a.frame.radius.chip))
        .border_1()
        .map(|el| {
            if on {
                el.bg(a.accent.accent).border_color(a.accent.accent).child(
                    Icon::new(IconName::Check)
                        .size(px(size - 6.))
                        .text_color(a.accent.ink),
                )
            } else {
                el.border_color(a.base.text.chrome.alpha(0.24))
            }
        })
}

/// A short word on a tint of its colour.
pub fn pill(text: impl Into<SharedString>, color: Hsla, tint: Hsla, cx: &App) -> Div {
    let a = appearance::get(cx);
    a.text(div(), &a.base.text_style.meta)
        .text_size(px(11.5))
        .px(px(7.))
        .py(px(1.))
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded(px(a.frame.radius.chip))
        .bg(tint)
        .text_color(color)
        .child(text.into())
}

/// A task's mark, in the colour of what it asks for.
pub fn mark(mark: Mark, cx: &App) -> Div {
    let a = appearance::get(cx);
    let s = &a.base.status;
    let status = match mark {
        Mark::Urgent => s.danger,
        Mark::Blocked => s.warn,
        Mark::Review => s.owed,
        Mark::Merge => s.ok,
        Mark::Deploy => s.working,
    };
    pill(mark.label(), status.color.0, a.tint(status), cx).flex_shrink_0()
}

/// The Uplink rings, `size` px square: `assets/icon/menubar.svg` in the
/// theme's text and accent colours.
pub fn logo(size: f32, cx: &App) -> Div {
    let a = appearance::get(cx);
    let unit = size / 24.;
    let ring = |x: f32, y: f32, color: Hsla| {
        div()
            .absolute()
            .left(px(x * unit))
            .top(px(y * unit))
            .size(px(12. * unit))
            .rounded_full()
            .border(px(2. * unit))
            .border_color(color)
    };
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(ring(3.5, 8.5, a.base.text.primary.0))
        .child(ring(8.5, 3.5, a.accent.accent))
}

/// `@who` as a chip: the accent for you, a tint each for the agent and for
/// anyone else.
pub fn owner(who: &str, a: &Appearance) -> Div {
    let tag = &a.base.owner_tag;
    let (fill, text) = match who {
        "you" => (a.accent.soft, a.accent.accent),
        "agent" => (
            tag.agent.tint.0.alpha(tag.agent.tint_alpha),
            tag.agent.color.0,
        ),
        _ => (
            tag.other.tint.0.alpha(tag.other.tint_alpha),
            tag.other.color.0,
        ),
    };
    a.text(div(), &a.base.text_style.mono_meta)
        .flex_shrink_0()
        .px(px(6.))
        .rounded(px(a.frame.radius.chip))
        .bg(fill)
        .text_color(text)
        .child(format!("@{who}"))
}

/// An on/off switch: the accent when on.
pub fn switch(on: bool, cx: &App) -> Div {
    let a = appearance::get(cx);
    let s = &a.base.switch;
    let knob = s.height - 4.;
    div()
        .w(px(s.width))
        .h(px(s.height))
        .flex_shrink_0()
        .p(px(2.))
        .flex()
        .rounded_full()
        .when(on, |el| el.justify_end())
        .bg(if on {
            a.accent.accent
        } else {
            s.off.track.0.alpha(s.off.track_alpha)
        })
        .child(div().size(px(knob)).rounded_full().bg(if on {
            a.accent.ink
        } else {
            s.off.knob.0.alpha(s.off.knob_alpha)
        }))
}

/// A running agent: a green dot that breathes while the window is in front.
/// Shown wherever an agent is up, and nowhere else.
pub fn live_dot(id: impl Into<ElementId>, cx: &App) -> AnyElement {
    dot(id, appearance::get(cx).base.status.ok.color.0, true, cx)
}

/// A dot in `color` that breathes while `live` and the window is in front.
pub fn dot(id: impl Into<ElementId>, color: Hsla, live: bool, cx: &App) -> AnyElement {
    let dot = div()
        .size(px(LIVE_DOT))
        .flex_shrink_0()
        .rounded_full()
        .bg(color)
        .shadow(vec![BoxShadow {
            color: color.alpha(0.6),
            offset: point(px(0.), px(0.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
            inset: false,
        }]);
    if !live || !moving(cx) {
        return dot.into_any_element();
    }
    dot.with_animation(
        id,
        Animation::new(Duration::from_millis(1800))
            .repeat()
            .with_easing(pulsating_between(0.35, 1.)),
        |dot, delta| dot.opacity(delta),
    )
    .into_any_element()
}

fn tile_of(color: Hsla, size: f32, cx: &App) -> Div {
    let a = appearance::get(cx);
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(a.frame.radius.control.max(4.)))
        .bg(color.alpha(0.12))
}

fn tile_icon(size: f32) -> f32 {
    (size * 0.5).clamp(12., 20.)
}

/// A button's box and its label, which gives way before the key does.
fn button_of(id: impl Into<ElementId>, label: &str, cx: &App) -> Stateful<Div> {
    let a = appearance::get(cx);
    div()
        .id(id)
        .h(px(38.))
        .px(px(14.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(a.frame.radius.button))
        .font_weight(FontWeight::MEDIUM)
        .child(div().flex_1().min_w_0().truncate().child(label.to_string()))
}

/// A ring `width` thick, `part` of it filled clockwise from the top.
pub fn ring(part: f32, size: f32, width: f32, fill: Hsla, cx: &App) -> Div {
    let track = appearance::get(cx).base.progress_pips.empty.0;
    let ring = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let r = f32::from(b.size.width).min(f32::from(b.size.height)) / 2. - width / 2.;
            let c = b.center();
            let at = |t: f32| {
                let t = (t - 0.25) * std::f32::consts::TAU;
                c + point(px(r * t.cos()), px(r * t.sin()))
            };
            let radii = point(px(r), px(r));
            let mut path = PathBuilder::stroke(px(width));
            path.move_to(at(0.));
            path.arc_to(radii, px(0.), false, true, at(0.5));
            path.arc_to(radii, px(0.), false, true, at(0.));
            if let Ok(p) = path.build() {
                window.paint_path(p, track);
            }
            if part > 0. {
                let mut path = PathBuilder::stroke(px(width));
                path.move_to(at(0.));
                match part >= 1. {
                    true => {
                        path.arc_to(radii, px(0.), false, true, at(0.5));
                        path.arc_to(radii, px(0.), false, true, at(0.));
                    }
                    false => path.arc_to(radii, px(0.), part > 0.5, true, at(part)),
                }
                if let Ok(p) = path.build() {
                    window.paint_path(p, fill);
                }
            }
        },
    );
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(ring.absolute().inset_0())
}

/// `done` of `total` as a ring that fills clockwise from the top, the
/// percentage inside.
pub fn progress_ring(done: usize, total: usize, size: f32, cx: &App) -> Div {
    let a = appearance::get(cx);
    let part = done as f32 / total.max(1) as f32;
    ring(part, size, 2.5, a.accent.accent, cx).child(
        div()
            .text_size(px(size * 0.32))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(a.base.text.secondary.0)
            .child(format!("{}", (part * 100.).round() as u32)),
    )
}

#[cfg(test)]
mod tests {
    use super::split_emoji;

    #[test]
    fn a_title_gives_up_its_emoji() {
        assert_eq!(split_emoji("🤖 Eve"), Some(("🤖", "Eve")));
        assert_eq!(split_emoji("☎️  On call"), Some(("☎️", "On call")));
        for plain in ["Eve", "🤖", "🤖Eve", "→ next", "2 fast", ""] {
            assert_eq!(split_emoji(plain), None, "{plain}");
        }
    }
}
