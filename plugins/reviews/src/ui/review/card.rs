//! The focused PR's impact card, and what you can do with it.

use uplink_api::core::card::{Basis, Card, Fact, Gauge, Risk};

use super::*;

const WIDTH: f32 = 340.;
const DELTA: f32 = 82.;

impl ReviewScreen {
    pub(super) fn render_card(
        &self,
        pr: &PrView,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let draft = pr.draft.as_ref();
        let body = match draft.and_then(|d| d.card.as_ref()) {
            Some(card) => self.render_facts(card, a, cx).into_any_element(),
            None => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    a.text(div(), &a.base.text_style.heading)
                        .child(pr.title.clone()),
                )
                .children(
                    draft
                        .filter(|d| !d.overview.trim().is_empty())
                        .map(|d| TextView::markdown("overview", d.overview.clone())),
                )
                .into_any_element(),
        };
        widgets::panel(Surface::Card, cx)
            .w(px(WIDTH))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .when(a.hairline(), |el| {
                el.border_r_1().border_color(a.frame.panel.hairline.0)
            })
            .child(
                div()
                    .id("card")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(self.render_about(pr, a, cx))
                    .child(body),
            )
            .child(self.render_decide(pr, a, cx))
            .into_any_element()
    }

    /// The PR's name, kinds, size and checks, and who wrote it.
    fn render_about(&self, pr: &PrView, a: &Appearance, cx: &App) -> Div {
        let checks = checks(pr.checks.as_deref(), a);
        let kinds = pr.draft.iter().flat_map(|d| &d.kinds);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                a.text(div(), &a.base.text_style.mono_meta)
                    .text_color(a.base.text.secondary.0)
                    .child(format!(
                        "{} · {} · {}",
                        api::short(&pr.key),
                        pr.author,
                        pr.size()
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(kinds.map(|k| badge(k, a, cx)))
                    .child(widgets::pill(
                        format!("checks {}", checks.0),
                        checks.1,
                        checks.1.alpha(0.12),
                        cx,
                    )),
            )
    }

    fn render_facts(&self, card: &Card, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let hairline = a.frame.panel.hairline.0;
        let facts: Vec<AnyElement> = card
            .facts
            .iter()
            .enumerate()
            .map(|(i, f)| self.render_fact(i, f, a, cx))
            .collect();
        let gauges = [
            ("Reach", &card.reach),
            ("Undo", &card.undo),
            ("Proof", &card.proof),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                a.text(div(), &a.base.text_style.heading)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(card.headline.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(facts)
                    .when(!card.untouched.is_empty(), |el| {
                        el.child(
                            meta(a, format!("Not touched: {}", card.untouched.join(", ")))
                                .pt(px(10.))
                                .border_t_1()
                                .border_color(hairline),
                        )
                    }),
            )
            .child(
                div()
                    .py(px(11.))
                    .px(px(13.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(px(a.frame.radius.button))
                    .bg(a.base.surface.well.0)
                    .children(gauges.map(|(name, g)| gauge(name, g, a))),
            )
    }

    /// What changes, how much, and whether the lines prove it; a click opens
    /// the chunk behind it.
    fn render_fact(
        &self,
        i: usize,
        f: &Fact,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &a.base.status;
        let color = match f.risk {
            Risk::Bad => s.danger.color.0,
            Risk::Watch => s.warn.color.0,
            Risk::None => a.base.text.primary.0,
        };
        let size = if f.delta.chars().count() > 6 {
            14.
        } else {
            20.
        };
        let at = f.at.clone();
        div()
            .id(("fact", i))
            .py(px(10.))
            .flex()
            .gap(px(12.))
            .border_t_1()
            .border_color(a.frame.panel.hairline.0)
            .cursor_pointer()
            .hover(|el| el.bg(a.base.fill.hover.0))
            .on_click(cx.listener(move |this, _, _, cx| this.open_at(&at, cx)))
            .child(
                div()
                    .w(px(DELTA))
                    .flex_shrink_0()
                    .text_size(px(size))
                    .line_height(relative(1.2))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(f.delta.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        a.text(div(), &a.base.text_style.body)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(f.what.clone()),
                    )
                    .child(meta(a, f.detail.clone()))
                    .when(f.basis == Basis::Estimated, |el| {
                        el.child(
                            a.text(div(), &a.base.text_style.meta)
                                .text_color(a.base.text.tertiary.0)
                                .child("Estimate, not proved by the code"),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Where the draft stands, what blocks sending it, and the buttons, each
    /// named for the PR it acts on.
    fn render_decide(&self, pr: &PrView, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let s = &a.base.status;
        let name = api::short(&pr.key);
        let verdict = Verdict::of(pr);
        let doing = self.doing(&pr.key);
        let draft = pr.draft.as_ref();
        let (icon, color, title) = verdict.look(a);
        let title = match (&self.busy, doing) {
            (Some((act, keys)), Some(_)) => under_way(*act, keys),
            _ => title.to_string(),
        };
        let working = doing.is_some() || verdict.under_way();
        let sends = match draft.is_some_and(|d| d.blocking()) {
            true => "Request changes",
            false => "Submit review",
        };
        let submit = (Act::Submit, format!("{sends} · {name}"), "S");
        let approve = (Act::Approve, format!("Approve {name}"), "A");
        let acts = match verdict {
            Verdict::Reviewing => vec![],
            Verdict::Clean => vec![approve, submit],
            Verdict::Blocking | Verdict::Redrafting => vec![submit, approve],
            Verdict::Submitted => vec![approve],
        };
        let primary = matches!(verdict, Verdict::Clean | Verdict::Blocking);
        let mut buttons: Vec<AnyElement> = acts
            .into_iter()
            .enumerate()
            .map(|(i, (act, label, key))| self.button(act, &label, key, primary && i == 0, cx))
            .collect();
        let drafts = self.drafts();
        if drafts.len() > 1 {
            let label = format!("Submit all · {} PRs", drafts.len());
            buttons.push(self.button(Act::SubmitAll, &label, "⇧S", false, cx));
        }
        let paused = self.review.as_ref().is_some_and(|r| r.paused);
        let more = div()
            .flex()
            .flex_wrap()
            .gap_x(px(14.))
            .gap_y(px(6.))
            .when(verdict != Verdict::Reviewing, |el| {
                el.child(self.quiet(Act::Amend, "Amend", "M", a, cx)).child(
                    match verdict == Verdict::Submitted && !pr.stale() {
                        true => self.quiet(Act::Force, "Review again", "⇧R", a, cx),
                        false => self.quiet(Act::Again, "Review again", "R", a, cx),
                    },
                )
            })
            .child(
                quiet("pause", if paused { "Resume" } else { "Pause" }, "P", a, cx)
                    .on_click(cx.listener(|this, _, w, cx| this.pause(w, cx))),
            )
            .child(
                quiet("github", "GitHub", "O", a, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.open_on_github(cx))),
            );
        let failed = self.failed.as_ref().map(|(act, keys, why)| {
            let names: Vec<&str> = keys.iter().map(|k| api::short(k)).collect();
            inset(a)
                .bg(a.tint(s.danger))
                .border_color(s.danger.color.0.alpha(0.3))
                .child(
                    a.text(div(), &a.base.text_style.meta)
                        .text_color(s.danger.color.0)
                        .child(format!("{} failed · {}", act.name(), names.join(", "))),
                )
                .child(meta(a, why.clone()))
        });
        let ask = pr
            .raised
            .clone()
            .filter(|_| matches!(verdict, Verdict::Clean | Verdict::Blocking))
            .map(|ask| {
                div()
                    .py(px(9.))
                    .px(px(12.))
                    .rounded(px(a.frame.radius.button))
                    .bg(a.tint(s.warn))
                    .child(a.text(div(), &a.base.text_style.body).child(ask))
            });
        div()
            .flex_shrink_0()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .border_t_1()
            .border_color(a.frame.panel.hairline.0)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(match working {
                        true => widgets::spinner_tile("verdict", s.working.color.0, 26., cx),
                        false => widgets::tile(icon, color, 26., cx),
                    })
                    .child(
                        a.text(div(), &a.base.text_style.row_title)
                            .flex_1()
                            .min_w_0()
                            .child(title),
                    ),
            )
            .children(ask)
            .child(meta(a, self.standing(pr, doing, verdict)))
            .when(working, |el| el.child(progress(a, cx)))
            .children(failed)
            .children(buttons)
            .child(more)
    }

    /// One line on what happens next, or what sending the draft posts.
    fn standing(&self, pr: &PrView, doing: Option<Act>, verdict: Verdict) -> String {
        match (doing, verdict) {
            (Some(Act::Amend | Act::Again | Act::Force), _) => "On its way to the session.".into(),
            (Some(_), _) => "On its way to GitHub.".into(),
            (None, Verdict::Reviewing) => "The session is reading. Watch it on ⌃3.".into(),
            (None, Verdict::Redrafting) => {
                format!(
                    "A new draft was {}. This one stays until it lands.",
                    asked(pr)
                )
            }
            (None, Verdict::Clean | Verdict::Blocking) => {
                let n = kept(comments(pr));
                let ago = pr.draft.as_ref().and_then(|d| time::from_rfc3339(&d.at));
                let parts = [
                    Some(format!(
                        "Sends {n} comment{}",
                        if n == 1 { "" } else { "s" }
                    )),
                    Some(format!("round {} of {}", pr.round, pr.max_rounds)),
                    ago.map(|ms| format!("drafted {} ago", fmt::ago(ms))),
                    pr.stale().then(|| "new commits since".to_string()),
                ];
                parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
            }
            (None, Verdict::Submitted) => {
                let next = match () {
                    () if pr.paused => "Re-reviews are paused.".to_string(),
                    () if pr.round >= pr.max_rounds => "That was the last round.".to_string(),
                    () => format!("Round {} waits for the author.", pr.round + 1),
                };
                match submitted(pr) {
                    Some(sent) => format!("Sent {sent}. {next}"),
                    None => next,
                }
            }
        }
    }

    /// `act`'s button: a spinner while it is under way for the focused PR or
    /// the whole review, dim while anything else is.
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
            Some((doing, keys))
                if *doing == act && (act == Act::SubmitAll || keys.contains(&self.focus)) =>
            {
                widgets::busy_button(id, &under_way(act, keys), cx).into_any_element()
            }
            Some(_) => widgets::button(id, label, key, false, cx)
                .opacity(0.4)
                .cursor_default()
                .into_any_element(),
            None => widgets::button(id, label, key, primary, cx)
                .on_click(cx.listener(move |this, _, w, cx| this.start(act, w, cx)))
                .into_any_element(),
        }
    }

    fn quiet(
        &self,
        act: Act,
        label: &str,
        key: &str,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        quiet(act.name(), label, key, a, cx)
            .when(self.busy.is_some(), |el| el.opacity(0.4))
            .on_click(cx.listener(move |this, _, w, cx| this.start(act, w, cx)))
    }
}

// ===== private =====

/// A key and what it does, small, for what is seldom pressed.
fn quiet(id: &'static str, label: &str, key: &str, a: &Appearance, cx: &App) -> Stateful<Div> {
    a.text(div(), &a.base.text_style.meta)
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .text_color(a.base.text.secondary.0)
        .hover(|el| el.text_color(a.base.text.primary.0))
        .child(widgets::keycap(key, cx))
        .child(label.to_string())
}

/// Three bars, the first `level` of them filled, and why.
fn gauge(name: &'static str, g: &Gauge, a: &Appearance) -> Div {
    let s = &a.base.status;
    let color = match g.level {
        0 | 1 => s.ok.color.0,
        2 => s.warn.color.0,
        _ => s.danger.color.0,
    };
    a.text(div(), &a.base.text_style.meta)
        .flex()
        .gap(px(10.))
        .child(
            div()
                .w(px(42.))
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(name),
        )
        .child(
            div()
                .w(px(54.))
                .flex_shrink_0()
                .pt(px(5.))
                .flex()
                .gap(px(3.))
                .children((1..=3).map(|n| {
                    div()
                        .flex_1()
                        .h(px(6.))
                        .rounded(px(2.))
                        .bg(match n <= g.level {
                            true => color,
                            false => a.base.progress_pips.empty.0,
                        })
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(a.base.text.secondary.0)
                .child(g.why.clone()),
        )
}
