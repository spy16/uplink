//! The Chunks tab: the diff split by what it does, one part open at a time,
//! its pseudocode beside its code.

use std::collections::BTreeSet;

use uplink_api::core::card::{Level, Mark, Step};
use uplink_api::core::review::Draft;

use super::diff::{code_line, file_row, gap};
use super::*;
use crate::reading::{Part, Reading, Row};

const TAG: f32 = 62.;
/// Rows of code a part shows before "Show all".
const MOST_ROWS: usize = 60;

impl ReviewScreen {
    pub(super) fn render_chunks(
        &self,
        pr: &PrView,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> (String, AnyElement) {
        let Some(draft) = &pr.draft else {
            let wait = "The session is reading this PR.";
            return (String::new(), empty(IconName::LoaderCircle, wait, a, cx));
        };
        let reading = match self.reading(&pr.key) {
            Some(Ok(r)) => r,
            Some(Err(why)) => return (String::new(), self.render_unread(draft, why, a, cx)),
            None => {
                let wait = "Getting the diff from GitHub.";
                return (String::new(), empty(IconName::LoaderCircle, wait, a, cx));
            }
        };
        let to_read = |p: &&Part| p.chunk.level == Level::Read;
        let n = reading.parts.iter().filter(to_read).count();
        let (read, whole) = reading.sizes();
        let aside = match n {
            0 => String::new(),
            n => format!(
                "Read {n} chunk{} · {read} of {whole} lines",
                if n == 1 { "" } else { "s" }
            ),
        };
        let mut items: Vec<AnyElement> = reading
            .parts
            .iter()
            .enumerate()
            .map(|(i, p)| self.render_part(i, p, draft, reading, a, cx))
            .collect();
        if items.is_empty() {
            items.push(
                meta(
                    a,
                    "This draft has no chunks. Press R for a new one, or ⌃2 for the diff.",
                )
                .into_any_element(),
            );
        }
        items.push(self.render_rest(pr, draft, &reading.loose, a, cx));
        let body = div()
            .id("chunks")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.parts_scroll)
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(items)
            .into_any_element();
        (aside, body)
    }

    fn render_part(
        &self,
        i: usize,
        part: &Part,
        draft: &Draft,
        reading: &Reading,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &a.base.status;
        let open = self.at.part == Some(i);
        let blocks = part.comments.iter().any(|&c| {
            let c = &draft.comments[c];
            !c.dropped && c.severity == "blocking"
        });
        let (tag, fg, bg) = match part.chunk.level {
            _ if blocks => ("Blocking", s.danger.color.0, a.tint(s.danger)),
            _ if part.left_out => ("Left out", s.warn.color.0, a.tint(s.warn)),
            Level::Read => ("Read", a.base.owner_tag.agent.color.0, a.accent.soft),
            Level::Glance => ("Glance", a.base.text.secondary.0, a.base.fill.raised.0),
            Level::Skip => ("Skip", a.base.text.tertiary.0, a.base.fill.raised.0),
        };
        let seen = self.seen.contains(&(self.focus.clone(), i));
        let files = part.files(&reading.diff);
        let place = match files.as_slice() {
            [one] => one.rsplit('/').next().unwrap_or(one).to_string(),
            many => format!("{} files", many.len()),
        };
        let head = div()
            .id(("chunk", i))
            .py(px(11.))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(12.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_part(i, cx)))
            .child(
                div()
                    .w(px(TAG))
                    .flex_shrink_0()
                    .flex()
                    .child(widgets::pill(tag, fg, bg, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        a.text(div(), &a.base.text_style.row_title)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(part.chunk.title.clone()),
                    )
                    .when(!part.chunk.why.is_empty(), |el| {
                        el.child(meta(a, part.chunk.why.clone()))
                    }),
            )
            .child(
                a.text(div(), &a.base.text_style.mono_meta)
                    .flex_shrink_0()
                    .text_color(a.base.text.secondary.0)
                    .child(format!("{place} · {}", part.size)),
            )
            .when(seen && !open, |el| {
                el.child(
                    Icon::new(IconName::Check)
                        .size(px(a.base.icon.size_small))
                        .text_color(s.ok.color.0),
                )
            });
        div()
            .flex_shrink_0()
            .rounded(px(a.frame.radius.panel))
            .border_1()
            .border_color(match open {
                true => a.accent.line,
                false => a.frame.panel.hairline.0,
            })
            .bg(a.base.surface.card.0)
            .when(part.chunk.level == Level::Skip && !open, |el| {
                el.bg(a.base.fill.inset_card.0)
            })
            .child(head)
            .when(open, |el| {
                el.child(self.render_open(i, part, draft, reading, a, cx))
            })
            .into_any_element()
    }

    /// An open part: pseudocode beside code while both fit, then its comments.
    fn render_open(
        &self,
        i: usize,
        part: &Part,
        draft: &Draft,
        reading: &Reading,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> Div {
        let picked = self
            .step
            .and_then(|n| part.chunk.plain.get(n))
            .map(|s| reading.named(&s.at))
            .unwrap_or_default();
        let plain: Vec<AnyElement> = part
            .chunk
            .plain
            .iter()
            .enumerate()
            .map(|(n, s)| self.render_step(n, s, a, cx))
            .collect();
        let comments: Vec<AnyElement> = part
            .comments
            .iter()
            .map(|&ix| self.render_comment(ix, &draft.comments[ix], false, a, cx))
            .collect();
        let code = self.render_code(i, part, reading, &picked, a, cx);
        div()
            .px(px(14.))
            .pb(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(px(10.))
                    .when(!plain.is_empty(), |el| {
                        el.child(
                            div()
                                .flex_grow(1.)
                                .flex_basis(px(280.))
                                .min_w(px(260.))
                                .py(px(8.))
                                .rounded(px(a.frame.radius.button))
                                .bg(a.base.surface.well.0)
                                .children(plain),
                        )
                    })
                    .child(code),
            )
            .children(comments)
            .child(
                div()
                    .id(("ask", i))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, w, cx| this.ask(w, cx)))
                    .child(widgets::keycap("Q", cx))
                    .child(meta(a, "Ask the reviewer about this chunk")),
            )
    }

    /// One line of pseudocode; a click marks its lines in the code.
    fn render_step(
        &self,
        n: usize,
        step: &Step,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &a.base.status;
        let (sign, color, tint) = match step.op {
            Mark::Same => ("", a.base.text.tertiary.0, None),
            Mark::New => ("+", s.ok.color.0, Some(a.tint(s.ok))),
            Mark::Gone => ("−", s.danger.color.0, Some(a.tint(s.danger))),
            Mark::Wrong => ("!", s.warn.color.0, Some(a.tint(s.warn))),
        };
        let deep = step.text.len() - step.text.trim_start().len();
        let picked = self.step == Some(n);
        a.text(div(), &a.base.text_style.body)
            .id(("step", n))
            .px(px(12.))
            .py(px(3.))
            .flex()
            .gap(px(8.))
            .when_some(tint, |el, tint| el.bg(tint))
            .when(picked, |el| el.bg(a.accent.soft))
            .when(!step.at.is_empty(), |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.step = (this.step != Some(n)).then_some(n);
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .w(px(10.))
                    .flex_shrink_0()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(sign),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(deep as f32 * 7.))
                    .when(step.op == Mark::Wrong, |el| {
                        el.font_weight(gpui::FontWeight::SEMIBOLD).text_color(color)
                    })
                    .child(step.text.trim_start().to_string()),
            )
            .into_any_element()
    }

    fn render_code(
        &self,
        i: usize,
        part: &Part,
        reading: &Reading,
        picked: &BTreeSet<(usize, usize)>,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (self.focus.clone(), i);
        let all = self.whole.contains(&key) || part.rows.len() <= MOST_ROWS + 10;
        let shown = if all { part.rows.len() } else { MOST_ROWS };
        let many = part
            .rows
            .iter()
            .filter(|r| matches!(r, Row::File(_)))
            .count()
            > 1;
        let rows = part.rows[..shown].iter().filter_map(|r| match *r {
            Row::File(f) => {
                let file = &reading.diff.files[f];
                (many || file.lines.is_empty()).then(|| file_row(file, a).into_any_element())
            }
            Row::Line(f, l) => {
                let line = &reading.diff.files[f].lines[l];
                Some(code_line(line, false, picked.contains(&(f, l)), a).into_any_element())
            }
            Row::Gap => Some(gap("", a).into_any_element()),
        });
        div()
            .flex_grow(1.6)
            .flex_basis(px(440.))
            .min_w(px(320.))
            .py(px(6.))
            .rounded(px(a.frame.radius.button))
            .border_1()
            .border_color(a.frame.panel.hairline.0)
            .bg(a.base.surface.terminal.0)
            .overflow_hidden()
            .children(rows)
            .when(!all, |el| {
                el.child(
                    meta(
                        a,
                        format!("Show all · {} more rows", part.rows.len() - shown),
                    )
                    .id(("all", i))
                    .px(px(12.))
                    .pt(px(6.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.whole.insert(key.clone());
                        cx.notify();
                    })),
                )
            })
            .into_any_element()
    }

    /// What goes with the comments: the review's body, and the comments no
    /// chunk shows.
    fn render_rest(
        &self,
        pr: &PrView,
        draft: &Draft,
        loose: &[usize],
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loose: Vec<AnyElement> = loose
            .iter()
            .map(|&ix| self.render_comment(ix, &draft.comments[ix], true, a, cx))
            .collect();
        let note = self.review.as_ref().map(|r| r.note.trim().to_string());
        let overview = draft.card.is_some() && !draft.overview.trim().is_empty();
        div()
            .flex_shrink_0()
            .pt(px(8.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(loose)
            .when(!draft.summary.trim().is_empty(), |el| {
                el.child(inset(a).child(meta(a, "What you send · E to edit")).child(
                    TextView::markdown(
                        SharedString::from(format!("summary-{}", pr.key)),
                        draft.summary.clone(),
                    ),
                ))
            })
            .when(overview, |el| {
                el.child(
                    inset(a)
                        .child(meta(a, "How it is built"))
                        .child(TextView::markdown(
                            SharedString::from(format!("overview-{}", pr.key)),
                            draft.overview.clone(),
                        )),
                )
            })
            .children(note.filter(|n| !n.is_empty()).map(|n| {
                inset(a)
                    .child(meta(a, "Your note"))
                    .child(a.text(div(), &a.base.text_style.body).child(n))
            }))
            .into_any_element()
    }

    /// A draft whose diff could not be read: its comments with the lines the
    /// agent quoted.
    fn render_unread(
        &self,
        draft: &Draft,
        why: &SharedString,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let comments: Vec<AnyElement> = draft
            .comments
            .iter()
            .enumerate()
            .map(|(ix, c)| self.render_comment(ix, c, true, a, cx))
            .collect();
        div()
            .id("unread")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.parts_scroll)
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                a.text(div(), &a.base.text_style.body)
                    .text_color(a.base.status.danger.color.0)
                    .child(format!("The diff did not load: {why}")),
            )
            .children(comments)
            .into_any_element()
    }
}
