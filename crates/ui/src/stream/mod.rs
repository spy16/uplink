//! A Claude session drawn as a conversation, read from its transcript as it
//! grows. Its questions and permission prompts are answered here; anything
//! else is one key away, in the terminal.

mod fences;
mod pane;

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, ClipboardEntry, Context, Div, Entity, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, FollowMode, FontWeight, Image, ImageFormat,
    ListAlignment, ListState, ObjectFit, PathPromptOptions, SharedString, Subscription, Task,
    Window, div, img, list, prelude::*, pulsating_between, px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{InputEvent, Paste, Textarea, TextareaState};
use serde_json::Value;
use uplink_api::core::transcript::{
    self, Agent, Entry, Outcome, Picture, Question, Tool, Transcript,
};
use uplink_api::core::{session, time};
use uplink_api::{Attach, Locate};

use crate::appearance::{self, Appearance};
use crate::{ctx, widgets};

pub use pane::{AgentPane, bindings};

// ===== constants =====

const POLL: Duration = Duration::from_millis(300);
/// Polls between looking the transcript up again: `/clear` moves it.
const RELOCATE: u32 = 10;
/// The conversation's column.
const MEASURE: f32 = 780.;
const OUTPUT_HEIGHT: f32 = 320.;
/// The pane's last lines shown with a permission prompt.
const PROMPT_LINES: usize = 18;
/// Images Claude Code attaches when their path is pasted.
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
/// Where a pasted image is written, for its path to be sent.
const PASTES: &str = "uplink-images";
const THUMB: f32 = 56.;
/// Polls between looking for subagents.
const AGENTS: u32 = 3;
/// Three lines of a queued message.
const QUEUED_HEIGHT: f32 = 84.;
/// A tool's input keys, most telling first, for its one-line summary.
const ARG_KEYS: [&str; 8] = [
    "command",
    "file_path",
    "notebook_path",
    "pattern",
    "url",
    "query",
    "description",
    "prompt",
];

// ===== public types =====

pub struct Stream {
    session: String,
    transcript: Arc<Mutex<Option<Transcript>>>,
    list: ListState,
    /// Thinking and tool entries opened, by index.
    open: HashSet<usize>,
    /// Finished runs of steps opened, by their first index.
    runs: HashSet<usize>,
    composer: Entity<TextareaState>,
    /// The open question's id, and the options picked for each of its
    /// questions.
    picks: Option<(String, Vec<Vec<usize>>)>,
    /// On a permission dialog, by the unit's hooks.
    asking: bool,
    /// The pane's last lines while it is.
    screen: Option<String>,
    /// Images to send with the next message.
    attached: Vec<PathBuf>,
    /// Messages Claude has queued, and when its turn started: the
    /// transcript's, as last read.
    queued: Vec<String>,
    since: Option<i64>,
    /// Subagents at work.
    agents: Vec<Agent>,
    /// The images in your messages, decoded once, by their bytes' address.
    pictures: HashMap<usize, Arc<Image>>,
    _poll: Task<()>,
    _composer: Subscription,
}

/// Asks for the terminal: for what the stream does not answer.
pub struct Flip;

// ===== public API =====

impl Stream {
    pub fn new(
        attach: &Attach,
        locate: Locate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Message Claude…")
                .auto_grow(1, 10)
                .submit_on_enter(true)
        });
        let sub = cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.send(window, cx);
            }
        });
        let list = ListState::new(0, ListAlignment::Bottom, px(600.));
        list.set_follow_mode(FollowMode::Tail);
        let transcript = Arc::new(Mutex::new(None));
        Self {
            session: attach.session.clone(),
            _poll: poll(locate, transcript.clone(), attach.session.clone(), cx),
            transcript,
            list,
            open: HashSet::new(),
            runs: HashSet::new(),
            composer,
            picks: None,
            asking: false,
            screen: None,
            attached: Vec::new(),
            queued: Vec::new(),
            since: None,
            agents: Vec::new(),
            pictures: HashMap::new(),
            _composer: sub,
        }
    }

    pub fn set_asking(&mut self, asking: bool, cx: &mut Context<Self>) {
        if self.asking != asking {
            self.asking = asking;
            self.screen = None;
            cx.notify();
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().trim().to_string();
        if text.is_empty() && self.attached.is_empty() {
            return;
        }
        self.composer
            .update(cx, |c, cx| c.set_value("", window, cx));
        let images = std::mem::take(&mut self.attached);
        let name = self.session.clone();
        ctx::act(
            window,
            cx,
            move |_, _| session::send_with(&name, &images, &text).map_err(anyhow::Error::msg),
            |_, _, _| {},
        );
        cx.notify();
    }

    /// Takes the images among `paths`; true when there was one.
    fn attach(&mut self, paths: impl IntoIterator<Item = PathBuf>, cx: &mut Context<Self>) -> bool {
        let before = self.attached.len();
        for p in paths {
            let image = p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
            if image && !self.attached.contains(&p) {
                self.attached.push(p);
            }
        }
        cx.notify();
        self.attached.len() > before
    }

    /// An image on the clipboard is written to a file and attached; anything
    /// else pastes as text.
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let mut paths = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => paths.extend(save(image)),
                ClipboardEntry::ExternalPaths(p) => paths.extend(p.paths().iter().cloned()),
                ClipboardEntry::String(_) => {}
            }
        }
        if self.attach(paths, cx) {
            cx.stop_propagation();
        }
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await {
                let _ = this.update(cx, |this, cx| this.attach(paths, cx));
            }
        })
        .detach();
    }

    fn press(&self, keys: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.session.clone();
        ctx::act(
            window,
            cx,
            move |_, _| session::press(&name, &keys).map_err(anyhow::Error::msg),
            |_, _, _| {},
        );
    }

    fn question(&self) -> Option<Tool> {
        self.transcript.lock().ok()?.as_ref()?.question().cloned()
    }

    fn pick(&mut self, id: &str, q: usize, option: usize, multi: bool, cx: &mut Context<Self>) {
        let picks = match &mut self.picks {
            Some((at, picks)) if at == id => picks,
            _ => &mut self.picks.insert((id.to_string(), Vec::new())).1,
        };
        if picks.len() <= q {
            picks.resize(q + 1, Vec::new());
        }
        let chosen = &mut picks[q];
        match chosen.iter().position(|o| *o == option) {
            Some(i) if multi => {
                chosen.remove(i);
            }
            Some(_) => {}
            None if multi => chosen.push(option),
            None => *chosen = vec![option],
        }
        chosen.sort_unstable();
        cx.notify();
    }

    fn answer(&mut self, tool: &Tool, window: &mut Window, cx: &mut Context<Self>) {
        let questions = transcript::questions(&tool.input);
        let Some((_, picks)) = self.picks.take().filter(|(id, _)| *id == tool.id) else {
            return;
        };
        self.press(transcript::answer_keys(&questions, &picks), window, cx);
    }

    fn render_entry(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (entry, folded) = {
            let guard = self.transcript.lock().ok();
            let entries = guard
                .as_ref()
                .and_then(|g| g.as_ref())
                .map_or(&[][..], |t| &t.entries[..]);
            let run = run(entries, ix);
            let live = run.end == entries.len() && self.since.is_some();
            let folded = (run.len() > 1 && !live).then(|| {
                (
                    run.clone(),
                    self.runs.contains(&run.start),
                    (ix == run.start).then(|| entries[run.clone()].to_vec()),
                )
            });
            (entries.get(ix).cloned(), folded)
        };
        let a = appearance::get(cx);
        let mut head = None;
        if let Some((run, opened, steps)) = folded {
            match steps {
                Some(steps) => head = Some(self.steps(run, opened, &steps, &a, cx)),
                None if !opened => return div().into_any_element(),
                None => {}
            }
            if !opened {
                return frame(head.expect("the run's first entry"));
            }
        }
        let body = match entry {
            Some(Entry::You(text, pictures)) => {
                let images = pictures.iter().map(|p| self.picture(p)).collect();
                you(text, images, &a)
            }
            Some(Entry::Says(text)) => a
                .text(div(), &a.base.text_style.stream)
                .child(fences::markdown(
                    SharedString::from(format!("says-{ix}")),
                    text,
                ))
                .into_any_element(),
            Some(Entry::Thinking(text)) => self.thinking(ix, text, &a, cx),
            Some(Entry::Tool(tool)) => self.tool(ix, tool, &a, cx),
            Some(Entry::Note(text)) => note(text, &a),
            None => div().into_any_element(),
        };
        frame(match head {
            Some(head) => div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(head)
                .child(body)
                .into_any_element(),
            None => body,
        })
    }

    /// A finished run of steps as one line: how many, of what.
    fn steps(
        &self,
        run: Range<usize>,
        opened: bool,
        steps: &[Entry],
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut tools: Vec<(String, usize)> = Vec::new();
        let (mut thoughts, mut failed) = (0, 0);
        for step in steps {
            match step {
                Entry::Tool(t) => {
                    failed += t.result.as_ref().is_some_and(|o| !o.ok) as usize;
                    match tools.iter_mut().find(|(n, _)| *n == t.name) {
                        Some((_, n)) => *n += 1,
                        None => tools.push((t.name.clone(), 1)),
                    }
                }
                _ => thoughts += 1,
            }
        }
        let mut parts: Vec<String> = tools
            .into_iter()
            .map(|(name, n)| match n {
                1 => name,
                n => format!("{name} ×{n}"),
            })
            .collect();
        match thoughts {
            0 => {}
            1 => parts.push("1 thought".into()),
            n => parts.push(format!("{n} thoughts")),
        }
        let start = run.start;
        a.text(div(), &a.base.text_style.meta)
            .id(SharedString::from(format!("steps-{start}")))
            .flex()
            .items_center()
            .gap(px(8.))
            .py(px(2.))
            .text_color(a.base.text.tertiary.0)
            .cursor_pointer()
            .hover(|el| el.text_color(a.base.text.secondary.0))
            .child(
                Icon::new(if opened {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(px(a.base.icon.size_small)),
            )
            .child(format!("{} steps", run.len()))
            .child(div().min_w_0().truncate().child(parts.join(" · ")))
            .when(failed > 0, |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .text_color(a.base.status.danger.color.0)
                        .child(format!("{failed} failed")),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.fold(run.clone(), cx)))
            .into_any_element()
    }

    fn fold(&mut self, run: Range<usize>, cx: &mut Context<Self>) {
        if !self.runs.remove(&run.start) {
            self.runs.insert(run.start);
        }
        self.list.splice(run.clone(), run.len());
        cx.notify();
    }

    fn picture(&mut self, p: &Picture) -> Arc<Image> {
        let key = p.bytes.as_ptr() as usize;
        self.pictures
            .entry(key)
            .or_insert_with(|| {
                let format = match p.media.as_str() {
                    "image/jpeg" => ImageFormat::Jpeg,
                    "image/gif" => ImageFormat::Gif,
                    "image/webp" => ImageFormat::Webp,
                    _ => ImageFormat::Png,
                };
                Arc::new(Image::from_bytes(format, p.bytes.to_vec()))
            })
            .clone()
    }

    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        if !self.open.remove(&ix) {
            self.open.insert(ix);
        }
        self.list.splice(ix..ix + 1, 1);
        cx.notify();
    }

    fn thinking(
        &self,
        ix: usize,
        text: String,
        a: &Appearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.open.contains(&ix) && !text.trim().is_empty();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                disclosure(SharedString::from(format!("think-{ix}")), open, a)
                    .italic()
                    .child(Icon::new(IconName::Brain).size(px(a.base.icon.size_small)))
                    .child(if text.trim().is_empty() {
                        "Thought"
                    } else {
                        "Thinking"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(ix, cx))),
            )
            .when(open, |el| {
                el.child(
                    div()
                        .pl(px(12.))
                        .border_l_2()
                        .border_color(a.frame.panel.hairline.0)
                        .text_color(a.base.text.secondary.0)
                        .text_size(px(a.base.text_style.stream.size))
                        .line_height(relative(1.55))
                        .child(text),
                )
            })
            .into_any_element()
    }

    fn tool(&self, ix: usize, tool: Tool, a: &Appearance, cx: &mut Context<Self>) -> AnyElement {
        let open = self.open.contains(&ix);
        let s = &a.base.status;
        let (icon, arg) = summary(&tool);
        let state: AnyElement = match &tool.result {
            None => widgets::spinner(
                SharedString::from(format!("tool-spin-{ix}")),
                s.working.color.0,
                13.,
                cx,
            ),
            Some(o) if o.ok => Icon::new(IconName::Check)
                .size(px(a.base.icon.size_small))
                .text_color(s.ok.color.0)
                .into_any_element(),
            Some(_) => {
                widgets::pill("failed", s.danger.color.0, a.tint(s.danger), cx).into_any_element()
            }
        };
        let failed = tool.result.as_ref().is_some_and(|o| !o.ok);
        let header = div()
            .id(SharedString::from(format!("tool-{ix}")))
            .px(px(12.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .hover(|el| el.bg(a.base.fill.hover.0))
            .child(
                Icon::new(icon)
                    .size(px(a.base.icon.size_small))
                    .text_color(a.base.text.tertiary.0),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tool.name.clone()),
            )
            .child(
                a.text(div(), &a.base.text_style.mono_meta)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(a.base.text.secondary.0)
                    .child(arg),
            )
            .child(state)
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(px(a.base.icon.size_small))
                .text_color(a.base.text.tertiary.0),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(ix, cx)));
        let todos = (tool.name == "TodoWrite").then(|| todos(&tool.input, a));
        div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(a.frame.radius.control))
            .border_1()
            .border_color(if failed {
                s.danger.color.0.alpha(0.35)
            } else {
                a.frame.panel.hairline.0
            })
            .bg(a.base.fill.inset_card.0)
            .child(header)
            .children(todos)
            .when(open, |el| {
                el.child(
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .border_t_1()
                        .border_color(a.frame.panel.hairline.0)
                        .children(detail(ix, &tool, a)),
                )
            })
            .into_any_element()
    }

    /// The open question, as choices to pick and send.
    fn render_question(&self, tool: &Tool, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let questions = transcript::questions(&tool.input);
        let picks = self
            .picks
            .as_ref()
            .filter(|(id, _)| *id == tool.id)
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        let ready = !questions.is_empty()
            && (0..questions.len()).all(|q| picks.get(q).is_some_and(|p| !p.is_empty()));
        let blocks: Vec<Div> = questions
            .iter()
            .enumerate()
            .map(|(qi, q)| {
                let chosen = picks.get(qi).cloned().unwrap_or_default();
                question(qi, q, &chosen, &tool.id, a, cx)
            })
            .collect();
        let send = if ready {
            let tool = tool.clone();
            widgets::button("answer", "Answer", "↵", true, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.answer(&tool, window, cx)))
        } else {
            widgets::button("answer", "Answer", "", false, cx).opacity(0.5)
        };
        dock(IconName::MessageSquare, "Claude asks", a.accent.accent, a)
            .children(blocks)
            .child(actions(send, cx))
    }

    /// A permission dialog on the pane, shown as the pane has it.
    fn render_permission(&self, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let screen = self.screen.clone().unwrap_or_default();
        let allow = widgets::button("allow", "Allow", "", true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.press(vec!["1".into()], window, cx)));
        let deny = widgets::button("deny", "Deny", "", false, cx).on_click(
            cx.listener(|this, _, window, cx| this.press(vec!["Escape".into()], window, cx)),
        );
        dock(
            IconName::TriangleAlert,
            "Claude asks for permission",
            a.base.status.warn.color.0,
            a,
        )
        .child(code("permission-screen", screen, a))
        .child(actions(
            div().flex().gap(px(8.)).child(allow).child(deny),
            cx,
        ))
    }

    /// What the turn under way is doing: the tool it waits on, or thinking.
    fn activity(&self) -> String {
        let last = self
            .transcript
            .lock()
            .ok()
            .and_then(|t| t.as_ref()?.entries.last().cloned());
        match last {
            Some(Entry::Tool(t)) if t.result.is_none() => {
                let (_, arg) = summary(&t);
                match arg.is_empty() {
                    true => format!("Running {}", t.name),
                    false => format!("Running {} · {arg}", t.name),
                }
            }
            _ => "Thinking".into(),
        }
    }

    fn render_composer(&self, window: &Window, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let focused = self
            .composer
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        let ready = !self.attached.is_empty() || !self.composer.read(cx).value().trim().is_empty();
        let thumbs = self.attached.iter().enumerate().map(|(i, path)| {
            div()
                .relative()
                .size(px(THUMB))
                .flex_shrink_0()
                .overflow_hidden()
                .rounded(px(a.frame.radius.control))
                .border_1()
                .border_color(a.frame.panel.hairline.0)
                .child(img(path.clone()).size_full().object_fit(ObjectFit::Cover))
                .child(
                    div()
                        .id(SharedString::from(format!("unattach-{i}")))
                        .absolute()
                        .top(px(3.))
                        .right(px(3.))
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .bg(gpui::black().alpha(0.6))
                        .text_color(gpui::white())
                        .child(Icon::new(IconName::X).size(px(11.)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.attached.remove(i);
                            cx.notify();
                        })),
                )
        });
        let round = |id: &'static str| {
            div()
                .id(id)
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
        };
        let attach = round("attach")
            .text_color(a.base.text.secondary.0)
            .hover(|el| el.bg(a.base.fill.hover.0))
            .child(Icon::new(IconName::Image).size(px(a.base.icon.size_small)))
            .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)));
        let send = round("send")
            .map(|el| {
                if ready {
                    el.bg(a.accent.accent).text_color(a.accent.ink)
                } else {
                    el.bg(a.base.fill.raised.0)
                        .text_color(a.base.text.tertiary.0)
                }
            })
            .child(Icon::new(IconName::ArrowUp).size(px(15.)))
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let hint = |keys: &str, label: &str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(widgets::keycap(keys, cx))
                .child(label.to_string())
        };
        let body = div()
            .w_full()
            .max_w(px(MEASURE))
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(!self.attached.is_empty(), |el| {
                el.child(div().flex().flex_wrap().gap(px(8.)).children(thumbs))
            })
            .child(
                a.text(div(), &a.base.text_style.stream)
                    .child(Textarea::new(&self.composer).appearance(false)),
            )
            .child(
                a.text(div(), &a.base.text_style.meta)
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .text_color(a.base.text.tertiary.0)
                    .child(attach)
                    .child(div().flex_1())
                    .child(hint("⇧↵", "new line"))
                    .child(hint("⌘T", "terminal"))
                    .child(send),
            );
        div()
            .w_full()
            .px(px(20.))
            .pt(px(12.))
            .pb(px(10.))
            .flex()
            .justify_center()
            .border_t_1()
            .border_color(if focused {
                a.accent.line
            } else {
                a.frame.panel.hairline.0
            })
            .capture_action(cx.listener(Self::paste))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.attach(paths.paths().iter().cloned(), cx);
            }))
            .child(body)
    }
}

impl EventEmitter<Flip> for Stream {}

impl Focusable for Stream {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.composer.read(cx).focus_handle(cx)
    }
}

impl Render for Stream {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let empty = self.list.item_count() == 0;
        let ask = match self.question() {
            Some(tool) => Some(self.render_question(&tool, &a, cx)),
            None if self.asking => Some(self.render_permission(&a, cx)),
            None => None,
        };
        let loader = self
            .since
            .map(|since| loader(since, self.activity(), &a, cx));
        // Left over from a turn that ended oddly, a message is not waiting.
        let queued = self
            .queued
            .iter()
            .filter(|_| self.since.is_some())
            .map(|q| queued(q.clone(), &a));
        let agents = (!self.agents.is_empty()).then(|| agents(&self.agents, &a, cx));
        let composer = self.render_composer(window, &a, cx);
        let column = |el: Div| el.w_full().max_w(px(MEASURE));
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(a.base.text_style.stream.size))
            .bg(a.surface(appearance::Surface::Reading))
            .when(!a.hairline(), |el| {
                el.rounded_b(px(a.frame.radius.panel - a.frame.panel.border_width))
            })
            .child(div().flex_1().min_h_0().pt(px(18.)).map(|el| {
                if empty {
                    el.flex()
                        .items_center()
                        .justify_center()
                        .text_color(a.base.text.tertiary.0)
                        .child("Nothing said yet.")
                } else {
                    el.child(
                        list(
                            self.list.clone(),
                            cx.processor(|this, ix, window, cx| this.render_entry(ix, window, cx)),
                        )
                        .size_full(),
                    )
                }
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(20.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .children(loader.map(column))
                    .children(agents.map(column))
                    .children(queued.map(column))
                    .children(ask.map(column)),
            )
            .child(composer)
    }
}

// ===== private =====

/// Reads the transcript as it grows, looking it up again now and then, and
/// the pane while a permission prompt is up.
fn poll(
    locate: Locate,
    transcript: Arc<Mutex<Option<Transcript>>>,
    name: String,
    cx: &mut Context<Stream>,
) -> Task<()> {
    let host = ctx::host(cx);
    let ws = ctx::workspace(cx).to_string();
    cx.spawn(async move |this, cx| {
        for tick in 0u32.. {
            let Ok(asking) = this.read_with(cx, |s, _| s.asking) else {
                return;
            };
            let (host, ws, locate, t, name) = (
                host.clone(),
                ws.clone(),
                locate.clone(),
                transcript.clone(),
                name.clone(),
            );
            let (first, count, tail, screen, queued, since, agents) = cx
                .background_executor()
                .spawn(async move {
                    let path = (tick % RELOCATE == 0).then(|| locate(&host, &ws));
                    let held = t
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|t| t.path().to_path_buf()));
                    // A new conversation is read in full before it is swapped
                    // in, so drawing never waits on it.
                    let fresh = path.filter(|p| *p != held).map(|p| {
                        p.map(|p| {
                            let mut t = Transcript::new(p);
                            let _ = t.read();
                            t
                        })
                    });
                    let mut guard = t.lock().expect("transcript");
                    let first = match fresh {
                        Some(next) => {
                            *guard = next;
                            Some(0)
                        }
                        None => guard.as_mut().and_then(|t| t.read().ok().flatten()),
                    };
                    let entries = guard.as_ref().map_or(&[][..], |t| &t.entries[..]);
                    let count = entries.len();
                    // A run of steps that grows or ends folds anew, from its start.
                    let first = first.map(|f| match f.checked_sub(1) {
                        Some(last) => run(entries, last).start.min(f),
                        None => f,
                    });
                    let tail = count
                        .checked_sub(1)
                        .map_or(0, |last| run(entries, last).start);
                    let (queued, since) = guard
                        .as_ref()
                        .map(|t| (t.queued.clone(), t.since))
                        .unwrap_or_default();
                    let agents = (tick % AGENTS == 0)
                        .then(|| guard.as_ref().map(Transcript::agents).unwrap_or_default());
                    drop(guard);
                    let screen = asking.then(|| session::screen(&name)).flatten();
                    (
                        first,
                        count,
                        tail,
                        screen.map(|s| self::tail(&s)),
                        queued,
                        since,
                        agents,
                    )
                })
                .await;
            let applied = this.update(cx, |s, cx| {
                let shown = s.list.item_count();
                if let Some(first) = first {
                    let first = first.min(shown);
                    s.list.splice(first..shown, count - first);
                    cx.notify();
                }
                if s.since != since {
                    let shown = s.list.item_count();
                    let tail = tail.min(shown);
                    s.list.splice(tail..shown, shown - tail);
                }
                if s.screen != screen || s.queued != queued || s.since != since {
                    s.screen = screen;
                    s.queued = queued;
                    s.since = since;
                    cx.notify();
                }
                if let Some(agents) = agents {
                    s.agents = agents;
                }
                // The clocks.
                if since.is_some() || !s.agents.is_empty() {
                    cx.notify();
                }
            });
            if applied.is_err() {
                return;
            }
            cx.background_executor().timer(POLL).await;
        }
    })
}

fn you(text: String, images: Vec<Arc<Image>>, a: &Appearance) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(6.))
        .when(!images.is_empty(), |el| {
            el.child(
                div()
                    .max_w(relative(0.85))
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(6.))
                    .children(images.into_iter().map(|image| {
                        div()
                            .overflow_hidden()
                            .rounded(px(a.frame.radius.panel))
                            .border_1()
                            .border_color(a.frame.panel.hairline.0)
                            .child(img(image).max_h(px(220.)).max_w(px(360.)))
                    })),
            )
        })
        .when(!text.is_empty(), |el| {
            el.child(
                div()
                    .max_w(relative(0.85))
                    .px(px(14.))
                    .py(px(9.))
                    .rounded(px(a.frame.radius.panel))
                    .bg(a.accent.soft)
                    .border_1()
                    .border_color(a.accent.line)
                    .line_height(relative(1.55))
                    .child(text),
            )
        })
        .into_any_element()
}

/// A message Claude holds until it can take it in.
fn queued(text: String, a: &Appearance) -> Div {
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(4.))
        .child(
            a.text(div(), &a.base.text_style.meta)
                .flex()
                .items_center()
                .gap(px(5.))
                .text_color(a.base.text.tertiary.0)
                .child(Icon::new(IconName::Clock).size(px(12.)))
                .child("Queued"),
        )
        .child(
            div()
                .max_w(relative(0.85))
                .px(px(14.))
                .py(px(9.))
                .rounded(px(a.frame.radius.panel))
                .border_1()
                .border_dashed()
                .border_color(a.accent.line)
                .text_color(a.base.text.secondary.0)
                .line_height(relative(1.55))
                .max_h(px(QUEUED_HEIGHT))
                .overflow_hidden()
                .child(text),
        )
}

/// The turn under way: what it is doing, breathing, and for how long.
fn loader(since: i64, activity: String, a: &Appearance, cx: &App) -> Div {
    let label = div().min_w_0().truncate().child(activity);
    let label = if widgets::moving(cx) {
        label
            .with_animation(
                "thinking",
                Animation::new(Duration::from_millis(2000))
                    .repeat()
                    .with_easing(pulsating_between(0.45, 1.)),
                |el, delta| el.opacity(delta),
            )
            .into_any_element()
    } else {
        label.into_any_element()
    };
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .text_color(a.accent.accent)
        .child(widgets::spinner("turn", a.accent.accent, 15., cx))
        .child(label)
        .child(
            a.text(div(), &a.base.text_style.mono_meta)
                .flex_shrink_0()
                .text_color(a.base.text.tertiary.0)
                .child(elapsed(since)),
        )
}

/// The subagents at work, a line each: what it was asked, what it is
/// doing, how long it has run.
fn agents(agents: &[Agent], a: &Appearance, cx: &App) -> Div {
    let rows = agents.iter().enumerate().map(|(i, agent)| {
        let doing = agent.doing.as_ref().map(|t| {
            let (icon, arg) = summary(t);
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(a.base.text.tertiary.0)
                .child(Icon::new(icon).size(px(12.)).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(format!("{} {arg}", t.name)),
                )
        });
        div()
            .px(px(12.))
            .py(px(7.))
            .flex()
            .items_center()
            .gap(px(10.))
            .when(i > 0, |el| {
                el.border_t_1().border_color(a.frame.panel.hairline.0)
            })
            .child(widgets::spinner(
                SharedString::from(format!("agent-{i}")),
                a.accent.accent,
                13.,
                cx,
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(px(260.))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(agent.description.clone()),
            )
            .child(
                a.text(div(), &a.base.text_style.mono_meta)
                    .flex_shrink_0()
                    .text_color(a.base.text.tertiary.0)
                    .child(agent.kind.clone()),
            )
            .children(doing)
            .child(
                a.text(div(), &a.base.text_style.mono_meta)
                    .flex_shrink_0()
                    .ml_auto()
                    .text_color(a.base.text.tertiary.0)
                    .child(elapsed(agent.since)),
            )
    });
    a.text(div(), &a.base.text_style.meta)
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(a.frame.radius.control))
        .border_1()
        .border_color(a.frame.panel.hairline.0)
        .bg(a.base.fill.inset_card.0)
        .children(rows)
}

/// How long since `since`, in ms, as `42s`, `3m 07s` or `1h 05m`.
fn elapsed(since: i64) -> String {
    match ((time::now_ms() - since) / 1000).max(0) {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m {:02}s", s / 60, s % 60),
        s => format!("{}h {:02}m", s / 3600, s / 60 % 60),
    }
}

/// Writes a pasted image where Claude Code can read it, named by its bytes.
fn save(image: &Image) -> Option<PathBuf> {
    let ext = match image.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Gif => "gif",
        ImageFormat::Webp => "webp",
        _ => return None,
    };
    let mut h = DefaultHasher::new();
    image.bytes.hash(&mut h);
    let dir = std::env::temp_dir().join(PASTES);
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{:x}.{ext}", h.finish()));
    std::fs::write(&path, &image.bytes).ok()?;
    Some(path)
}

fn note(text: String, a: &Appearance) -> AnyElement {
    a.text(div(), &a.base.text_style.meta)
        .flex()
        .items_center()
        .gap(px(10.))
        .text_color(a.base.text.tertiary.0)
        .child(div().w(px(18.)).h(px(1.)).bg(a.frame.panel.hairline.0))
        .child(text)
        .into_any_element()
}

/// A row that opens what is under it.
fn disclosure(id: SharedString, open: bool, a: &Appearance) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .text_size(px(13.))
        .text_color(a.base.text.tertiary.0)
        .hover(|el| el.text_color(a.base.text.secondary.0))
        .child(
            Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12.)),
        )
}

/// A tool's icon and its most telling argument.
/// An entry in the stream's column, spaced from the next.
fn frame(body: AnyElement) -> AnyElement {
    div()
        .w_full()
        .flex()
        .justify_center()
        .px(px(20.))
        .pb(px(14.))
        .child(div().w_full().max_w(px(MEASURE)).child(body))
        .into_any_element()
}

/// Thoughts and tool calls: what an agent does between what it says.
fn step(entry: &Entry) -> bool {
    matches!(entry, Entry::Thinking(_) | Entry::Tool(_))
}

/// The run of steps `ix` is in, or `ix` alone when it is not a step.
fn run(entries: &[Entry], ix: usize) -> Range<usize> {
    if !entries.get(ix).is_some_and(step) {
        return ix..ix + 1;
    }
    let start = entries[..ix]
        .iter()
        .rposition(|e| !step(e))
        .map_or(0, |i| i + 1);
    let end = entries[ix..]
        .iter()
        .position(|e| !step(e))
        .map_or(entries.len(), |i| ix + i);
    start..end
}

fn summary(tool: &Tool) -> (IconName, String) {
    let icon = match tool.name.as_str() {
        "Bash" => IconName::Terminal,
        "Read" => IconName::FileText,
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => IconName::FilePen,
        "Grep" | "Glob" => IconName::Search,
        "WebFetch" | "WebSearch" => IconName::Globe,
        "Agent" | "Task" => IconName::Bot,
        "TodoWrite" => IconName::ListTodo,
        "AskUserQuestion" => IconName::MessageSquare,
        _ => IconName::Wrench,
    };
    let arg = match tool.name.as_str() {
        "AskUserQuestion" => transcript::questions(&tool.input)
            .first()
            .map(|q| q.text.clone())
            .unwrap_or_default(),
        "TodoWrite" => String::new(),
        _ => ARG_KEYS
            .iter()
            .find_map(|k| tool.input.get(*k)?.as_str())
            .or_else(|| tool.input.as_object()?.values().find_map(Value::as_str))
            .unwrap_or_default()
            .lines()
            .next()
            .unwrap_or_default()
            .to_string(),
    };
    (icon, home(&arg))
}

/// What a tool was given and what it returned, for its open card.
fn detail(ix: usize, tool: &Tool, a: &Appearance) -> Vec<AnyElement> {
    let input = &tool.input;
    let text = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default();
    let mut out = Vec::new();
    match tool.name.as_str() {
        "Bash" => {
            if !text("description").is_empty() {
                out.push(
                    div()
                        .text_color(a.base.text.tertiary.0)
                        .child(text("description").to_string())
                        .into_any_element(),
                );
            }
            out.push(
                code(format!("in-{ix}"), format!("$ {}", text("command")), a).into_any_element(),
            );
        }
        "Edit" => out.push(diff(text("old_string"), text("new_string"), a)),
        "MultiEdit" => {
            for e in input["edits"].as_array().into_iter().flatten() {
                let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default();
                out.push(diff(s("old_string"), s("new_string"), a));
            }
        }
        "Write" => out.push(diff("", text("content"), a)),
        "Agent" | "Task" => out.push(
            fences::markdown(
                SharedString::from(format!("prompt-{ix}")),
                text("prompt").to_string(),
            )
            .into_any_element(),
        ),
        "Read" | "Grep" | "Glob" | "WebFetch" | "WebSearch" | "TodoWrite" | "AskUserQuestion" => {}
        _ => out.push(
            code(
                format!("in-{ix}"),
                serde_json::to_string_pretty(input).unwrap_or_default(),
                a,
            )
            .into_any_element(),
        ),
    }
    let edits = matches!(tool.name.as_str(), "Edit" | "MultiEdit" | "Write");
    match &tool.result {
        Some(o) if edits && o.ok => {}
        Some(Outcome { ok, text }) if text.trim().is_empty() => out.push(
            div()
                .text_color(a.base.text.tertiary.0)
                .child(if *ok { "(no output)" } else { "failed" })
                .into_any_element(),
        ),
        Some(Outcome { ok, text }) => out.push(
            code(format!("out-{ix}"), text.clone(), a)
                .when(!ok, |el| el.text_color(a.base.status.danger.color.0))
                .into_any_element(),
        ),
        None => out.push(
            div()
                .text_color(a.base.text.tertiary.0)
                .child("No result yet.")
                .into_any_element(),
        ),
    }
    out
}

fn todos(input: &Value, a: &Appearance) -> Div {
    let s = &a.base.status;
    let rows = input["todos"].as_array().into_iter().flatten().map(|t| {
        let status = t["status"].as_str().unwrap_or_default();
        let (icon, color) = match status {
            "completed" => (IconName::CircleCheck, s.ok.color.0),
            "in_progress" => (IconName::CircleDot, s.working.color.0),
            _ => (IconName::Circle, a.base.text.tertiary.0),
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                Icon::new(icon)
                    .size(px(a.base.icon.size_small))
                    .text_color(color),
            )
            .child(
                div()
                    .when(status == "completed", |el| {
                        el.line_through().text_color(a.base.text.tertiary.0)
                    })
                    .child(t["content"].as_str().unwrap_or_default().to_string()),
            )
    });
    div()
        .px(px(14.))
        .pb(px(10.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .children(rows)
}

fn code(id: impl Into<SharedString>, text: String, a: &Appearance) -> gpui::Stateful<Div> {
    a.text(div(), &a.base.text_style.code)
        .id(id.into())
        .max_h(px(OUTPUT_HEIGHT))
        .overflow_y_scroll()
        .px(px(10.))
        .py(px(8.))
        .rounded(px(a.frame.radius.chip))
        .bg(a.base.surface.well.0)
        .text_color(a.base.text.secondary.0)
        .child(text)
}

/// `before` taken out and `after` put in, a line each.
fn diff(before: &str, after: &str, a: &Appearance) -> AnyElement {
    let s = &a.base.status;
    let line = |sign: &'static str, text: &str, color: gpui::Hsla| {
        div()
            .px(px(10.))
            .flex()
            .gap(px(8.))
            .bg(color.alpha(0.08))
            .child(div().flex_shrink_0().text_color(color).child(sign))
            .child(
                div()
                    .min_w_0()
                    .text_color(a.base.text.primary.0)
                    .child(text.to_string()),
            )
    };
    let gone = before
        .lines()
        .filter(|_| !before.is_empty())
        .map(|l| line("−", l, s.danger.color.0));
    let added = after.lines().map(|l| line("+", l, s.ok.color.0));
    a.text(div(), &a.base.text_style.code)
        .py(px(6.))
        .overflow_hidden()
        .rounded(px(a.frame.radius.chip))
        .bg(a.base.surface.well.0)
        .children(gone)
        .children(added)
        .into_any_element()
}

/// One question of an open `AskUserQuestion`, its options as rows to pick.
fn question(
    qi: usize,
    q: &Question,
    chosen: &[usize],
    tool: &str,
    a: &Appearance,
    cx: &mut Context<Stream>,
) -> Div {
    let options = q.options.iter().enumerate().map(|(oi, (label, about))| {
        let on = chosen.contains(&oi);
        let (tool, multi) = (tool.to_string(), q.multi);
        div()
            .id(SharedString::from(format!("q-{qi}-{oi}")))
            .px(px(10.))
            .py(px(7.))
            .flex()
            .items_start()
            .gap(px(10.))
            .cursor_pointer()
            .rounded(px(a.frame.radius.control))
            .border_1()
            .border_color(if on {
                a.accent.line
            } else {
                gpui::transparent_black()
            })
            .when(on, |el| el.bg(a.accent.soft))
            .hover(|el| el.bg(a.base.fill.hover.0))
            .child(div().pt(px(2.)).child(if multi {
                widgets::checkbox(on, 15., cx)
            } else {
                radio(on, a)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::MEDIUM).child(label.clone()))
                    .when(!about.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(13.))
                                .text_color(a.base.text.secondary.0)
                                .child(about.clone()),
                        )
                    }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.pick(&tool, qi, oi, multi, cx)))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .when(!q.header.is_empty(), |el| {
            el.child(
                a.text(div(), &a.base.text_style.label)
                    .text_color(a.base.text.tertiary.0)
                    .child(a.base.text_style.label.case(&q.header)),
            )
        })
        .child(
            div()
                .pb(px(4.))
                .font_weight(FontWeight::MEDIUM)
                .child(q.text.clone()),
        )
        .children(options)
}

fn radio(on: bool, a: &Appearance) -> Div {
    div()
        .size(px(15.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(if on {
            a.accent.accent
        } else {
            a.base.text.tertiary.0
        })
        .when(on, |el| {
            el.child(div().size(px(7.)).rounded_full().bg(a.accent.accent))
        })
}

/// A panel above the composer for what Claude waits on.
fn dock(icon: IconName, title: &str, color: gpui::Hsla, a: &Appearance) -> Div {
    div()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .rounded(px(a.frame.radius.panel))
        .border_1()
        .border_color(color.alpha(0.4))
        .bg(a.surface(appearance::Surface::Card))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(Icon::new(icon).size(px(a.base.icon.size_small)))
                .child(title.to_string()),
        )
}

/// `primary` on the left, and a way to the terminal on the right.
fn actions(primary: impl IntoElement, cx: &mut Context<Stream>) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(primary)
        .child(
            widgets::button("to-terminal", "Answer in terminal", "⌘T", false, cx)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Flip))),
        )
}

/// The last non-blank lines of a pane.
fn tail(screen: &str) -> String {
    let lines: Vec<&str> = screen
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(PROMPT_LINES)..].join("\n")
}

/// `path` with the home directory as `~`.
fn home(s: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() => s.replace(&h, "~"),
        _ => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_span_the_steps_between_messages() {
        let tool = || {
            Entry::Tool(Tool {
                id: String::new(),
                name: "Bash".into(),
                input: Value::Null,
                result: None,
            })
        };
        let e = vec![
            Entry::Says("a".into()),
            Entry::Thinking("t".into()),
            tool(),
            tool(),
            Entry::Says("b".into()),
            tool(),
        ];
        assert_eq!(run(&e, 0), 0..1);
        assert_eq!(run(&e, 1), 1..4);
        assert_eq!(run(&e, 3), 1..4);
        assert_eq!(run(&e, 5), 5..6);
    }
}
