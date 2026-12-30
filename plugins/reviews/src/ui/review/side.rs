//! The focused PR's card, the same rows for every PR, and what you send.

use uplink_api::core::card::{Fact, Risk};
use uplink_api::core::change::Answer;
use uplink_api::core::review::Draft;

use super::code::said;
use super::*;

const WIDTH: f32 = 320.;
const NAME: f32 = 78.;

impl ReviewScreen {
    pub(super) fn render_side(
        &self,
        pr: &PrView,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let draft = pr.draft.as_ref();
        let checks = checks(pr.checks.as_deref(), a);
        let s = &a.base.status;
        let size = a
            .text(div(), &a.base.text_style.mono_meta)
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .text_color(a.base.text.secondary.0)
                    .child(api::short(&pr.key).to_string()),
            )
            .child(
                div()
                    .text_color(s.ok.color.0)
                    .child(format!("+{}", pr.additions)),
            )
            .child(
                div()
                    .text_color(s.danger.color.0)
                    .child(format!("−{}", pr.deletions)),
            )
            .child(div().flex_1())
            .child(div().text_color(checks.1).child(checks.0));
        let facts = draft.map_or(&[][..], |d| &d.facts);
        let rows: Vec<AnyElement> = facts
            .iter()
            .enumerate()
            .map(|(i, f)| self.render_fact(i, f, a, cx))
            .collect();
        widgets::panel(Surface::Card, cx)
            .w(px(WIDTH))
            .flex_shrink_0()
            .py(px(16.))
            .px(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(a.hairline(), |el| {
                el.border_l_1().border_color(a.frame.panel.hairline.0)
            })
            .child(size)
            .child(
                div()
                    .id("card")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows)
                    .when(!facts.is_empty(), |el| {
                        el.child(
                            meta(a, "Edit the rows")
                                .id("edit-card")
                                .pt(px(10.))
                                .text_color(a.base.text.tertiary.0)
                                .cursor_pointer()
                                .hover(|el| el.text_color(a.base.text.primary.0))
                                .on_click(|_, window, cx| super::super::edit_card(window, cx)),
                        )
                    }),
            )
            .children(self.render_failed(a))
            .children(self.render_state(pr, a, cx))
            .children(self.render_send(pr, a, cx))
            .child(self.render_links(a, cx))
            .into_any_element()
    }

    /// A row of the card; a click shows the lines behind it.
    fn render_fact(
        &self,
        i: usize,
        f: &Fact,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &a.base.status;
        let same = f.value.trim().is_empty();
        let color = match f.risk {
            _ if same => a.base.text.tertiary.0,
            Risk::None => a.base.text.primary.0,
            Risk::Watch => s.warn.color.0,
            Risk::Bad => s.danger.color.0,
        };
        let at = f.at.clone();
        a.text(div(), &a.base.text_style.body)
            .id(("fact", i))
            .flex_shrink_0()
            .py(px(8.))
            .flex()
            .gap(px(10.))
            .when(i > 0, |el| {
                el.border_t_1().border_color(a.frame.panel.hairline.0)
            })
            .when(!at.is_empty(), |el| {
                el.cursor_pointer()
                    .hover(|el| el.bg(a.base.fill.hover.0))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_lines(&at, cx)))
            })
            .child(
                div()
                    .w(px(NAME))
                    .flex_shrink_0()
                    .text_color(match same {
                        true => a.base.text.tertiary.0,
                        false => a.base.text.secondary.0,
                    })
                    .child(f.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(color)
                    .when(f.risk != Risk::None && !same, |el| {
                        el.font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(match same {
                        true => said("No change", a),
                        false => said(&f.value, a),
                    }),
            )
            .into_any_element()
    }

    /// Where the PR stands, when it is not simply waiting for your answers.
    fn render_state(&self, pr: &PrView, a: &Appearance, cx: &App) -> Option<Div> {
        let stands = Stands::of(pr);
        let reason = match stands {
            Stands::Draft if pr.stale() => {
                "The author pushed since this draft. R asks for a new one.".into()
            }
            Stands::Draft | Stands::Reviewing => return None,
            Stands::Redrafting => format!(
                "A new draft was {}. This one stays until it lands.",
                asked(pr)
            ),
            Stands::Submitted if pr.paused => {
                "Auto re-review is paused for this review: P resumes it, R asks for one now.".into()
            }
            Stands::Submitted if pr.round >= pr.max_rounds => {
                "That was the last round. R asks for one more.".into()
            }
            Stands::Submitted => format!(
                "Round {} starts when every thread is resolved, or 12 hours after your review if the author pushed.",
                pr.round + 1
            ),
        };
        let (icon, color, title) = stands.look(a);
        let title = match stands {
            Stands::Submitted => submitted(pr).unwrap_or(title.into()),
            _ => title.to_string(),
        };
        Some(
            div()
                .flex()
                .gap(px(10.))
                .child(match stands.under_way() {
                    true => widgets::spinner_tile("state", color, 22., cx),
                    false => widgets::tile(icon, color, 22., cx),
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(a.text(div(), &a.base.text_style.row_title).child(title))
                        .child(meta(a, reason)),
                ),
        )
    }

    /// What your answers come to, as the one button that sends it.
    fn render_send(&self, pr: &PrView, a: &Appearance, cx: &mut Context<Self>) -> Option<Div> {
        let name = api::short(&pr.key);
        let draft = pr.draft.as_ref()?;
        let column = div().flex().flex_col().gap(px(8.));
        if pr.section() != Section::Draft {
            let approved = pr.mine.as_ref().is_some_and(|m| m.state == "APPROVED");
            return (!approved).then(|| {
                let label = format!("Approve {name}");
                column.child(self.button(Act::Approve, &label, "⇧A", false, cx))
            });
        }
        let count = |of: fn(&Option<Answer>) -> bool| {
            draft.changes.iter().filter(|c| of(&c.answer)).count()
        };
        let (all, open) = (draft.changes.len(), count(Option::is_none));
        let small = kept_small(draft);
        let blocking = draft.kept().filter(|c| c.blocks()).count();
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let with = |n: usize, what: &str| (n > 0).then(|| format!("{n} {what}{}", s(n)));
        let parts = [
            with(blocking, "comment"),
            with(small, "small comment"),
            (open > 0 && all > 0).then(|| format!("{open} change{} not answered", s(open))),
        ];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        let (label, ready) = match draft.verdict() {
            Some("APPROVE") => (format!("Approve {name}"), true),
            Some("REQUEST_CHANGES") => (format!("Request changes on {name}"), true),
            Some(_) => (format!("Comment on {name}"), true),
            None => (format!("{} of {all} answered", all - open), false),
        };
        let send = match ready {
            true => self.button(Act::Send, &label, "S", true, cx),
            false => widgets::button("send", &label, "S", false, cx)
                .opacity(0.6)
                .on_click(cx.listener(|this, _, w, cx| this.send(w, cx)))
                .into_any_element(),
        };
        let rest = match all {
            0 => Some(format!("Approve {name}")),
            _ => match self.unflagged().len() {
                0 | 1 => None,
                n => Some(format!("Approve the {n} with no note")),
            },
        };
        let rest = rest.map(|label| self.button(Act::Approve, &label, "⇧A", false, cx));
        Some(
            column
                .children(rest)
                .child(send)
                .when(ready && !parts.is_empty(), |el| {
                    el.child(meta(a, format!("With {}", parts.join(" · "))))
                }),
        )
    }

    fn render_failed(&self, a: &Appearance) -> Option<Div> {
        let s = &a.base.status;
        let (act, keys, why) = self.failed.as_ref()?;
        let names: Vec<&str> = keys.iter().map(|k| api::short(k)).collect();
        Some(
            inset(a)
                .bg(a.tint(s.danger))
                .border_color(s.danger.color.0.alpha(0.3))
                .child(
                    a.text(div(), &a.base.text_style.meta)
                        .text_color(s.danger.color.0)
                        .child(format!("{} failed · {}", act.name(), names.join(", "))),
                )
                .child(meta(a, why.clone())),
        )
    }

    fn render_links(&self, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let link = |id: &'static str, key: &str, label: &str| {
            div()
                .id(id)
                .cursor_pointer()
                .child(widgets::hint(key, label, cx))
        };
        let (key, other) = match self.session {
            true => ("⌃1", "Changes"),
            false => ("T", "Session"),
        };
        let ask = link("ask", "Q", "Ask");
        let session = link("session", key, other);
        let github = link("github", "O", "GitHub");
        div()
            .pt(px(10.))
            .border_t_1()
            .border_color(a.frame.panel.hairline.0)
            .flex()
            .justify_between()
            .child(ask.on_click(cx.listener(|this, _, w, cx| this.ask(w, cx))))
            .child(session.on_click(cx.listener(|this, _, w, cx| this.show(!this.session, w, cx))))
            .child(github.on_click(cx.listener(|this, _, _, cx| this.open_on_github(cx))))
    }

    /// `act`'s button: a spinner while it is under way for the focused PR,
    /// dim while anything else is.
    fn button(
        &self,
        act: Act,
        label: &str,
        key: &str,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = act.name();
        match &self.busy {
            Some((doing, keys)) if *doing == act && keys.contains(&self.focus) => {
                widgets::busy_button(id, &under_way(act, keys), cx).into_any_element()
            }
            Some(_) => widgets::button(id, label, key, false, cx)
                .opacity(0.4)
                .cursor_default()
                .into_any_element(),
            None => widgets::button(id, label, key, primary, cx)
                .on_click(cx.listener(move |this, _, w, cx| match act {
                    Act::Approve => this.approve(w, cx),
                    _ => this.send(w, cx),
                }))
                .into_any_element(),
        }
    }
}

// ===== private =====

/// The comments that go with the review and block nothing.
fn kept_small(draft: &Draft) -> usize {
    draft.kept().filter(|c| !c.blocks()).count()
}

/// `2h · changes requested`, once GitHub has the draft.
fn submitted(p: &PrView) -> Option<String> {
    let d = p.draft.as_ref()?;
    let mine = p.mine.as_ref().filter(|m| m.commit == d.head);
    let at = d.submitted.as_deref().or(mine.map(|m| m.at.as_str()))?;
    let state = mine.map(|m| m.state.to_lowercase().replace('_', " "));
    let ago = time::from_rfc3339(at).map(fmt::ago);
    let parts: Vec<String> = [Some("Sent".to_string()), ago, state]
        .into_iter()
        .flatten()
        .collect();
    Some(parts.join(" · "))
}
