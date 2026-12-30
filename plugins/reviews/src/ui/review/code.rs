//! Rows of a diff.

use gpui::{Div, FontWeight, HighlightStyle, StyledText, div, prelude::*, px};
use uplink_api::core::diff::{File, Line, Op};
use uplink_ui::appearance::Appearance;

const GUTTER: f32 = 44.;

/// How a line stands out from the others.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Look {
    /// A step, or a row of the card, points at it.
    pub marked: bool,
    /// The agent's blocking comment is on it.
    pub noted: bool,
}

pub(super) fn file_row(file: &File, a: &Appearance) -> Div {
    let s = &a.base.status;
    let name = match &file.from {
        Some(from) => format!("{from} → {}", file.path),
        None => file.path.clone(),
    };
    let note = match (file.lines.is_empty(), file.status.as_str()) {
        (true, "renamed") => " · moved, nothing changed",
        (true, _) => " · GitHub shows no diff",
        (_, "added") => " · new",
        (_, "removed") => " · deleted",
        _ => "",
    };
    let count = |sign: &str, n: u32, color| {
        let el = div().text_color(color).child(format!("{sign}{n}"));
        (n > 0).then_some(el)
    };
    a.text(div(), &a.base.text_style.mono_meta)
        .w_full()
        .px(px(12.))
        .py(px(6.))
        .flex()
        .gap(px(8.))
        .bg(a.base.surface.well.0)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{name}{note}")),
        )
        .children(count("+", file.additions, s.ok.color.0))
        .children(count("−", file.deletions, s.danger.color.0))
}

/// Lines not shown.
pub(super) fn gap(text: String, a: &Appearance) -> Div {
    a.text(div(), &a.base.text_style.code)
        .w_full()
        .px(px(12.))
        .bg(a.base.fill.inset_card.0)
        .text_color(a.base.text.tertiary.0)
        .child(text)
}

pub(super) fn code_line(line: &Line, look: Look, a: &Appearance) -> Div {
    let s = &a.base.status;
    let (sign, color, tint) = match line.op {
        Op::Add => ("+", s.ok.color.0, Some(s.ok.color.alpha(0.10))),
        Op::Del => ("−", s.danger.color.0, Some(s.danger.color.alpha(0.10))),
        _ => ("", a.base.text.tertiary.0, None),
    };
    let number = line.new.or(line.old).map(|n| n.to_string());
    let edge = match look {
        Look { noted: true, .. } => Some(s.danger.color.0),
        Look { marked: true, .. } => Some(a.accent.accent),
        _ => None,
    };
    a.text(div(), &a.base.text_style.code)
        .relative()
        .w_full()
        .flex()
        .pr(px(12.))
        .when_some(tint, |el, tint| el.bg(tint))
        .when(look.marked, |el| el.bg(a.accent.soft))
        .children(edge.map(|color| {
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(2.))
                .bg(color)
        }))
        .child(
            div()
                .w(px(GUTTER))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .text_color(a.base.syntax.line_number.0)
                .child(number.unwrap_or_default()),
        )
        .child(
            div()
                .w(px(22.))
                .flex_shrink_0()
                .flex()
                .justify_center()
                .text_color(color)
                .child(sign),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(a.base.syntax.plain.0)
                .child(line.text.replace('\t', "    ")),
        )
}

/// A line of the agent's, its `code` words set as code.
pub(super) fn said(text: &str, a: &Appearance) -> StyledText {
    let spans: Vec<&str> = text.split('`').collect();
    if spans.len().is_multiple_of(2) {
        return StyledText::new(text.to_string());
    }
    let mut plain = String::with_capacity(text.len());
    let mut code = Vec::new();
    for (i, span) in spans.into_iter().enumerate() {
        let start = plain.len();
        plain.push_str(span);
        if i % 2 == 1 {
            code.push(start..plain.len());
        }
    }
    // A highlight of its own makes each a run, which is what takes a font.
    let runs = code.iter().cloned().map(|r| (r, HighlightStyle::default()));
    StyledText::new(plain)
        .with_highlights(runs.collect::<Vec<_>>())
        .with_font_family_overrides(code.into_iter().map(|r| (r, a.mono.clone())))
}
