//! The units' tasks that wait on the person, under the todos that are due:
//! grouped by what they ask, and answered where they are listed. An answer is
//! held for [`HOLD`] before its agent hears it, so it can be taken back.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Div, Global, IntoElement, ParentElement, SharedString, Styled,
    Window, div, prelude::*, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use uplink_api::AskView;
use uplink_ui::{appearance, ctx, prompt_previewed, report, widgets};

use super::{DETAIL, DETAIL_BODY, DETAIL_MEASURE, LEAD, ROW, ROW_GAP, ROW_PAD, TRACK, TodoScreen};

const HOLD: Duration = Duration::from_secs(5);
const SAY_PLACEHOLDER: &str = "In your own words";
const SAY_HELP: &str = "It ticks the task. One that ends with a ? only asks, and leaves it open.";

/// What the person said of tasks that their agents have not heard yet.
#[derive(Default)]
pub(super) struct Held(Vec<Said>);

#[derive(Clone)]
struct Said {
    id: u64,
    ws: SharedString,
    ask: AskView,
    settles: bool,
    words: Option<String>,
    /// On its way: too late to take back.
    going: bool,
}

impl Global for Held {}

/// Gives what is still held when the app quits.
pub(super) fn install(cx: &mut App) {
    cx.set_global(Held::default());
    cx.on_app_quit(|cx| {
        let host = ctx::host(cx);
        // The app is gone right after this, so it is done here and now.
        for said in std::mem::take(&mut cx.global_mut::<Held>().0) {
            if !said.going {
                give(&host, &said).ok();
            }
        }
        async {}
    })
    .detach();
}

/// Whether the person has settled `ask` already.
pub(super) fn settled(ask: &AskView, cx: &App) -> bool {
    let same = |s: &Said| s.ask.slug == ask.slug && s.ask.what == ask.what;
    cx.try_global::<Held>()
        .is_some_and(|h| h.0.iter().any(|s| s.settles && same(s)))
}

/// Takes the person's word on `ask`, and gives it once [`HOLD`] is over.
fn say(ask: AskView, settles: bool, words: Option<String>, window: &Window, cx: &mut App) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let said = Said {
        id,
        ws: ctx::workspace(cx),
        ask,
        settles,
        words,
        going: false,
    };
    cx.global_mut::<Held>().0.push(said);
    let (host, window) = (ctx::host(cx), window.window_handle());
    cx.spawn(async move |cx| {
        cx.background_executor().timer(HOLD).await;
        let said = cx.update(|cx| {
            let held = &mut cx.global_mut::<Held>().0;
            let said = held.iter_mut().find(|s| s.id == id)?;
            said.going = true;
            Some(said.clone())
        });
        let Some(said) = said else { return };
        let given = cx
            .background_executor()
            .spawn(async move { give(&host, &said) })
            .await;
        cx.update(|cx| cx.global_mut::<Held>().0.retain(|s| s.id != id));
        if given.is_err() {
            let _ = window.update(cx, |_, window, cx| report(given, window, cx));
        }
    })
    .detach();
}

fn give(host: &uplink_api::Host, said: &Said) -> anyhow::Result<()> {
    host.units(&said.ws)?.answer(
        &said.ask.slug,
        &said.ask.what,
        said.settles,
        said.words.as_deref(),
    )
}

impl TodoScreen {
    /// Answers the selected task with its `n`th way, from 0.
    pub(super) fn pick(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let way = self
            .task(cx)
            .and_then(|t| t.ways.get(n).cloned().map(|w| (t, w)));
        if let Some((task, way)) = way {
            self.settle(task, Some(way), window, cx);
        }
    }

    pub(super) fn yes_no(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task) = self.task(cx).filter(|t| t.yes_no) {
            let word = if yes { "Yes" } else { "No" };
            self.settle(task, Some(word.into()), window, cx);
        }
    }

    /// Ticks a task, and has its agent go on when the next step is its.
    pub(super) fn finish(&mut self, task: AskView, window: &mut Window, cx: &mut Context<Self>) {
        let words = task.next.as_ref().map(|_| "Done".to_string());
        self.settle(task, words, window, cx);
    }

    fn settle(
        &mut self,
        task: AskView,
        words: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_off(&super::Key::of(&task), cx);
        say(task, true, words, window, cx);
        self.show(cx);
    }

    /// Asks for an answer in the person's own words.
    pub(super) fn own_words(&mut self, task: AskView, window: &mut Window, cx: &mut App) {
        let screen = self.this.clone();
        let slug = task.slug.clone();
        prompt_previewed(
            format!("Answer {}", task.unit),
            SAY_PLACEHOLDER,
            move |line| match line.trim() {
                "" => (SAY_HELP.into(), true),
                l if l.ends_with('?') => (format!("Asks {slug}, and leaves the task open"), true),
                _ => (format!("Ticks it, and tells {slug}"), true),
            },
            move |line, window, cx| {
                let settles = !line.trim_end().ends_with('?');
                let _ = screen.update(cx, |this, cx| match settles {
                    true => this.settle(task.clone(), Some(line), window, cx),
                    false => {
                        say(task.clone(), false, Some(line), window, cx);
                        cx.notify();
                    }
                });
            },
            window,
            cx,
        );
    }

    /// Takes back the last answer no agent has heard yet.
    pub(super) fn take_back(&mut self, cx: &mut Context<Self>) {
        let held = &mut cx.global_mut::<Held>().0;
        let Some(at) = held.iter().rposition(|s| !s.going) else {
            return;
        };
        let said = held.remove(at);
        self.show(cx);
        let key = super::Key::of(&said.ask);
        self.list.update(cx, |l, cx| l.select_id(key, cx));
    }

    /// The last thing said, while it can be taken back.
    pub(super) fn render_held(&self, cx: &mut Context<Self>) -> Option<Div> {
        let said = cx.global::<Held>().0.iter().rfind(|s| !s.going)?.clone();
        let a = appearance::get(cx);
        let text = &a.base.text;
        let (label, what) = match &said.words {
            Some(words) => (format!("Telling {}", said.ask.slug), words.clone()),
            None => ("Ticked".to_string(), said.ask.what.clone()),
        };
        Some(
            a.text(div(), &a.base.text_style.meta)
                .h(px(DETAIL + 6.))
                .flex_shrink_0()
                .px(px(TRACK))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_t_1()
                .border_color(a.frame.panel.hairline.0)
                .bg(a.accent.soft)
                .child(
                    div().w(px(LEAD)).flex().justify_center().child(
                        Icon::new(IconName::Check)
                            .size(px(a.base.icon.size_small))
                            .text_color(a.accent.accent),
                    ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(text.tertiary.0)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(text.secondary.0)
                        .child(what),
                )
                .child(
                    widgets::button("take-back", "Undo", "⌘Z", false, cx)
                        .on_click(cx.listener(|this, _, _, cx| this.take_back(cx))),
                ),
        )
    }

    /// The selected task in full, with its answers.
    pub(super) fn render_task(&self, task: &AskView, cx: &mut Context<Self>) -> Div {
        let a = appearance::get(cx);
        let types = &a.base.text_style;
        let text = &a.base.text;
        let answers = task.ways.iter().take(9).enumerate().map(|(i, way)| {
            widgets::button(("way", i), way, &(i + 1).to_string(), false, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.pick(i, window, cx)))
        });
        let answers: Vec<_> = answers.collect();
        let yes_no = [("Yes", "Y", true), ("No", "N", false)]
            .into_iter()
            .filter(|_| task.yes_no)
            .map(|(label, key, yes)| {
                widgets::button(label, label, key, false, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.yes_no(yes, window, cx)))
            });
        let yes_no: Vec<_> = yes_no.collect();
        let (own, done) = (task.clone(), task.clone());
        let then = task.next.as_ref().map(|next| {
            a.text(div(), &types.meta)
                .min_w_0()
                .truncate()
                .text_color(text.tertiary.0)
                .child(format!("Then the agent: {next}"))
        });
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(a.frame.panel.hairline.0)
            .child(
                a.text(div(), &types.meta)
                    .h(px(DETAIL))
                    .flex_shrink_0()
                    .px(px(TRACK))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(uplink_ui::blip(&task.slug, LEAD, cx))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(text.secondary.0)
                            .child(task.unit.clone()),
                    )
                    .children(then),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{}-{}", task.slug, task.index)))
                    .max_h(px(DETAIL_BODY))
                    .overflow_y_scroll()
                    .pl(px(TRACK + LEAD + 10.))
                    .pr(px(TRACK))
                    .child(
                        a.text(div(), &types.body)
                            .max_w(px(DETAIL_MEASURE))
                            .child(task.what.clone()),
                    ),
            )
            .child(
                div()
                    .pl(px(TRACK + LEAD + 10.))
                    .pr(px(TRACK))
                    .pt(px(10.))
                    .pb(px(12.))
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(answers)
                    .children(yes_no)
                    .child(
                        widgets::button("own-words", "Answer…", "R", false, cx).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.own_words(own.clone(), window, cx)
                            }),
                        ),
                    )
                    .child(
                        widgets::button("done", "Done", "Space", false, cx).on_click(cx.listener(
                            move |this, _, window, cx| this.finish(done.clone(), window, cx),
                        )),
                    ),
            )
    }
}

/// A task's row: whose it is, what it asks, its mark and its unit.
pub(super) fn row(task: &AskView, cx: &App) -> AnyElement {
    let a = appearance::get(cx);
    let text = &a.base.text;
    div()
        .h(px(ROW))
        .px(px(ROW_PAD))
        .flex()
        .items_center()
        .gap(px(ROW_GAP))
        .child(uplink_ui::blip(&task.slug, LEAD, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    a.text(div(), &a.base.text_style.row_title)
                        .min_w_0()
                        .truncate()
                        .child(task.what.clone()),
                )
                .children(task.mark.map(|m| widgets::mark(m, cx)))
                .children(task.url.as_ref().map(|_| {
                    Icon::new(IconName::ExternalLink)
                        .size(px(a.base.icon.size_small))
                        .flex_shrink_0()
                        .text_color(text.tertiary.0)
                })),
        )
        .child(
            a.text(div(), &a.base.text_style.mono_meta)
                .flex_shrink_0()
                .max_w(px(200.))
                .truncate()
                .px(px(6.))
                .rounded(px(a.frame.radius.chip))
                .bg(a.base.fill.raised.0)
                .text_color(text.secondary.0)
                .child(task.slug.clone()),
        )
        .into_any_element()
}
