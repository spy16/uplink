//! The Diff tab: every file as GitHub shows it, with the draft's comments on
//! their lines. Only the rows in view are drawn.

use gpui::{ListOffset, list};
use gpui_kit::base::Scrollbar;
use uplink_api::core::card::Level;
use uplink_api::core::diff::{File, Line, Op};

use super::*;
use crate::reading::{Reading, Row as PartRow};

const FILES_WIDTH: f32 = 220.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    File(usize),
    Line(usize, usize),
    /// A comment of the draft, by its index.
    Comment(usize),
}

/// Every row of the diff, a comment under its line. A comment whose line the
/// diff does not show comes first in its file.
pub(super) fn rows(reading: &Reading, comments: &[Comment]) -> Vec<Row> {
    let mut out = Vec::new();
    for (f, file) in reading.diff.files.iter().enumerate() {
        out.push(Row::File(f));
        let here: Vec<(usize, &Comment)> = comments
            .iter()
            .enumerate()
            .filter(|(_, c)| c.path == file.path)
            .collect();
        let shown = |c: &Comment| file.lines.iter().any(|l| l.new == Some(c.line));
        let lost = here.iter().filter(|(_, c)| !shown(c));
        out.extend(lost.map(|(ix, _)| Row::Comment(*ix)));
        for (l, line) in file.lines.iter().enumerate() {
            if l > 0 || line.op != Op::Gap || !line.text.is_empty() {
                out.push(Row::Line(f, l));
            }
            let on = here
                .iter()
                .filter(|(_, c)| line.new == Some(c.line) && line.op != Op::Del);
            out.extend(on.map(|(ix, _)| Row::Comment(*ix)));
        }
    }
    out
}

impl ReviewScreen {
    pub(super) fn render_diff(
        &self,
        pr: &PrView,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> (String, AnyElement) {
        let reading = match self.reading(&pr.key) {
            Some(Ok(r)) => r,
            Some(Err(why)) => {
                let why = format!("The diff did not load: {why}");
                return (String::new(), empty(IconName::CircleAlert, &why, a, cx));
            }
            None => {
                let wait = "Getting the diff from GitHub.";
                return (String::new(), empty(IconName::LoaderCircle, wait, a, cx));
            }
        };
        let n = reading.diff.files.len();
        let cut = if reading.diff.cut() {
            " · GitHub gives no more"
        } else {
            ""
        };
        let aside = format!("{n} file{}{cut}", if n == 1 { "" } else { "s" });
        let files: Vec<AnyElement> = reading
            .diff
            .files
            .iter()
            .enumerate()
            .map(|(f, file)| self.render_file(f, file, reading, a, cx))
            .collect();
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .gap(px(12.))
            .child(
                div()
                    .id("files")
                    .w(px(FILES_WIDTH))
                    .flex_shrink_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(files),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(a.frame.radius.button))
                    .border_1()
                    .border_color(a.frame.panel.hairline.0)
                    .bg(a.base.surface.terminal.0)
                    .overflow_hidden()
                    .child(
                        list(
                            self.lines.clone(),
                            cx.processor(|this, ix, _, cx| this.render_row(ix, cx)),
                        )
                        .size_full(),
                    )
                    .child(Scrollbar::vertical(&self.lines)),
            )
            .into_any_element();
        (aside, body)
    }

    fn render_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let a = appearance::get(cx);
        let Some(pr) = self.focused() else {
            return div().into_any_element();
        };
        let (Some(row), Some(Ok(reading))) = (self.rows.get(ix), self.reading(&pr.key)) else {
            return div().into_any_element();
        };
        match *row {
            Row::File(f) => file_row(&reading.diff.files[f], &a)
                .when(ix > 0, |el| el.mt(px(10.)))
                .into_any_element(),
            Row::Line(f, l) => {
                let line = &reading.diff.files[f].lines[l];
                match line.op {
                    Op::Gap => gap(&line.text, &a).into_any_element(),
                    _ => code_line(line, true, false, &a).into_any_element(),
                }
            }
            Row::Comment(ix) => match comments(pr).get(ix).cloned() {
                Some(c) => div()
                    .w_full()
                    .py(px(6.))
                    .px(px(12.))
                    .child(self.render_comment(ix, &c, false, &a, cx))
                    .into_any_element(),
                None => div().into_any_element(),
            },
        }
    }

    /// A file in the list: a dot for the most a chunk asks of you there.
    fn render_file(
        &self,
        f: usize,
        file: &File,
        reading: &Reading,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let asks = |level| {
            let of = reading.parts.iter().filter(|p| p.chunk.level == level);
            of.flat_map(|p| &p.rows).any(|r| *r == PartRow::File(f))
        };
        let dot = match () {
            () if asks(Level::Read) => a.accent.accent,
            () if asks(Level::Glance) => a.accent.line,
            () => a.base.progress_pips.empty.0,
        };
        let (dir, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
        a.text(div(), &a.base.text_style.meta)
            .id(("file", f))
            .py(px(5.))
            .px(px(8.))
            .flex()
            .gap(px(8.))
            .rounded(px(a.frame.radius.control))
            .cursor_pointer()
            .hover(|el| el.bg(a.base.fill.hover.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.show_row(Row::File(f), 0);
                cx.notify();
            }))
            .child(
                div()
                    .mt(px(5.))
                    .size(px(7.))
                    .flex_shrink_0()
                    .rounded(px(2.))
                    .bg(dot),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(name.to_string()))
                    .when(!dir.is_empty(), |el| {
                        el.child(
                            div()
                                .truncate()
                                .text_color(a.base.text.tertiary.0)
                                .child(dir.to_string()),
                        )
                    }),
            )
            .child(
                a.text(div(), &a.base.text_style.mono_meta)
                    .text_color(a.base.text.secondary.0)
                    .child((file.additions + file.deletions).to_string()),
            )
            .into_any_element()
    }

    /// Puts `row` near the top of the Diff tab, under `above` rows.
    pub(super) fn show_row(&self, row: Row, above: usize) {
        if let Some(ix) = self.rows.iter().position(|r| *r == row) {
            self.lines.scroll_to(ListOffset {
                item_ix: ix.saturating_sub(above),
                offset_in_item: px(0.),
            });
        }
    }

    /// The draft or its diff changed: draws the rows again, from the top when
    /// they are not the same rows.
    pub(super) fn lay_rows(&mut self) {
        let rows = match (self.focused(), self.reading(&self.focus)) {
            (Some(pr), Some(Ok(reading))) => rows(reading, comments(pr)),
            _ => Vec::new(),
        };
        if rows == self.rows {
            self.lines.remeasure();
        } else {
            self.lines.reset(rows.len());
            self.rows = rows;
        }
    }
}

// ===== shared with the chunks =====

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
    a.text(div(), &a.base.text_style.mono_meta)
        .w_full()
        .px(px(12.))
        .py(px(7.))
        .flex()
        .gap(px(8.))
        .bg(a.base.surface.well.0)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(format!("{name}{note}")),
        )
        .child(
            div()
                .text_color(s.ok.color.0)
                .child(format!("+{}", file.additions)),
        )
        .child(
            div()
                .text_color(s.danger.color.0)
                .child(format!("−{}", file.deletions)),
        )
}

/// Lines not shown, and the code the next hunk is in.
pub(super) fn gap(text: &str, a: &Appearance) -> Div {
    a.text(div(), &a.base.text_style.code)
        .w_full()
        .px(px(12.))
        .bg(a.base.fill.inset_card.0)
        .text_color(a.base.text.tertiary.0)
        .truncate()
        .child(format!("⋯ {text}"))
}

/// A line with its number, or both sides' when `both`; `picked` when the
/// pseudocode points at it.
pub(super) fn code_line(line: &Line, both: bool, picked: bool, a: &Appearance) -> Div {
    let s = &a.base.status;
    let (sign, color, tint) = match line.op {
        Op::Add => ("+", s.ok.color.0, Some(s.ok.color.alpha(0.10))),
        Op::Del => ("−", s.danger.color.0, Some(s.danger.color.alpha(0.10))),
        _ => ("", a.base.text.tertiary.0, None),
    };
    let number = |n: Option<u32>| {
        div()
            .w(px(GUTTER))
            .flex_shrink_0()
            .flex()
            .justify_end()
            .text_color(a.base.syntax.line_number.0)
            .child(n.map(|n| n.to_string()).unwrap_or_default())
    };
    a.text(div(), &a.base.text_style.code)
        .w_full()
        .flex()
        .pr(px(12.))
        .when_some(tint, |el, tint| el.bg(tint))
        .when(picked, |el| el.bg(a.accent.soft))
        .map(|el| match both {
            true => el.child(number(line.old)).child(number(line.new)),
            false => el.child(number(line.new)),
        })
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
