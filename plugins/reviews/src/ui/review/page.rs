//! What the focused PR changes: a card per change with its rule, your answer
//! and, when asked for, its code; then the lines nothing asks you about.

use uplink_api::core::change::{Answer, Change, Mark, Step};
use uplink_api::core::diff::Op;
use uplink_api::core::review::Draft;

use super::code::{Look, code_line, file_row, gap, said};
use super::stay::Stay;
use super::*;
use crate::reading::{Part, Reading, Row};

impl ReviewScreen {
    pub(super) fn render_page(
        &self,
        pr: &PrView,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(draft) = &pr.draft else {
            let wait = "The session is reading this PR.";
            return empty(IconName::LoaderCircle, wait, a, cx);
        };
        let Some(reading) = &self.reading else {
            return match self.diffs.get(&pr.key).and_then(|g| g.diff.as_ref()) {
                Some(Err(why)) => {
                    let why = format!("The code did not load: {why}");
                    empty(IconName::CircleAlert, &why, a, cx)
                }
                _ => {
                    let wait = "Getting the code from GitHub.";
                    empty(IconName::LoaderCircle, wait, a, cx)
                }
            };
        };
        let s = &a.base.status;
        let by_you = self.review.as_ref().filter(|r| !r.auto);
        let note = by_you.map(|r| r.note.trim().to_string());
        let say = |label: &str, text: String, tint: Option<gpui::Hsla>| {
            inset(a)
                .when_some(tint, |el, tint| el.bg(tint))
                .child(meta(a, label.to_string()))
                .child(a.text(div(), &a.base.text_style.body).child(said(&text, a)))
        };
        let raised = pr.raised.clone().filter(|_| pr.section() == Section::Draft);
        let sends_body = matches!(draft.verdict(), Some(v) if v != "APPROVE");
        let parts: Vec<AnyElement> = reading
            .parts
            .iter()
            .enumerate()
            .map(|(i, p)| self.render_part(i, p, draft, reading, a, cx))
            .collect();
        div()
            .id("changes")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(raised.map(|why| say("Needs you", why, Some(a.tint(s.warn)))))
            .children(
                note.filter(|n| !n.is_empty())
                    .map(|n| say("Your note", n, None)),
            )
            .when(draft.changes.is_empty(), |el| {
                el.child(inset(a).child(TextView::markdown(
                    SharedString::from(format!("overview-{}", pr.key)),
                    draft.overview.clone(),
                )))
            })
            .children(parts)
            .when(sends_body && pr.section() == Section::Draft, |el| {
                el.child(
                    inset(a)
                        .id("body")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, w, cx| this.edit(w, cx)))
                        .child(meta(a, "Goes with it · E to edit"))
                        .child(TextView::markdown(
                            SharedString::from(format!("summary-{}", pr.key)),
                            plain(&draft.summary),
                        )),
                )
            })
            .into_any_element()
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
        let here = self.at == i;
        let open = self.open == Some(i);
        let change = part.change.map(|ix| &draft.changes[ix]);
        let answer = change.and_then(|c| c.answer);
        let body = match (change, answer) {
            (Some(c), Some(answer)) if !open => {
                return self.render_answered(i, part, c, answer, draft, a, cx);
            }
            (Some(c), _) => self.render_change(i, part, c, draft, reading, a, cx),
            (None, _) => self.render_rest(i, part, draft, reading, a, cx),
        };
        frame(here, a)
            .id(("part", i))
            .py(px(14.))
            .px(px(16.))
            .flex_col()
            .gap(px(10.))
            .on_click(cx.listener(move |this, _, _, cx| this.go(i, cx)))
            .when(here, |el| el.child(self.scroll_here(Reveal::Part)))
            .child(body)
            .into_any_element()
    }

    /// A change with your answer: one line, until you open or take it back.
    #[allow(clippy::too_many_arguments)]
    fn render_answered(
        &self,
        i: usize,
        part: &Part,
        c: &Change,
        answer: Answer,
        draft: &Draft,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &a.base.status;
        let here = self.at == i;
        let (icon, color) = match answer {
            Answer::Approved => (IconName::CircleCheck, s.ok.color.0),
            Answer::Declined => (IconName::CircleX, s.danger.color.0),
        };
        let why = self.why(part, draft).filter(|_| answer == Answer::Declined);
        frame(here, a)
            .id(("part", i))
            .py(px(9.))
            .px(px(16.))
            .items_center()
            .gap(px(10.))
            .on_click(cx.listener(move |this, _, _, cx| this.go(i, cx)))
            .when(here, |el| el.child(self.scroll_here(Reveal::Part)))
            .child(
                Icon::new(icon)
                    .size(px(a.base.icon.size))
                    .flex_shrink_0()
                    .text_color(color),
            )
            .child(
                a.text(div(), &a.base.text_style.body)
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_color(a.base.text.secondary.0)
                            .child(said(&c.title, a)),
                    )
                    .children(why.map(|w| div().truncate().child(said(&first_line(&w), a)))),
            )
            .when(self.answerable(), |el| {
                el.child(
                    choice(("undo", i), "Undo", "U", here, a, cx).on_click(cx.listener(
                        move |this, _, w, cx| {
                            cx.stop_propagation();
                            this.answer(vec![i], None, "", w, cx);
                        },
                    )),
                )
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_change(
        &self,
        i: usize,
        part: &Part,
        c: &Change,
        draft: &Draft,
        reading: &Reading,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> Div {
        let here = self.at == i;
        let open = self.open == Some(i);
        let steps: Option<AnyElement> = (!c.steps.is_empty()).then(|| {
            let steps = c.steps.iter().enumerate();
            let steps: Vec<_> = steps
                .map(|(n, s)| self.render_step(i, n, s, a, cx))
                .collect();
            div()
                .w_full()
                .py(px(6.))
                .rounded(px(a.frame.radius.button))
                .bg(a.base.surface.well.0)
                .children(steps)
                .into_any_element()
        });
        let answers = self.answerable().then(|| {
            let approve = choice(("approve", i), "Approve", "A", here, a, cx);
            let decline = choice(("decline", i), "Decline", "D", here, a, cx);
            [
                approve.on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.answer(vec![i], Some(Answer::Approved), "", w, cx);
                })),
                decline.on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.decline(i, w, cx);
                })),
            ]
        });
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(answers.into_iter().flatten())
            .child(self.code_button(i, "Review code", a, cx))
            .child(meta(a, extent(part)));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(heading(&c.title, &c.text, a))
            .children(self.render_notes(part, draft, a, cx))
            .map(|el| match open {
                true => el.child(buttons).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(px(10.))
                        .children(steps.map(|child| Stay {
                            child,
                            scroll: self.scroll.clone(),
                        }))
                        .child(self.render_code(part, draft, reading, a, cx)),
                ),
                false => el
                    .children(steps.map(|s| div().flex().child(s)))
                    .child(buttons),
            })
    }

    /// The changed lines in no change; the whole diff for a draft from before
    /// there were changes.
    fn render_rest(
        &self,
        i: usize,
        part: &Part,
        draft: &Draft,
        reading: &Reading,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> Div {
        let (title, text) = match draft.changes.is_empty() {
            true => (
                "All the code",
                "This draft is from before the list of changes. R asks for a new one.",
            ),
            false => ("Everything else", draft.rest.as_str()),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(heading(title, text, a))
            .children(self.render_notes(part, draft, a, cx))
            .when(self.open == Some(i), |el| {
                el.child(self.render_code(part, draft, reading, a, cx))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(self.code_button(i, "Show", a, cx))
                    .child(meta(a, extent(part))),
            )
    }

    fn code_button(
        &self,
        i: usize,
        label: &str,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (label, key) = match self.open == Some(i) {
            true => ("Hide code", "esc"),
            false => (label, "⏎"),
        };
        choice(("code", i), label, key, self.at == i, a, cx).on_click(cx.listener(
            move |this, _, _, cx| {
                cx.stop_propagation();
                this.at = i;
                this.toggle_code(cx);
            },
        ))
    }

    /// The agent's comments to read before the code.
    fn render_notes(
        &self,
        part: &Part,
        draft: &Draft,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = &a.base.status;
        let notes = part.notes.iter();
        notes
            .map(|&ix| {
                let c = &draft.comments[ix];
                let tint = match c.blocks() {
                    true => a.tint(s.danger),
                    false => a.base.fill.inset_card.0,
                };
                let at = vec![format!("{}:{}", c.path, c.line)];
                inset(a)
                    .id(("note", ix))
                    .bg(tint)
                    .gap(px(4.))
                    .cursor_pointer()
                    .when(c.dropped, |el| el.opacity(0.55))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.show_lines(&at, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(meta(a, "Reviewer’s note").flex_shrink_0())
                            .child(
                                a.text(div(), &a.base.text_style.mono_meta)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(a.base.text.tertiary.0)
                                    .child(format!("{}:{}", c.path, c.line)),
                            )
                            .when(part.change.is_none(), |el| {
                                el.children(self.drop_link(ix, c, a, cx))
                            }),
                    )
                    .child(TextView::markdown(
                        SharedString::from(format!("note-{ix}-{}", self.focus)),
                        c.body.clone(),
                    ))
                    .into_any_element()
            })
            .collect()
    }

    /// One line of the rule; a click marks its lines in the code.
    fn render_step(
        &self,
        i: usize,
        n: usize,
        step: &Step,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &a.base.status;
        let (sign, color, tint) = match step.op {
            Mark::Same => ("", a.base.text.tertiary.0, None),
            Mark::New => ("+", s.ok.color.0, Some(s.ok.color.alpha(0.10))),
            Mark::Gone => ("−", s.danger.color.0, Some(s.danger.color.alpha(0.10))),
        };
        let deep = step.text.len() - step.text.trim_start().len();
        let picked = self.open == Some(i) && self.step == Some(n);
        a.text(div(), &a.base.text_style.body)
            .id(SharedString::from(format!("step-{i}-{n}")))
            .px(px(12.))
            .py(px(2.))
            .flex()
            .gap(px(8.))
            .when_some(tint, |el, tint| el.bg(tint))
            .when(picked, |el| el.bg(a.accent.soft))
            .when(!step.at.is_empty(), |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.show_step(i, n, cx);
                    }))
            })
            .child(
                div()
                    .w(px(10.))
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(sign),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(deep as f32 * 8.))
                    .child(said(step.text.trim_start(), a)),
            )
            .into_any_element()
    }

    fn render_code(
        &self,
        part: &Part,
        draft: &Draft,
        reading: &Reading,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (rows, left) = part.shown(self.more);
        let notes: Vec<&Comment> = part.notes.iter().map(|&i| &draft.comments[i]).collect();
        let first = rows
            .iter()
            .find(|r| matches!(r, Row::Line(at) if self.marked.contains(at)));
        let rows: Vec<AnyElement> = rows
            .iter()
            .map(|r| match *r {
                Row::File(f) => file_row(&reading.diff.files[f], a).into_any_element(),
                Row::Gap => gap("⋯".into(), a).into_any_element(),
                Row::Fold(n) => gap(format!("−  Removed: {n} lines. Show"), a)
                    .id("fold")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.show_more(cx);
                    }))
                    .into_any_element(),
                Row::Line(at) => {
                    let file = &reading.diff.files[at.0];
                    let line = &file.lines[at.1];
                    let on = |c: &&Comment| c.path == file.path && line.new == Some(c.line);
                    let look = Look {
                        marked: self.marked.contains(&at),
                        noted: line.op != Op::Del && notes.iter().any(on),
                    };
                    code_line(line, look, a)
                        .when(first == Some(r), |el| {
                            el.child(self.scroll_here(Reveal::Lines))
                        })
                        .into_any_element()
                }
                Row::Comment(ix) => self
                    .render_small(ix, &draft.comments[ix], a, cx)
                    .into_any_element(),
            })
            .collect();
        div()
            .flex_grow(1.8)
            .flex_basis(px(460.))
            .min_w(px(320.))
            .rounded(px(a.frame.radius.button))
            .border_1()
            .border_color(a.frame.panel.hairline.0)
            .bg(a.base.surface.terminal.0)
            .overflow_hidden()
            .children(rows)
            .when(left > 0, |el| {
                el.child(
                    meta(a, format!("Show more · {left} rows left"))
                        .id("more")
                        .px(px(12.))
                        .py(px(6.))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.show_more(cx);
                        })),
                )
            })
            .into_any_element()
    }

    /// Keeps or drops a comment that no answer of yours speaks for.
    fn drop_link(
        &self,
        ix: usize,
        c: &Comment,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let label = if c.dropped { "Put back" } else { "Drop" };
        self.answerable().then(|| {
            meta(a, label)
                .id(("drop", ix))
                .flex_shrink_0()
                .cursor_pointer()
                .hover(|el| el.text_color(a.base.text.primary.0))
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.toggle(ix, w, cx);
                }))
        })
    }

    /// A comment that blocks nothing, under its line.
    fn render_small(&self, ix: usize, c: &Comment, a: &Appearance, cx: &mut Context<Self>) -> Div {
        a.text(div(), &a.base.text_style.body)
            .w_full()
            .px(px(12.))
            .py(px(6.))
            .flex()
            .items_start()
            .gap(px(10.))
            .bg(a.base.fill.raised.0)
            .child(meta(a, "Small").flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(c.dropped, |el| el.opacity(0.5).line_through())
                    .child(c.body.clone()),
            )
            .children(self.drop_link(ix, c, a, cx))
    }

    /// Laid over what [`ReviewScreen::reveal`] names: scrolls just far enough
    /// to show all of it, or its top when it is too tall.
    fn scroll_here(&self, what: Reveal) -> impl IntoElement + use<> {
        let (asked, scroll) = (self.reveal.clone(), self.scroll.clone());
        canvas(
            move |at, window, _| {
                if asked.get() != Some(what) {
                    return;
                }
                asked.set(None);
                let view = scroll.bounds();
                let margin = match what {
                    Reveal::Part => px(8.),
                    Reveal::Lines => view.size.height * 0.3,
                };
                let over = view.top() - at.top() + margin;
                let under = at.bottom() - view.bottom() + margin;
                let by = match () {
                    () if over > px(0.) => over,
                    () if under > px(0.) => -under.min(at.top() - view.top() - px(8.)),
                    () => return,
                };
                scroll.set_offset(scroll.offset() + point(px(0.), by));
                window.request_animation_frame();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

// ===== private =====

/// A card in the list, in the accent when it is the highlighted one.
fn frame(here: bool, a: &Appearance) -> Div {
    div()
        .relative()
        .flex_shrink_0()
        .flex()
        .rounded(px(a.frame.radius.panel))
        .border_1()
        .border_color(match here {
            true => a.accent.line,
            false => a.frame.panel.hairline.0,
        })
        .bg(a.base.surface.card.0)
        .when(here, |el| {
            el.shadow(vec![BoxShadow {
                color: a.accent.glow,
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(2.),
                inset: false,
            }])
        })
}

fn heading(title: &str, text: &str, a: &Appearance) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            a.text(div(), &a.base.text_style.heading)
                .child(said(title, a)),
        )
        .when(!text.trim().is_empty(), |el| {
            el.child(
                a.text(div(), &a.base.text_style.body)
                    .text_color(a.base.text.secondary.0)
                    .child(said(text, a)),
            )
        })
}

/// A small button; its key shows on the highlighted card, where it works.
fn choice(
    id: impl Into<gpui::ElementId>,
    label: &str,
    key: &str,
    here: bool,
    a: &Appearance,
    cx: &App,
) -> Stateful<Div> {
    a.text(div(), &a.base.text_style.meta)
        .id(id)
        .h(px(28.))
        .px(px(10.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(7.))
        .rounded(px(a.frame.radius.control))
        .bg(a.base.fill.raised.0)
        .cursor_pointer()
        .hover(|el| el.bg(a.base.fill.hover.0))
        .child(label.to_string())
        .when(here, |el| el.child(widgets::keycap(key, cx)))
}

/// `84 lines in 3 files`.
fn extent(part: &Part) -> String {
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let (n, f) = (part.size, part.files);
    format!("{n} line{} in {f} file{}", s(n), s(f))
}

/// GitHub's alerts as quotes: without the `[!WARNING]` only GitHub draws.
fn plain(text: &str) -> String {
    let lines = text.lines().filter(|l| !l.starts_with("> [!"));
    lines.collect::<Vec<_>>().join("\n")
}

fn first_line(text: &str) -> String {
    text.trim().lines().next().unwrap_or_default().to_string()
}
