//! One open note: its Markdown in an editor, saved a moment after you stop
//! typing, or rendered.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_channel::Sender;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, SharedString, Subscription, Task, Window,
    actions, div, prelude::*, px,
};
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{Icon, IconName};
use uplink_api::Host;
use uplink_ui::{appearance, ctx, measure, navigate, report, unit_route, widgets};

use crate::api::{self, Backlink};

const SAVE_AFTER: Duration = Duration::from_millis(600);
/// The column widths of the rendered note and of its Markdown.
const PROSE: f32 = 620.;
const SOURCE: f32 = 660.;

actions!(notes, [Save]);

pub struct Doc {
    pub id: String,
    host: Arc<Host>,
    ws: SharedString,
    editor: Entity<EditorState>,
    /// The file as last read or written.
    disk: String,
    text: String,
    /// The file changed under unsaved edits; saving stops until resolved.
    pub conflict: bool,
    pub preview: bool,
    /// The note's folder, which its relative links start from.
    dir: PathBuf,
    backlinks: Vec<Backlink>,
    /// Where a followed link to another note is sent, to open it here.
    follow: Sender<String>,
    save: Task<()>,
    _subs: [Subscription; 2],
}

impl Doc {
    pub fn open(
        id: String,
        dir: PathBuf,
        follow: Sender<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host = ctx::host(cx);
        let ws = ctx::workspace(cx);
        let disk = api::read(&host, &ws, &id).unwrap_or_default();
        let backlinks = api::backlinks(&host, &ws, &id).unwrap_or_default();
        let editor = cx.new(|cx| {
            let mut e = EditorState::new(window, cx)
                .language("markdown")
                .line_number(false)
                .folding(false)
                .soft_wrap(true);
            e.set_value(disk.clone(), window, cx);
            e
        });
        let sub = cx.subscribe_in(&editor, window, |this: &mut Self, _, event, window, cx| {
            if let InputEvent::Change = event {
                this.text = this.editor.read(cx).value().to_string();
                this.schedule_save(window, cx);
            }
        });
        // The caret moving changes the footer.
        let caret = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            id,
            host,
            ws,
            editor,
            text: disk.clone(),
            disk,
            conflict: false,
            preview: false,
            dir,
            backlinks,
            follow,
            save: Task::ready(()),
            _subs: [sub, caret],
        }
    }

    pub fn dirty(&self) -> bool {
        self.text != self.disk
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }

    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = false;
        self.editor.update(cx, |e, cx| e.focus(window, cx));
        cx.notify();
    }

    pub fn caret_to_end(&mut self, cx: &mut Context<Self>) {
        let end = self.text.len();
        self.editor
            .update(cx, |e, cx| e.set_selected_range(end..end, cx));
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty() || self.conflict {
            return;
        }
        match api::save(&self.host, &self.ws, &self.id, &self.disk, &self.text) {
            Ok(_) => self.disk = self.text.clone(),
            Err(e) => {
                self.conflict = true;
                report(Err(e), window, cx);
            }
        }
        cx.notify();
    }

    /// The file changed on disk: take it, unless that would lose edits.
    pub fn changed_on_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(now) = api::read(&self.host, &self.ws, &self.id) else {
            return;
        };
        if now == self.disk {
            return;
        }
        if self.dirty() {
            self.conflict = true;
            cx.notify();
            return;
        }
        self.load(now, window, cx);
    }

    /// Some file changed: what links here may have too.
    pub fn refresh_backlinks(&mut self, cx: &mut Context<Self>) {
        self.backlinks = api::backlinks(&self.host, &self.ws, &self.id).unwrap_or_default();
        cx.notify();
    }

    /// Drops your edits for the file as it is now.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = api::read(&self.host, &self.ws, &self.id).unwrap_or_default();
        self.load(now, window, cx);
    }

    /// Writes your edits over the file as it is now.
    pub fn overwrite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disk = api::read(&self.host, &self.ws, &self.id).unwrap_or_default();
        self.conflict = false;
        self.save(window, cx);
    }

    fn load(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.conflict = false;
        self.disk = text.clone();
        self.text = text.clone();
        self.editor
            .update(cx, |e, cx| e.set_value(text, window, cx));
        cx.notify();
    }

    fn schedule_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if !self.dirty() {
            return;
        }
        self.save = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update_in(cx, |this, window, cx| this.save(window, cx));
        });
    }
}

impl Render for Doc {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let root = div()
            .key_context("NoteEditor")
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(window, cx)));
        if self.preview {
            let dir = self.dir.clone();
            let follow = self.follow.clone();
            let markdown = TextView::markdown("note-md", self.text.clone())
                .code_block_actions(|block, _, _| widgets::copy("copy", block.code()))
                .on_link_click(move |url, _, window, cx| open_link(url, &dir, &follow, window, cx));
            let page = div()
                .id("note-preview")
                .size_full()
                .overflow_y_scroll()
                .pt(px(44.))
                .pb(px(32.))
                .flex()
                .justify_center()
                .items_start()
                .child(
                    a.text(div(), &a.base.text_style.prose)
                        .w_full()
                        .max_w(px(measure::of(PROSE, cx)))
                        .px(px(24.))
                        .child(markdown)
                        .when(!self.backlinks.is_empty(), |el| {
                            el.child(self.linked_from(cx))
                        }),
                );
            return root.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(page)
                    .child(measure::edges(PROSE, 0., cx)),
            );
        }
        let at = self.editor.read(cx).cursor_position();
        let words = self.text.split_whitespace().count();
        let editor = &a.base.text_style.editor;
        root.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .pt(px(24.))
                .flex()
                .justify_center()
                .child(measure::edges(SOURCE, 0., cx))
                .child(
                    div()
                        .w_full()
                        .max_w(px(measure::of(SOURCE, cx)))
                        .px(px(24.))
                        .h_full()
                        .child(
                            Editor::new(&self.editor)
                                .h_full()
                                .appearance(false)
                                .bordered(false)
                                .font_family(a.mono.clone())
                                .text_size(px(editor.size))
                                .line_height(px(editor.line_px.unwrap_or(27.))),
                        ),
                ),
        )
        .child(
            a.text(div(), &a.base.text_style.mono_meta)
                .h(px(34.))
                .flex_shrink_0()
                .px(px(18.))
                .flex()
                .items_center()
                .border_t_1()
                .border_color(a.frame.panel.hairline.0)
                .text_color(a.base.text.tertiary.0)
                .child(format!(
                    "Ln {}, Col {} · {words} word{}",
                    at.line + 1,
                    at.character + 1,
                    if words == 1 { "" } else { "s" }
                ))
                .child(div().flex_1())
                .child("markdown"),
        )
    }
}

impl Doc {
    fn linked_from(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let rows = self.backlinks.iter().enumerate().map(|(i, link)| {
            let (icon, title) = match link {
                Backlink::Note { title, .. } => (IconName::FileText, title.clone()),
                Backlink::Unit { title, .. } => (IconName::Inbox, title.clone()),
            };
            let link = link.clone();
            let follow = self.follow.clone();
            div()
                .id(i)
                .py(px(4.))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .text_color(a.base.text.secondary.0)
                .hover(|el| el.text_color(a.base.text.primary.0))
                .on_click(move |_, window, cx| match &link {
                    Backlink::Note { id, .. } => {
                        let _ = follow.try_send(id.clone());
                    }
                    Backlink::Unit { slug, .. } => navigate(unit_route(slug), window, cx),
                })
                .child(Icon::new(icon).size(px(a.base.icon.size)))
                .child(title)
        });
        div()
            .mt(px(40.))
            .pt(px(14.))
            .border_t_1()
            .border_color(a.frame.panel.hairline.0)
            .child(
                a.text(div(), &a.base.text_style.meta)
                    .pb(px(6.))
                    .text_color(a.base.text.tertiary.0)
                    .child("Linked from"),
            )
            .children(rows)
    }
}

/// A link clicked in a note: another note opens in its place, a unit on its
/// page, a web link in the browser, any other file in its own app.
fn open_link(url: &str, dir: &Path, follow: &Sender<String>, window: &mut Window, cx: &mut App) {
    if url.contains("://") || url.starts_with("mailto:") {
        return cx.open_url(url);
    }
    let path = url.split('#').next().unwrap_or_default();
    if path.is_empty() {
        return;
    }
    let target = Path::new(path);
    let stem = target.file_stem().map(|s| s.to_string_lossy().to_string());
    match stem {
        Some(stem) if path.ends_with(".md") => {
            let unit = target
                .parent()
                .filter(|p| p.parent().is_some_and(|p| p.ends_with("units")))
                .and_then(|p| p.file_name());
            match unit {
                Some(slug) if stem == "README" => {
                    navigate(unit_route(&slug.to_string_lossy()), window, cx)
                }
                _ => {
                    let _ = follow.try_send(stem);
                }
            }
        }
        _ => cx.open_url(&format!("file://{}", dir.join(path).display())),
    }
}

impl Drop for Doc {
    /// Leaving the note keeps what you typed in the last moment.
    fn drop(&mut self) {
        if self.dirty() && !self.conflict {
            let _ = api::save(&self.host, &self.ws, &self.id, &self.disk, &self.text);
        }
    }
}
