//! One open note: its Markdown in an editor, saved a moment after you stop
//! typing, or rendered.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, SharedString, Subscription, Task, Window,
    actions, div, prelude::*, px,
};
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::text::TextView;
use uplink_api::Host;
use uplink_ui::{ctx, report};

use crate::api;

const SAVE_AFTER: Duration = Duration::from_millis(600);
const MEASURE: f32 = 780.;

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
    save: Task<()>,
    _sub: Subscription,
}

impl Doc {
    pub fn open(id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host = ctx::host(cx);
        let ws = ctx::workspace(cx);
        let disk = api::read(&host, &ws, &id).unwrap_or_default();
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
        Self {
            id,
            host,
            ws,
            editor,
            text: disk.clone(),
            disk,
            conflict: false,
            preview: false,
            save: Task::ready(()),
            _sub: sub,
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
        let body = if self.preview {
            div()
                .id("note-preview")
                .size_full()
                .overflow_y_scroll()
                .child(TextView::markdown("note-md", self.text.clone()))
                .into_any_element()
        } else {
            Editor::new(&self.editor)
                .h_full()
                .appearance(false)
                .bordered(false)
                .into_any_element()
        };
        div()
            .key_context("NoteEditor")
            .size_full()
            .flex()
            .justify_center()
            .px(px(24.))
            .pt(px(16.))
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(window, cx)))
            .child(div().w_full().max_w(px(MEASURE)).h_full().child(body))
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
