mod doc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, SharedString, Task,
    WeakEntity, Window, actions, div, prelude::*, px, rgb,
};
use gpui_kit::component::IconName;
use uplink_ui::list::{List, Row, Section};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, ctx, navigate, prompt, report,
    theme,
};

use crate::api::{self, ID, NoteView};
use doc::{Doc, Save};

actions!(notes, [Edit, Leave, TogglePreview, NewNote, OpenExternal]);

pub struct NotesUi;

/// The notes page, opened on `note` when there is one.
fn route(note: Option<&str>) -> Route {
    Route::new(ID, note.unwrap_or_default().to_string())
}

impl UiPlugin for NotesUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, _: &App) -> Vec<Page> {
        vec![Page {
            route: route(None),
            title: "Notes".into(),
            icon: IconName::BookOpen,
            pinned: false,
        }]
    }

    fn open(&self, route: &Route, window: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        let note = route.path.to_string();
        Some(Box::new(cx.new(|cx| NotesScreen::new(note, window, cx))))
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        vec![
            Command::new("Go to", "Notes", |window, cx| {
                navigate(route(None), window, cx)
            })
            .icon(IconName::BookOpen),
            Command::new("Notes", "New note…", new_note).icon(IconName::Plus),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let list = Some("Notes && !Input");
        vec![
            KeyBinding::new("enter", Edit, list),
            KeyBinding::new("n", NewNote, list),
            KeyBinding::new("o", OpenExternal, list),
            KeyBinding::new("cmd-e", TogglePreview, Some("Notes")),
            KeyBinding::new("cmd-s", Save, Some("NoteEditor")),
            KeyBinding::new("escape", Leave, Some("NoteEditor > Input")),
        ]
    }
}

struct NotesScreen {
    this: WeakEntity<Self>,
    list: Entity<List<Item>>,
    notes: Vec<NoteView>,
    doc: Option<Entity<Doc>>,
    _events: Task<()>,
}

struct Item(NoteView);

impl NotesScreen {
    /// Opens on `note`, in its editor, when it names one.
    fn new(note: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(List::new);
        cx.observe_in(&list, window, |this, _, window, cx| {
            this.show_selected(window, cx)
        })
        .detach();
        let events = ctx::subscribe_in(window, cx, |this, event, window, cx| {
            if ctx::concerns(event, cx) {
                this.reload(window, cx);
            }
        });
        let mut screen = Self {
            this: cx.entity().downgrade(),
            list,
            notes: Vec::new(),
            doc: None,
            _events: events,
        };
        if !note.is_empty() {
            screen.list.update(cx, |l, cx| l.select_id(note, cx));
            cx.defer_in(window, |this: &mut Self, window, cx| {
                if let Some(doc) = &this.doc {
                    doc.update(cx, |d, cx| {
                        d.caret_to_end(cx);
                        d.edit(window, cx);
                    });
                }
            });
        }
        screen.reload(window, cx);
        screen
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = ctx::host(cx);
        self.notes = api::list(&host, &ctx::workspace(cx)).unwrap_or_default();
        let mut sections: Vec<Section<Item>> = Vec::new();
        for note in &self.notes {
            let title: SharedString = if note.folder.is_empty() {
                "notes".into()
            } else {
                note.folder.clone().into()
            };
            match sections.last_mut() {
                Some(s) if s.title == title => s.rows.push(Item(note.clone())),
                _ => sections.push(Section {
                    title,
                    color: None,
                    aside: None,
                    rows: vec![Item(note.clone())],
                }),
            }
        }
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
        if let Some(doc) = &self.doc {
            if self.notes.iter().any(|n| n.id == doc.read(cx).id) {
                doc.update(cx, |d, cx| d.changed_on_disk(window, cx));
            } else {
                self.doc = None;
            }
        }
        self.show_selected(window, cx);
    }

    fn selected(&self, cx: &App) -> Option<NoteView> {
        let id = self.list.read(cx).selected()?;
        self.notes.iter().find(|n| &n.id == id).cloned()
    }

    fn show_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.selected(cx) else {
            return;
        };
        if self.doc.as_ref().is_some_and(|d| d.read(cx).id == note.id) {
            return;
        }
        self.doc = Some(cx.new(|cx| Doc::open(note.id, window, cx)));
        cx.notify();
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(doc) = &self.doc {
            doc.update(cx, |d, cx| d.edit(window, cx));
        }
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(doc) = &self.doc {
            doc.update(cx, |d, cx| d.save(window, cx));
        }
        window.focus(&self.list.read(cx).focus_handle(), cx);
    }

    fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        let editing = doc.read(cx).focus_handle(cx).contains_focused(window, cx);
        doc.update(cx, |d, cx| {
            d.preview = !d.preview;
            cx.notify();
        });
        if editing {
            self.leave(window, cx);
        }
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.selected(cx) else {
            return;
        };
        let this = self.this.clone();
        prompt(
            format!("Delete {}?", note.title),
            "Type delete to confirm",
            move |answer, window, cx| {
                if answer != "delete" {
                    return;
                }
                let Some(this) = this.upgrade() else { return };
                let host = ctx::host(cx);
                if let Err(e) = api::delete(&host, &ctx::workspace(cx), &note.id) {
                    return report(Err(e), window, cx);
                }
                this.update(cx, |this, cx| {
                    let at = this.notes.iter().position(|n| n.id == note.id);
                    this.doc = None;
                    this.reload(window, cx);
                    let next = at.and_then(|i| this.notes.get(i).or(this.notes.last()));
                    if let Some(next) = next.map(|n| n.id.clone()) {
                        this.list.update(cx, |l, cx| l.select_id(next, cx));
                    }
                });
            },
            window,
            cx,
        );
    }

    /// Runs `f` on this screen from the palette.
    fn command(
        &self,
        group: &'static str,
        title: &'static str,
        f: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) -> Command {
        let this = self.this.clone();
        Command::new(group, title, move |window, cx| {
            let _ = this.update(cx, |this, cx| f(this, window, cx));
        })
    }

    /// Runs `f` on the open note from the palette.
    fn doc_command(
        &self,
        title: &'static str,
        f: fn(&mut Doc, &mut Window, &mut Context<Doc>),
    ) -> Option<Command> {
        let doc = self.doc.clone()?;
        Some(
            Command::new("This note", title, move |window, cx| {
                doc.update(cx, |d, cx| f(d, window, cx))
            })
            .icon(IconName::FileText),
        )
    }
}

impl Screen for NotesScreen {
    fn title(&self, _: &App) -> SharedString {
        "Notes".into()
    }

    fn subtitle(&self, cx: &App) -> Vec<Span> {
        let state = self.doc.as_ref().map(|d| d.read(cx)).map(|d| {
            if d.conflict {
                " · changed on disk, ⌘K to resolve"
            } else if d.dirty() {
                " · edited"
            } else {
                " · saved"
            }
        });
        vec![Span::text(format!(
            "{} notes{}",
            self.notes.len(),
            state.unwrap_or_default()
        ))]
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("J K", "Move"),
            Hint::new("↵", "Edit"),
            Hint::new("ESC", "Back to list"),
            Hint::new("⌘E", "Preview"),
            Hint::new("N", "New"),
            Hint::new("O", "Open in app"),
        ]
    }

    fn commands(&self, cx: &App) -> Vec<Command> {
        let conflict = self.doc.as_ref().is_some_and(|d| d.read(cx).conflict);
        let mut out = vec![
            self.command("This note", "Edit", Self::edit).key("↵"),
            self.command("This note", "Preview", Self::toggle_preview)
                .key("⌘E"),
            self.command("This note", "Delete…", Self::delete),
        ];
        out.extend(self.doc_command("Save", Doc::save).map(|c| c.key("⌘S")));
        if conflict {
            out.extend(self.doc_command("Reload from disk, dropping my edits", Doc::reload));
            out.extend(self.doc_command("Keep my version", Doc::overwrite));
        }
        out
    }
}

impl Focusable for NotesScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle()
    }
}

impl Render for NotesScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Notes")
            .size_full()
            .flex()
            .on_action(cx.listener(|this, _: &Edit, window, cx| this.edit(window, cx)))
            .on_action(cx.listener(|this, _: &Leave, window, cx| this.leave(window, cx)))
            .on_action(
                cx.listener(|this, _: &TogglePreview, window, cx| this.toggle_preview(window, cx)),
            )
            .on_action(cx.listener(|_, _: &NewNote, window, cx| new_note(window, cx)))
            .on_action(cx.listener(|this, _: &OpenExternal, _, cx| {
                if let Some(note) = this.selected(cx) {
                    cx.open_url(&format!("file://{}", note.path.display()));
                }
            }))
            .child(
                div()
                    .w(px(320.))
                    .flex_shrink_0()
                    .pt_2()
                    .border_r_1()
                    .border_color(rgb(theme::SEPARATOR))
                    .child(self.list.clone()),
            )
            .child(
                div().flex_1().min_w_0().h_full().child(match &self.doc {
                    Some(doc) => doc.clone().into_any_element(),
                    None => div()
                        .p(px(24.))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(if self.notes.is_empty() {
                            "No notes yet. N makes one."
                        } else {
                            "Select a note."
                        })
                        .into_any_element(),
                }),
            )
    }
}

impl Row for Item {
    type Id = String;

    fn id(&self) -> String {
        self.0.id.clone()
    }

    fn render(&self, selected: bool, _: &mut Window, _: &mut App) -> AnyElement {
        div()
            .size_full()
            .px(px(8.))
            .py(px(2.))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .px(px(10.))
                    .rounded(px(6.))
                    .when(selected, |el| el.bg(rgb(theme::SELECTION)))
                    .text_color(rgb(if selected {
                        theme::TEXT_STRONG
                    } else {
                        theme::TEXT
                    }))
                    .child(div().truncate().child(self.0.title.clone())),
            )
            .into_any_element()
    }
}

fn new_note(window: &mut Window, cx: &mut App) {
    prompt(
        "New note",
        "Its title",
        |title, window, cx| {
            let host = ctx::host(cx);
            match api::create(&host, &ctx::workspace(cx), &title, "") {
                Ok(note) => navigate(route(Some(&note.id)), window, cx),
                Err(e) => report(Err(e), window, cx),
            }
        },
        window,
        cx,
    );
}
