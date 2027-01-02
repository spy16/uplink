//! A Claude session drawn as a conversation, read from its transcript as it
//! grows. Its questions and permission prompts are answered here; anything
//! else is one key away, in the terminal.

mod fences;
mod pane;
mod paths;
mod refs;

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, BoxShadow, ClipboardEntry, Context, Div, Entity,
    EventEmitter, ExternalPaths, FocusHandle, Focusable, FollowMode, FontWeight, Image,
    ImageFormat, KeyDownEvent, ListAlignment, ListState, ObjectFit, PathPromptOptions,
    SharedString, Subscription, Task, Window, div, img, list, point, prelude::*, pulsating_between,
    px, relative,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::Scrollbar;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{InputEvent, Paste, Textarea, TextareaState};
use serde_json::Value;
use similar::{ChangeTag, TextDiff};
use uplink_api::core::transcript::{
    self, Agent, Entry, Outcome, Picture, Question, Tool, Transcript,
};
use uplink_api::core::{config, session, time};
use uplink_api::{Attach, Dirs, Host, Locate};

use crate::appearance::{self, Appearance};
use crate::{ctx, measure, widgets};

pub use pane::{AgentPane, bindings};
use pane::{Allow, Deny, Latest, PageDown, PageUp};
use paths::Paths;

// ===== constants =====

const POLL: Duration = Duration::from_millis(300);
/// The keys that answer a permission prompt.
const ALLOW: &str = "1";
const DENY: &str = "Escape";
/// How long Claude takes to put an answered prompt away.
const ANSWERED: Duration = Duration::from_millis(700);
/// Polls between looking the transcript up again: `/clear` moves it.
const RELOCATE: u32 = 10;
/// Space under a step row.
const STEP_GAP: f32 = 2.;
/// How tall a permission prompt grows before it scrolls.
const PROMPT_HEIGHT: f32 = 280.;
/// Images Claude Code attaches when their path is pasted.
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
/// What you typed and did not send, a file per session, under `~/.uplink`.
const DRAFTS: &str = "drafts";
/// Where a pasted image is written, for its path to be sent.
const PASTES: &str = "uplink-images";
const THUMB: f32 = 56.;
/// Polls between looking for subagents.
const AGENTS: u32 = 3;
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
    /// Tool outputs shown past the clamp, by index.
    full: HashSet<usize>,
    composer: Entity<TextareaState>,
    /// The open question's id, and the options picked for each of its
    /// questions.
    picks: Option<(String, Vec<Vec<usize>>)>,
    /// The open question's id, and which of its questions is shown.
    shown: Option<(String, usize)>,
    /// The dialog Claude may be on, by what the unit says.
    asking: Option<Dialog>,
    /// That dialog as the pane has it: gone once it is answered, which the
    /// hooks tell only later.
    dialog: Option<String>,
    /// Starts the agent with what you write, while it is stopped.
    tell: Option<Tell>,
    /// Told of once it is in sight again: nothing is read till then.
    wake: async_channel::Sender<()>,
    on: bool,
    /// Images to send with the next message.
    attached: Vec<PathBuf>,
    /// Messages Claude has queued, and when its turn started: the
    /// transcript's, as last read.
    queued: Vec<String>,
    since: Option<i64>,
    /// Subagents at work.
    agents: Vec<Agent>,
    /// What its messages name: whose repos, and which files.
    names: Names,
    /// The width of its column as last laid out.
    width: f32,
    /// The images in your messages, decoded once, by their bytes' address.
    pictures: HashMap<usize, Arc<Image>>,
    _poll: Task<()>,
    _composer: Subscription,
}

/// What a name in a message stands for.
#[derive(Clone)]
pub(crate) struct Names {
    /// Who owns a bare `repo#n`.
    org: Option<String>,
    /// The paths that exist.
    paths: Arc<Paths>,
    dirs: Dirs,
}

/// Asks for the terminal: for what the stream does not answer.
pub struct Flip;

/// A dialog Claude puts up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    /// For leave to use a tool.
    Permission,
    /// Before it begins: whether to trust the folder, how to resume.
    Start,
}

/// Starts a stopped agent in a workspace with a message, or with none when
/// that is empty.
pub type Tell = Arc<dyn Fn(&Host, &str, &str) -> anyhow::Result<()> + Send + Sync>;

// ===== public API =====

impl Stream {
    pub fn new(
        attach: &Attach,
        locate: Locate,
        tell: Option<Tell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (wake, woken) = async_channel::bounded(1);
        let composer = cx.new(|cx| {
            let mut c = TextareaState::new(window, cx)
                .placeholder("Message Claude…")
                .auto_grow(1, 10)
                .submit_on_enter(true);
            if let Ok(text) = std::fs::read_to_string(draft(&attach.session)) {
                c.set_value(text, window, cx);
            }
            c
        });
        let sub = cx.subscribe_in(
            &composer,
            window,
            |this, c, event, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
                InputEvent::Change => keep(&this.session, &c.read(cx).value()),
                _ => {}
            },
        );
        let list = ListState::new(0, ListAlignment::Bottom, px(600.));
        list.set_follow_mode(FollowMode::Tail);
        let this = cx.entity().downgrade();
        list.set_scroll_handler(move |_, _, cx| {
            let _ = this.update(cx, |_, cx| cx.notify());
        });
        let transcript = Arc::new(Mutex::new(None));
        Self {
            session: attach.session.clone(),
            _poll: poll(locate, transcript.clone(), attach, woken, cx),
            names: Names {
                org: ctx::host(cx)
                    .core(&ctx::workspace(cx))
                    .ok()
                    .and_then(|w| w.org().map(str::to_string)),
                paths: Arc::default(),
                dirs: attach.dirs.clone(),
            },
            width: 0.,
            transcript,
            list,
            open: HashSet::new(),
            runs: HashSet::new(),
            full: HashSet::new(),
            composer,
            picks: None,
            shown: None,
            asking: None,
            dialog: None,
            tell,
            wake,
            on: true,
            attached: Vec::new(),
            queued: Vec::new(),
            since: None,
            agents: Vec::new(),
            pictures: HashMap::new(),
            _composer: sub,
        }
    }

    pub fn set_dialog(&mut self, asking: Option<Dialog>, cx: &mut Context<Self>) {
        if self.asking != asking {
            self.asking = asking;
            self.dialog = None;
            cx.notify();
        }
    }

    pub fn set_tell(&mut self, tell: Option<Tell>, cx: &mut Context<Self>) {
        self.tell = tell;
        cx.notify();
    }

    pub fn shown(&mut self, on: bool) {
        self.on = on;
        if on {
            let _ = self.wake.try_send(());
        }
    }

    /// Starts the stopped agent, with nothing said.
    fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tell) = self.tell.clone() {
            ctx::act(window, cx, move |host, ws| tell(host, ws, ""), |_, _, _| {});
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().trim().to_string();
        if text.is_empty() && self.attached.is_empty() {
            return;
        }
        let tell = self.tell.clone();
        let images = std::mem::take(&mut self.attached);
        let name = self.session.clone();
        let this = cx.entity().downgrade();
        self.jump();
        ctx::act(
            window,
            cx,
            move |host, ws| {
                let sent = match tell {
                    Some(tell) => {
                        let paths = images.iter().map(|p| p.display().to_string());
                        let text = paths.chain([text]).collect::<Vec<_>>().join("\n");
                        tell(host, ws, text.trim()).map_err(|e| e.to_string())
                    }
                    None => session::send_with(&name, &images, &text),
                };
                Ok(sent.map_err(|e| (e, images)))
            },
            move |sent, window, cx| {
                let failed = this.update(cx, |this, cx| match sent {
                    Ok(()) => {
                        this.composer
                            .update(cx, |c, cx| c.set_value("", window, cx));
                        keep(&this.session, "");
                        None
                    }
                    Err((e, images)) => {
                        this.attached.splice(..0, images);
                        cx.notify();
                        Some(e)
                    }
                });
                if let Ok(Some(e)) = failed {
                    crate::report(Err(anyhow::Error::msg(e)), window, cx);
                }
            },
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

    /// The permission prompt that is up.
    fn permission(&self) -> Option<&String> {
        self.dialog.as_ref().filter(|_| self.question().is_none())
    }

    /// ⌘↵ and ⌘.: yes or no to the dialog on show. ⌘↵ starts a stopped agent
    /// too, while there is nothing to send.
    fn verdict(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let nothing = self.attached.is_empty() && self.composer.read(cx).value().trim().is_empty();
        if yes && nothing && self.tell.is_some() {
            return self.resume(window, cx);
        }
        let Some(dialog) = self.permission() else {
            return cx.propagate();
        };
        let keys = match self.asking {
            Some(Dialog::Start) => {
                let listed = session::choices(dialog);
                let (ok, no) = verdicts(&listed);
                let pick = if yes { ok } else { no };
                pick.map(|i| listed[i].keys.clone())
            }
            _ => None,
        };
        let plain = if yes { ALLOW } else { DENY };
        self.reply(keys.unwrap_or(vec![plain.into()]), window, cx);
    }

    /// Answers the dialog on show, once.
    fn reply(&mut self, keys: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.dialog.take();
        let name = self.session.clone();
        ctx::act(
            window,
            cx,
            move |host, ws| {
                // One that took its place must not get its answer.
                anyhow::ensure!(
                    session::dialog(&name) == shown,
                    "Claude's prompt has changed: read it again"
                );
                session::press(&name, &keys).map_err(anyhow::Error::msg)?;
                std::thread::sleep(ANSWERED);
                host.core(ws)?.settle();
                Ok(())
            },
            |_, _, _| {},
        );
        cx.notify();
    }

    fn question(&self) -> Option<Tool> {
        if self.tell.is_some() {
            return None;
        }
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
        if !multi {
            self.shown = Some((id.to_string(), q + 1));
        }
        cx.notify();
    }

    fn show(&mut self, id: &str, q: usize, cx: &mut Context<Self>) {
        self.shown = Some((id.to_string(), q));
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
        let (entry, folded, close) = {
            let guard = self.transcript.lock().ok();
            let entries = guard
                .as_ref()
                .and_then(|g| g.as_ref())
                .map_or(&[][..], |t| &t.entries[..]);
            let run = run(entries, ix);
            let live = run.end == entries.len() && self.since.is_some();
            let fold = match live {
                true => run.start..run.end - 1,
                false => run,
            };
            let folded = (fold.len() > 1 && fold.contains(&ix)).then(|| {
                (
                    fold.clone(),
                    self.runs.contains(&fold.start),
                    (ix == fold.start).then(|| entries[fold.clone()].to_vec()),
                )
            });
            // A step sits close to a step after it, even past a closed run.
            let next = match &folded {
                Some((fold, false, _)) => fold.end,
                _ => ix + 1,
            };
            let close = entries.get(next).is_some_and(step);
            (entries.get(ix).cloned(), folded, close)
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
                let gap = if close {
                    STEP_GAP
                } else {
                    a.base.stream.block_gap
                };
                return frame(head.expect("the run's first entry"), gap, self.width, &a);
            }
        }
        let gap = match (entry.as_ref().is_some_and(step), close) {
            (true, true) => STEP_GAP,
            (true, false) => a.base.stream.block_gap,
            (false, _) => a.base.stream.turn_gap,
        };
        let body = match entry {
            Some(Entry::You(text, pictures)) => {
                let images = pictures.iter().map(|p| self.picture(p)).collect();
                you(text, images, &a)
            }
            Some(Entry::Says(text)) if text.trim().is_empty() => div().into_any_element(),
            Some(Entry::Says(text)) => a
                .text(div(), &a.base.text_style.stream)
                .child(fences::markdown(
                    SharedString::from(format!("says-{ix}")),
                    &text,
                    &self.names,
                ))
                .into_any_element(),
            Some(Entry::Thinking(text)) => self.thinking(ix, text, &a, cx),
            Some(Entry::Tool(tool)) if self.question().is_some_and(|q| q.id == tool.id) => {
                self.render_question(&tool, &a, cx).into_any_element()
            }
            Some(Entry::Tool(tool)) => self.tool(ix, tool, &a, cx),
            Some(Entry::Note(text)) => note(text, &a),
            None => div().into_any_element(),
        };
        frame(
            match head {
                Some(head) => div()
                    .flex()
                    .flex_col()
                    .gap(px(STEP_GAP))
                    .child(head)
                    .child(body)
                    .into_any_element(),
                None => body,
            },
            gap,
            self.width,
            &a,
        )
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
        row(SharedString::from(format!("steps-{start}")), a)
            .child(gutter(
                Icon::new(if opened {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(px(12.))
                .into_any_element(),
                a,
            ))
            .child(div().flex_shrink_0().child(format!("{} steps", run.len())))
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
            .child(
                row(SharedString::from(format!("think-{ix}")), a)
                    .child(gutter(
                        Icon::new(IconName::Brain).size(px(13.)).into_any_element(),
                        a,
                    ))
                    .child(if text.trim().is_empty() {
                        "Thought"
                    } else {
                        "Thinking"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(ix, cx))),
            )
            .when(open, |el| {
                el.child(
                    a.text(div(), &a.base.text_style.body)
                        .pl(px(a.base.stream.gutter))
                        .pt(px(4.))
                        .pb(px(8.))
                        .text_color(a.base.text.secondary.0)
                        .child(text),
                )
            })
            .into_any_element()
    }

    fn tool(&self, ix: usize, tool: Tool, a: &Appearance, cx: &mut Context<Self>) -> AnyElement {
        let open = self.open.contains(&ix);
        let s = &a.base.status;
        let (icon, arg) = summary(&tool);
        let failed = tool.result.as_ref().is_some_and(|o| !o.ok);
        let glyph = match failed {
            true => Icon::new(IconName::X)
                .size(px(13.))
                .text_color(s.danger.color.0),
            false => Icon::new(icon).size(px(13.)),
        };
        let counts = changes(&tool).map(|(added, gone)| {
            a.text(div(), &a.base.text_style.mono_meta)
                .flex_shrink_0()
                .flex()
                .gap(px(6.))
                .child(div().text_color(s.ok.color.0).child(format!("+{added}")))
                .child(div().text_color(s.danger.color.0).child(format!("−{gone}")))
        });
        let group = SharedString::from(format!("tool-{ix}"));
        let copy = subject(&tool).map(|text| {
            widgets::copy(format!("copy-{ix}"), text)
                .invisible()
                .group_hover(group.clone(), |el| el.visible())
        });
        let header = row(group.clone(), a)
            .group(group)
            .child(gutter(glyph.into_any_element(), a))
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if failed {
                        s.danger.color.0
                    } else {
                        a.base.text.secondary.0
                    })
                    .child(tool.name.clone()),
            )
            .child(
                a.text(div(), &a.base.text_style.mono_meta)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(arg),
            )
            .children(copy)
            .children(counts)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(ix, cx)));
        let todos = (tool.name == "TodoWrite").then(|| todos(&tool.input, a));
        let full = self.full.contains(&ix);
        let (blocks, hidden) = match open {
            true => detail(ix, &tool, full, &self.names, a),
            false => (Vec::new(), 0),
        };
        let more = (open && (hidden > 0 || full)).then(|| {
            row(SharedString::from(format!("all-{ix}")), a)
                .child(gutter(div().into_any_element(), a))
                .child(match full {
                    true => "Show less".to_string(),
                    false => format!("Show all · {hidden} more lines"),
                })
                .on_click(cx.listener(move |this, _, _, cx| this.expand(ix, cx)))
        });
        div()
            .flex()
            .flex_col()
            .child(header)
            .children(todos)
            .when(open, |el| {
                el.child(
                    div()
                        .pl(px(a.base.stream.gutter))
                        .pt(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .children(blocks),
                )
            })
            .children(more)
            .into_any_element()
    }

    fn expand(&mut self, ix: usize, cx: &mut Context<Self>) {
        if !self.full.remove(&ix) {
            self.full.insert(ix);
        }
        self.list.splice(ix..ix + 1, 1);
        cx.notify();
    }

    /// Back to the newest entry, following it as the turn goes on.
    fn jump(&self) {
        self.list.scroll_to_end();
        self.list.set_follow_mode(FollowMode::Tail);
    }

    /// Scrolls most of a view, down or up (-1).
    fn page(&self, way: f32, cx: &mut Context<Self>) {
        let view = self.list.viewport_bounds().size.height;
        // At the end the list counts from below its last entry, not from the
        // top of what is in view.
        let past = match self.list.logical_scroll_top().item_ix >= self.list.item_count() {
            true => view,
            false => px(0.),
        };
        self.list.scroll_by(view * 0.85 * way - past);
        cx.notify();
    }

    /// Scrolls to the message of yours before (`back`) or after the top
    /// entry in view.
    fn turn(&self, back: bool) {
        let top = self.list.logical_scroll_top().item_ix;
        let Some(ix) = self.transcript.lock().ok().and_then(|t| {
            let entries = &t.as_ref()?.entries;
            let you = |i: &usize| matches!(entries[*i], Entry::You(..));
            match back {
                true => (0..top).rev().find(you),
                false => (top + 1..entries.len()).find(you),
            }
        }) else {
            return;
        };
        self.list.pause_following_tail();
        self.list.scroll_to_reveal_item(ix);
        self.list.scroll_to(gpui::ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
    }

    /// Turn jumps and ⌃C, ahead of the composer. ⌃C stops the
    /// turn under way, or clears the composer, as it does in Claude Code;
    /// otherwise it is left alone, since a second one there quits.
    fn keys(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = &k.modifiers;
        let empty = self.composer.read(cx).value().is_empty();
        let ctrl = m.control && !m.platform && !m.alt && !m.shift;
        match k.key.as_str() {
            "c" if ctrl && self.since.is_some() => self.press(vec!["C-c".into()], window, cx),
            "c" if ctrl && !empty => self
                .composer
                .update(cx, |c, cx| c.set_value("", window, cx)),
            "up" if m.alt && !m.platform => self.turn(true),
            "down" if m.alt && !m.platform => self.turn(false),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The open question, as choices to pick and send. It stands where Claude
    /// asked it, so what led to it can be read before answering.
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
        let last = questions.len().saturating_sub(1);
        let page = self
            .shown
            .as_ref()
            .filter(|(id, _)| *id == tool.id)
            .map_or(0, |(_, p)| (*p).min(last));
        let answered = |qi: usize| picks.get(qi).is_some_and(|p| !p.is_empty());
        let tabs = (questions.len() > 1).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(questions.iter().enumerate().map(|(qi, q)| {
                    let name = match q.header.is_empty() {
                        true => format!("Question {}", qi + 1),
                        false => q.header.clone(),
                    };
                    let name = match answered(qi) {
                        true => format!("✓ {name}"),
                        false => name,
                    };
                    let (fg, bg) = match qi == page {
                        true => (a.accent.accent, a.accent.soft),
                        false => (a.base.text.secondary.0, a.base.fill.raised.0),
                    };
                    let id = tool.id.clone();
                    widgets::pill(name, fg, bg, cx)
                        .id(SharedString::from(format!("q-tab-{qi}")))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.show(&id, qi, cx)))
                }))
        });
        let blocks = questions.get(page).map(|q| {
            let chosen = picks.get(page).cloned().unwrap_or_default();
            question(page, q, &chosen, &tool.id, a, cx)
        });
        let send = if ready {
            let tool = tool.clone();
            widgets::button("answer", "Answer", "↵", true, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.answer(&tool, window, cx)))
        } else {
            widgets::button("answer", "Answer", "", false, cx).opacity(0.5)
        };
        dock(
            IconName::MessageSquare,
            "Claude asks",
            a.base.text.secondary.0,
            a,
        )
        .children(tabs)
        .children(blocks)
        .child(actions(send, cx))
    }

    /// A permission prompt, shown as the pane has it.
    fn render_permission(&self, dialog: &str, a: &Appearance, cx: &mut Context<Self>) -> Div {
        let allow = widgets::button("allow", "Allow", "⌘↵", true, cx)
            .on_click(cx.listener(|this, _, window, cx| this.verdict(true, window, cx)));
        let deny = widgets::button("deny", "Deny", "⌘.", false, cx)
            .on_click(cx.listener(|this, _, window, cx| this.verdict(false, window, cx)));
        let listed = session::choices(dialog);
        let (title, answers) = match self.asking {
            Some(Dialog::Start) if !listed.is_empty() => {
                let (yes, no) = verdicts(&listed);
                let answers: Vec<_> = listed
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let key = match Some(i) {
                            i if i == yes => "⌘↵",
                            i if i == no => "⌘.",
                            _ => "",
                        };
                        let id = SharedString::from(format!("choice-{i}"));
                        widgets::button(id, &c.label, key, Some(i) == yes, cx).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.reply(c.keys.clone(), window, cx)
                            }),
                        )
                    })
                    .collect();
                ("Claude asks before it starts", answers)
            }
            _ => ("Claude asks for permission", vec![allow, deny]),
        };
        dock(
            IconName::TriangleAlert,
            title,
            a.base.status.warn.color.0,
            a,
        )
        .child(
            div()
                .id("permission")
                .max_h(px(PROMPT_HEIGHT))
                .overflow_y_scroll()
                .child(code("permission-prompt", dialog, None, a).0),
        )
        .child(actions(
            div().flex().flex_wrap().gap(px(8.)).children(answers),
            cx,
        ))
    }

    /// What the turn under way is doing: the tool it waits on, or thinking.
    fn activity(&self) -> String {
        if self.question().is_some() {
            return "Waiting for your answer".into();
        }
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
                .size(px(28.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
        };
        let attach = round("attach")
            .text_color(a.base.text.tertiary.0)
            .hover(|el| {
                el.bg(a.base.fill.hover.0)
                    .text_color(a.base.text.secondary.0)
            })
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
        let field = div()
            .w_full()
            .max_w(px(self.width))
            .pl(px(14.))
            .pr(px(8.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(a.frame.radius.panel))
            .bg(a.base.surface.well.0)
            .border_1()
            .border_color(if focused {
                a.accent.line
            } else {
                a.frame.panel.hairline.0
            })
            .when(focused, |el| {
                el.shadow(vec![BoxShadow {
                    color: a.accent.soft,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(4.),
                    inset: false,
                }])
            })
            .when(!self.attached.is_empty(), |el| {
                el.child(
                    div()
                        .pt(px(4.))
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .children(thumbs),
                )
            })
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(
                        a.text(div(), &a.base.text_style.stream)
                            .flex_1()
                            .min_w_0()
                            .py(px(3.))
                            .child(Textarea::new(&self.composer).appearance(false)),
                    )
                    .child(attach)
                    .child(send),
            );
        div()
            .w_full()
            .px(px(a.base.stream.pad_x))
            .pt(px(4.))
            .pb(px(16.))
            .flex()
            .justify_center()
            .capture_action(cx.listener(Self::paste))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.attach(paths.paths().iter().cloned(), cx);
            }))
            .child(field)
    }

    /// The turn under way, its subagents and what waits for it, as one bar;
    /// or that the agent is stopped.
    fn render_activity(&self, a: &Appearance, cx: &mut Context<Self>) -> Option<Div> {
        if self.tell.is_some() {
            return Some(self.render_stopped(a, cx));
        }
        // Left over from a turn that ended oddly, a message is not waiting.
        let queued = self.queued.iter().filter(|_| self.since.is_some());
        let line = || {
            div()
                .h(px(a.base.stream.row))
                .flex()
                .items_center()
                .gap(px(8.))
        };
        let clock = |since: i64| {
            a.text(div(), &a.base.text_style.mono_meta)
                .flex_shrink_0()
                .text_color(a.base.text.tertiary.0)
                .child(elapsed(since))
        };
        let turn = self.since.map(|since| {
            let label = div()
                .min_w_0()
                .truncate()
                .text_color(a.base.text.secondary.0)
                .child(self.activity());
            let label = match widgets::moving(cx) {
                true => label
                    .with_animation(
                        "thinking",
                        Animation::new(Duration::from_millis(2000))
                            .repeat()
                            .with_easing(pulsating_between(0.5, 1.)),
                        |el, delta| el.opacity(delta),
                    )
                    .into_any_element(),
                false => label.into_any_element(),
            };
            line()
                .child(gutter(
                    widgets::spinner("turn", a.base.text.tertiary.0, 12., cx),
                    a,
                ))
                .child(label)
                .child(clock(since))
                .child(div().flex_1())
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(a.base.text.tertiary.0)
                        .child(widgets::keycap("⌃C", cx))
                        .child("stop"),
                )
        });
        let agents = self.agents.iter().map(|agent| {
            let doing = agent.doing.as_ref().map(|t| {
                let (_, arg) = summary(t);
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(a.base.text.tertiary.0)
                    .child(format!("{} {arg}", t.name))
            });
            line()
                .child(gutter(
                    Icon::new(IconName::Bot)
                        .size(px(13.))
                        .text_color(a.base.text.tertiary.0)
                        .into_any_element(),
                    a,
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(240.))
                        .truncate()
                        .text_color(a.base.text.secondary.0)
                        .child(agent.description.clone()),
                )
                .children(doing)
                .child(div().flex_1())
                .child(clock(agent.since))
        });
        let queued = queued.map(|q| {
            line()
                .child(gutter(
                    Icon::new(IconName::Clock)
                        .size(px(13.))
                        .text_color(a.base.text.tertiary.0)
                        .into_any_element(),
                    a,
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(a.base.text.tertiary.0)
                        .child("Queued"),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(a.base.text.secondary.0)
                        .child(q.replace('\n', " ")),
                )
        });
        let lines: Vec<Div> = turn.into_iter().chain(agents).chain(queued).collect();
        (!lines.is_empty()).then(|| {
            a.text(div(), &a.base.text_style.meta)
                .w_full()
                .max_w(px(self.width))
                .flex()
                .flex_col()
                .children(lines)
        })
    }
}

impl Stream {
    fn render_stopped(&self, a: &Appearance, cx: &mut Context<Self>) -> Div {
        a.text(div(), &a.base.text_style.meta)
            .w_full()
            .max_w(px(self.width))
            .flex()
            .items_center()
            .gap(px(12.))
            .text_color(a.base.text.secondary.0)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child("The agent is not running. A message starts it again."),
            )
            .child(
                widgets::button("resume", "Resume agent", "⌘↵", false, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.resume(window, cx))),
            )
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
        let width = measure::of(a.base.stream.measure, cx);
        if self.width != width {
            self.width = width;
            self.list.remeasure();
        }
        let empty = self.list.item_count() == 0;
        let read = self.transcript.lock().is_ok_and(|t| t.is_some());
        let asks = self.question().is_some();
        let permission = self.permission().cloned();
        let permission = permission.map(|d| self.render_permission(&d, &a, cx));
        let activity = self.render_activity(&a, cx);
        let composer = self.render_composer(window, &a, cx);
        let behind = self.list.is_scrolled_to_end() == Some(false);
        let latest = behind.then(|| {
            a.text(div(), &a.base.text_style.meta)
                .id("latest")
                .absolute()
                .bottom(px(12.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .h(px(28.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(a.surface(appearance::Surface::Card))
                        .border_1()
                        .border_color(a.frame.panel.hairline.0)
                        .text_color(a.base.text.secondary.0)
                        .hover(|el| el.text_color(a.base.text.primary.0))
                        .child(Icon::new(IconName::ArrowDown).size(px(13.)))
                        .child(if asks { "Claude asks" } else { "Latest" })
                        .child(widgets::keycap("⌘↓", cx)),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.jump();
                    cx.notify();
                }))
        });
        let column = |el: Div| el.w_full().max_w(px(width));
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(a.base.text_style.stream.size))
            .bg(a.surface(appearance::Surface::Reading))
            .when(!a.hairline(), |el| {
                el.rounded_b(px(a.frame.radius.panel - a.frame.panel.border_width))
            })
            .capture_key_down(cx.listener(Self::keys))
            .on_action(cx.listener(|this, _: &Allow, w, cx| this.verdict(true, w, cx)))
            .on_action(cx.listener(|this, _: &Deny, w, cx| this.verdict(false, w, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.page(-1., cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.page(1., cx)))
            .on_action(cx.listener(|this, _: &Latest, _, cx| {
                // With a draft the key moves in it.
                if !this.composer.read(cx).value().is_empty() {
                    return cx.propagate();
                }
                this.jump();
                cx.notify();
            }))
            .child(div().relative().flex_1().min_h_0().pt(px(16.)).map(|el| {
                if empty {
                    el.flex()
                        .items_center()
                        .justify_center()
                        .text_color(a.base.text.tertiary.0)
                        .child(match read {
                            true => "Nothing said yet. Write below to start.",
                            false => "Reading the session…",
                        })
                } else {
                    el.child(
                        list(
                            self.list.clone(),
                            cx.processor(|this, ix, window, cx| this.render_entry(ix, window, cx)),
                        )
                        .size_full(),
                    )
                    .child(measure::edges(
                        a.base.stream.measure,
                        a.base.stream.pad_x,
                        cx,
                    ))
                    .child(Scrollbar::vertical(&self.list))
                    .children(latest)
                }
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(a.base.stream.pad_x))
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .children(activity)
                    .children(permission.map(column)),
            )
            .child(composer)
    }
}

// ===== private =====

/// Reads the transcript as it grows, looking it up again now and then, and
/// the pane's dialog while the agent asks.
fn poll(
    locate: Locate,
    transcript: Arc<Mutex<Option<Transcript>>>,
    attach: &Attach,
    woken: async_channel::Receiver<()>,
    cx: &mut Context<Stream>,
) -> Task<()> {
    let host = ctx::host(cx);
    let ws = ctx::workspace(cx).to_string();
    let (name, dirs) = (attach.session.clone(), attach.dirs.clone());
    cx.spawn(async move |this, cx| {
        let mut tick = 0u32;
        loop {
            let state =
                this.read_with(cx, |s, _| (s.asking.is_some(), s.on, s.names.paths.clone()));
            let Ok((asking, on, known)) = state else {
                return;
            };
            if !on {
                if woken.recv().await.is_err() {
                    return;
                }
                tick = 0;
                continue;
            }
            let dirs = dirs.clone();
            let (host, ws, locate, t, name) = (
                host.clone(),
                ws.clone(),
                locate.clone(),
                transcript.clone(),
                name.clone(),
            );
            let (first, count, tail, dialog, queued, since, agents, paths) = cx
                .background_executor()
                .spawn(async move {
                    let path = tick.is_multiple_of(RELOCATE).then(|| locate(&host, &ws));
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
                    let ran = guard.as_ref().is_some_and(|t| t.since.is_some());
                    let first = match fresh {
                        Some(next) => {
                            *guard = next;
                            Some(0)
                        }
                        None => guard.as_mut().and_then(|t| t.read().ok().flatten()),
                    };
                    let entries = guard.as_ref().map_or(&[][..], |t| &t.entries[..]);
                    let count = entries.len();
                    let paths = first.map(|f| {
                        let (mut paths, dirs) = ((*known).clone(), dirs());
                        for entry in entries.iter().skip(f) {
                            if let Entry::Says(text) = entry {
                                paths::find(text, &dirs, &mut paths);
                            }
                        }
                        Arc::new(paths)
                    });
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
                    let agents = tick
                        .is_multiple_of(AGENTS)
                        .then(|| guard.as_ref().map(Transcript::agents).unwrap_or_default());
                    drop(guard);
                    // No hook says that you stopped the turn.
                    if ran
                        && since.is_none()
                        && let Ok(ws) = host.core(&ws)
                    {
                        ws.settle();
                    }
                    let dialog = asking.then(|| session::dialog(&name)).flatten();
                    (first, count, tail, dialog, queued, since, agents, paths)
                })
                .await;
            tick += 1;
            let applied = this.update(cx, |s, cx| {
                // What a stopped agent was doing, it is not doing now.
                let stopped = s.tell.is_some();
                let since = since.filter(|_| !stopped);
                let agents = agents.map(|a| if stopped { Vec::new() } else { a });
                if let Some(paths) = paths {
                    s.names.paths = paths;
                }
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
                if s.dialog != dialog || s.queued != queued || s.since != since {
                    s.dialog = dialog;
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
                a.text(div(), &a.base.text_style.stream)
                    .max_w(relative(0.85))
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(a.frame.radius.panel))
                    .bg(a.base.fill.raised.0)
                    .child(text),
            )
        })
        .into_any_element()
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

/// A step's line: a glyph in the gutter, then what it did.
fn row(id: SharedString, a: &Appearance) -> gpui::Stateful<Div> {
    a.text(div(), &a.base.text_style.meta)
        .id(id)
        .h(px(a.base.stream.row))
        .flex()
        .items_center()
        .gap(px(8.))
        .cursor_pointer()
        .text_color(a.base.text.tertiary.0)
        .hover(|el| el.text_color(a.base.text.primary.0))
}

fn gutter(glyph: AnyElement, a: &Appearance) -> Div {
    div()
        .w(px(a.base.stream.gutter - 8.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .child(glyph)
}

/// An entry in the stream's column, `gap` above the next.
fn frame(body: AnyElement, gap: f32, width: f32, a: &Appearance) -> AnyElement {
    div()
        .w_full()
        .flex()
        .justify_center()
        .px(px(a.base.stream.pad_x))
        .pb(px(gap))
        .child(div().w_full().max_w(px(width)).child(body))
        .into_any_element()
}

/// Which of a dialog's choices say yes, for ⌘↵, and no, for ⌘.
fn verdicts(listed: &[session::Choice]) -> (Option<usize>, Option<usize>) {
    let no = |c: &session::Choice| c.label.starts_with("No");
    (
        listed.iter().position(|c| !no(c)),
        listed.iter().position(no),
    )
}

/// Thoughts and tool calls: what an agent does between what it says. An open
/// question is something it says.
fn step(entry: &Entry) -> bool {
    match entry {
        Entry::Thinking(_) => true,
        Entry::Tool(tool) => !tool.asks(),
        _ => false,
    }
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

/// What a tool was given and what it returned, for its open card, and how
/// many lines of it the clamp hides.
/// The command a step ran or the file it was on, to copy.
fn subject(tool: &Tool) -> Option<String> {
    let keys = ["command", "file_path", "notebook_path", "url", "path"];
    let text = keys.iter().find_map(|k| tool.input.get(*k)?.as_str())?;
    (!text.trim().is_empty()).then(|| text.to_string())
}

fn detail(
    ix: usize,
    tool: &Tool,
    full: bool,
    names: &Names,
    a: &Appearance,
) -> (Vec<AnyElement>, usize) {
    let input = &tool.input;
    let text = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default();
    let clamp = (!full).then_some(a.base.stream.clamp_lines);
    let mut out = Vec::new();
    let mut hidden = 0;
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
                code(
                    format!("in-{ix}"),
                    &format!("$ {}", text("command")),
                    None,
                    a,
                )
                .0,
            );
        }
        "Edit" => {
            let (el, h) = diff(text("old_string"), text("new_string"), clamp, a);
            out.push(el);
            hidden += h;
        }
        "MultiEdit" => {
            for e in input["edits"].as_array().into_iter().flatten() {
                let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default();
                let (el, h) = diff(s("old_string"), s("new_string"), clamp, a);
                out.push(el);
                hidden += h;
            }
        }
        "Write" => {
            let (el, h) = diff("", text("content"), clamp, a);
            out.push(el);
            hidden += h;
        }
        "Agent" | "Task" => out.push(
            fences::markdown(
                SharedString::from(format!("prompt-{ix}")),
                text("prompt"),
                names,
            )
            .into_any_element(),
        ),
        "Read" | "Grep" | "Glob" | "WebFetch" | "WebSearch" | "TodoWrite" | "AskUserQuestion" => {}
        _ => {
            let json = serde_json::to_string_pretty(input).unwrap_or_default();
            let (el, h) = code(format!("in-{ix}"), &json, clamp, a);
            out.push(el);
            hidden += h;
        }
    }
    let edits = matches!(tool.name.as_str(), "Edit" | "MultiEdit" | "Write");
    match &tool.result {
        Some(o) if edits && o.ok => {}
        Some(Outcome { ok, text }) if text.trim().is_empty() => out.push(
            div()
                .text_color(a.base.text.tertiary.0)
                .child(if *ok { "No output" } else { "Failed" })
                .into_any_element(),
        ),
        Some(Outcome { ok, text }) => {
            let (el, h) = code(format!("out-{ix}"), text, clamp, a);
            out.push(match ok {
                true => el,
                false => div()
                    .text_color(a.base.status.danger.color.0)
                    .child(el)
                    .into_any_element(),
            });
            hidden += h;
        }
        None => out.push(
            div()
                .text_color(a.base.text.tertiary.0)
                .child("No result yet.")
                .into_any_element(),
        ),
    }
    (out, hidden)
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
            .h(px(a.base.stream.row))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(gutter(
                Icon::new(icon)
                    .size(px(13.))
                    .text_color(color)
                    .into_any_element(),
                a,
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(status == "completed", |el| {
                        el.line_through().text_color(a.base.text.tertiary.0)
                    })
                    .child(t["content"].as_str().unwrap_or_default().to_string()),
            )
    });
    a.text(div(), &a.base.text_style.meta)
        .pl(px(a.base.stream.gutter))
        .pb(px(4.))
        .flex()
        .flex_col()
        .text_color(a.base.text.secondary.0)
        .children(rows)
}

/// `text` in a well, its first `clamp` lines when given, and how many lines
/// that hides.
/// Text in a well, its first lines, with a button to copy all of it; and how
/// many lines are left out.
fn code(
    id: impl Into<SharedString>,
    text: &str,
    clamp: Option<usize>,
    a: &Appearance,
) -> (AnyElement, usize) {
    let total = text.lines().count();
    let keep = clamp.unwrap_or(total).min(total);
    let shown = match keep < total {
        true => text.lines().take(keep).collect::<Vec<_>>().join("\n"),
        false => text.to_string(),
    };
    let id = id.into();
    let whole = text.strip_prefix("$ ").unwrap_or(text).to_string();
    let copy = widgets::copy(format!("{id}-copy"), whole)
        .absolute()
        .top(px(5.))
        .right(px(5.))
        .invisible()
        .group_hover(id.clone(), |el| el.visible());
    let el = a
        .text(div(), &a.base.text_style.code)
        .id(id.clone())
        .group(id)
        .relative()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(a.frame.radius.control))
        .bg(a.base.surface.well.0)
        .text_color(a.base.text.secondary.0)
        .child(shown)
        .child(copy)
        .into_any_element();
    (el, total - keep)
}

/// Lines added and taken out by an edit.
fn changes(tool: &Tool) -> Option<(usize, usize)> {
    let s = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let pairs: Vec<(String, String)> = match tool.name.as_str() {
        "Edit" => vec![(s(&tool.input, "old_string"), s(&tool.input, "new_string"))],
        "MultiEdit" => tool.input["edits"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| (s(e, "old_string"), s(e, "new_string")))
            .collect(),
        "Write" => vec![(String::new(), s(&tool.input, "content"))],
        _ => return None,
    };
    Some(pairs.iter().fold((0, 0), |(add, del), (before, after)| {
        let d = TextDiff::from_lines(before.as_str(), after.as_str());
        d.iter_all_changes()
            .fold((add, del), |(add, del), c| match c.tag() {
                ChangeTag::Insert => (add + 1, del),
                ChangeTag::Delete => (add, del + 1),
                ChangeTag::Equal => (add, del),
            })
    }))
}

/// `before` against `after`, line by line with three lines of context; at
/// most `clamp` lines unless it is None, and how many that hides.
fn diff(before: &str, after: &str, clamp: Option<usize>, a: &Appearance) -> (AnyElement, usize) {
    let s = &a.base.status;
    let d = TextDiff::from_lines(before, after);
    let mut lines: Vec<Option<(ChangeTag, String)>> = Vec::new();
    for (i, group) in d.grouped_ops(3).iter().enumerate() {
        if i > 0 {
            lines.push(None);
        }
        for op in group {
            lines.extend(d.iter_changes(op).map(|c| {
                Some((
                    c.tag(),
                    c.value().trim_end_matches(['\n', '\r']).to_string(),
                ))
            }));
        }
    }
    let total = lines.len();
    let keep = clamp.map_or(total, |c| c * 2).min(total);
    let rows = lines.into_iter().take(keep).map(|line| {
        let Some((tag, text)) = line else {
            return div()
                .px(px(12.))
                .text_color(a.base.text.tertiary.0)
                .child("⋯");
        };
        let (sign, color, fill) = match tag {
            ChangeTag::Insert => ("+", s.ok.color.0, Some(s.ok.color.0.alpha(0.10))),
            ChangeTag::Delete => ("−", s.danger.color.0, Some(s.danger.color.0.alpha(0.10))),
            ChangeTag::Equal => (" ", a.base.text.tertiary.0, None),
        };
        div()
            .px(px(12.))
            .flex()
            .gap(px(10.))
            .when_some(fill, |el, f| el.bg(f))
            .child(
                div()
                    .w(px(8.))
                    .flex_shrink_0()
                    .text_color(color)
                    .child(sign),
            )
            .child(
                div()
                    .min_w_0()
                    .text_color(match tag {
                        ChangeTag::Equal => a.base.text.secondary.0,
                        _ => a.base.text.primary.0,
                    })
                    .child(text),
            )
    });
    let el = a
        .text(div(), &a.base.text_style.code)
        .py(px(6.))
        .overflow_hidden()
        .rounded(px(a.frame.radius.control))
        .bg(a.base.surface.well.0)
        .children(rows)
        .into_any_element();
    (el, total - keep)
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

/// A card for what Claude waits on.
fn dock(icon: IconName, title: &str, color: gpui::Hsla, a: &Appearance) -> Div {
    div()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .rounded(px(a.frame.radius.panel))
        .border_1()
        .border_color(a.frame.panel.hairline.0)
        .bg(a.surface(appearance::Surface::Card))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    Icon::new(icon)
                        .size(px(a.base.icon.size_small))
                        .text_color(color),
                )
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

/// `path` with the home directory as `~`.
fn home(s: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() => s.replace(&h, "~"),
        _ => s.to_string(),
    }
}

fn draft(session: &str) -> PathBuf {
    config::base_path()
        .with_file_name(DRAFTS)
        .join(format!("{session}.md"))
}

/// Writes `text` as `session`'s draft; an empty one removes it.
fn keep(session: &str, text: &str) {
    let path = draft(session);
    let kept = match text.is_empty() {
        true => std::fs::remove_file(&path).or_else(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(e),
        }),
        false => std::fs::create_dir_all(path.parent().unwrap_or(&path))
            .and_then(|()| std::fs::write(&path, text)),
    };
    if let Err(e) = kept {
        eprintln!("uplink: draft {}: {e}", path.display());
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
