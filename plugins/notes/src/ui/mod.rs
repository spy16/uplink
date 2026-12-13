mod doc;

use async_channel::Sender;
use gpui::{
    AnyElement, App, BoxShadow, Context, Entity, FocusHandle, Focusable, FontWeight, KeyBinding,
    SharedString, Subscription, Task, WeakEntity, Window, actions, div, point, prelude::*, px,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, IconName};
use uplink_ui::appearance::{self, Surface};
use uplink_ui::list::{List, Row, Section, SelectNext, SelectPrev, ToList};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, Span, UiPlugin, ctx, navigate, prompt, report,
    widgets,
};

use crate::api::{self, ID, NoteView};
use doc::{Doc, Save};

actions!(
    notes,
    [
        Edit,
        Leave,
        TogglePreview,
        NewNote,
        OpenExternal,
        FocusFilter,
        ClearFilter
    ]
);

const LIST_WIDTH: f32 = 276.;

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
            icon: gpui_kit::assets::IconName::BookOpen,
            pinned: false,
            badge: None,
            live: None,
            alert: false,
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

    fn search(&self, prefix: char, cx: &App) -> Vec<Command> {
        if prefix != '?' {
            return Vec::new();
        }
        let notes = api::list(&ctx::host(cx), &ctx::workspace(cx)).unwrap_or_default();
        notes
            .into_iter()
            .map(|n| {
                let id = n.id.clone();
                Command::new("Note", n.title, move |window, cx| {
                    navigate(route(Some(&id)), window, cx)
                })
                .icon(IconName::BookOpen)
                .aside(n.folder)
            })
            .collect()
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let list = Some("Notes && !Input");
        vec![
            KeyBinding::new("cmd-n", NewNote, Some("Notes")),
            KeyBinding::new("cmd-f", FocusFilter, Some("Notes")),
            KeyBinding::new("enter", Edit, list),
            KeyBinding::new("o", OpenExternal, list),
            KeyBinding::new("/", FocusFilter, list),
            KeyBinding::new("escape", ClearFilter, list),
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
    filter: Entity<InputState>,
    /// Links followed in the open note, to open here.
    follow: Sender<String>,
    _events: Task<()>,
    _follow: Task<()>,
    _filter: Subscription,
}

/// A note in the list, with its folder said when the list is not the tree.
struct Item(NoteView, bool);

impl NotesScreen {
    /// Opens on `note`, in its editor, when it names one.
    fn new(note: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| List::new(cx).plain());
        cx.observe_in(&list, window, |this, _, window, cx| {
            this.show_selected(window, cx)
        })
        .detach();
        let events = ctx::subscribe_in(window, cx, |this, event, window, cx| {
            if ctx::from_plugin(event, ID, cx) {
                this.reload(window, cx);
            }
        });
        let filter = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter by title, folder or text   ⌘F")
        });
        let filter_sub = cx.subscribe_in(
            &filter,
            window,
            |this: &mut Self, _, event, window, cx| match event {
                InputEvent::Change => {
                    this.relist(cx);
                    this.list.update(cx, |l, cx| l.select_first(cx));
                }
                InputEvent::PressEnter { .. } => this.edit(window, cx),
                _ => {}
            },
        );
        let (follow, links) = async_channel::unbounded::<String>();
        let follow_task = cx.spawn_in(window, async move |this, cx| {
            while let Ok(id) = links.recv().await {
                let open = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.list.update(cx, |l, cx| l.select_id(id, cx))
                };
                if this.update_in(cx, open).is_err() {
                    return;
                }
            }
        });
        let mut screen = Self {
            this: cx.entity().downgrade(),
            list,
            notes: Vec::new(),
            doc: None,
            filter,
            follow,
            _events: events,
            _follow: follow_task,
            _filter: filter_sub,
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
        self.relist(cx);
        if let Some(doc) = &self.doc {
            if self.notes.iter().any(|n| n.id == doc.read(cx).id) {
                doc.update(cx, |d, cx| {
                    d.changed_on_disk(window, cx);
                    d.refresh_backlinks(cx);
                });
            } else {
                self.doc = None;
            }
        }
        self.show_selected(window, cx);
    }

    /// The tree, or what the filter matches.
    fn relist(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value().to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        let sections = if terms.is_empty() {
            tree(&self.notes)
        } else {
            matches(&self.notes, &terms)
        };
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
    }

    /// Clears the filter; with none, lets Escape go on.
    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.read(cx).value().is_empty() {
            cx.propagate();
            return;
        }
        self.filter.update(cx, |f, cx| f.set_value("", window, cx));
        self.relist(cx);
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
        let preview = self.doc.as_ref().is_some_and(|d| d.read(cx).preview);
        let dir = note.path.parent().map(Into::into).unwrap_or_default();
        let follow = self.follow.clone();
        self.doc = Some(cx.new(|cx| {
            let mut doc = Doc::open(note.id, dir, follow, window, cx);
            doc.preview = preview;
            doc
        }));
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

    fn subtitle(&self, _: &App) -> Vec<Span> {
        let n = self.notes.len();
        vec![Span::text(format!(
            "{n} note{}",
            if n == 1 { "" } else { "s" }
        ))]
    }

    fn hints(&self) -> Vec<Hint> {
        vec![
            Hint::new("J K", "Move"),
            Hint::new("⌘F", "Filter"),
            Hint::new("↵", "Edit"),
            Hint::new("ESC", "Back to list"),
            Hint::new("⌘E", "Preview"),
            Hint::new("⌘N", "New"),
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let a = appearance::get(cx);
        let hairline = a.frame.panel.hairline.0;
        let editing = self.doc.as_ref().is_some_and(|d| {
            !d.read(cx).preview && d.read(cx).focus_handle(cx).contains_focused(window, cx)
        });
        let document = match (&self.doc, self.selected(cx)) {
            (Some(doc), Some(note)) => {
                let d = doc.read(cx);
                let state = if d.conflict {
                    div()
                        .text_color(a.base.status.warn.color.0)
                        .child("changed on disk · ⌘K")
                } else if editing {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().size(px(6.)).rounded_full().bg(a.accent.accent))
                        .child("editing")
                } else if d.dirty() {
                    div().child("unsaved")
                } else {
                    div().child("✓ saved")
                };
                let preview = d.preview;
                let segment = |label: &'static str, on: bool, cx: &mut Context<Self>| {
                    div()
                        .id(label)
                        .h(px(24.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(a.frame.radius.chip))
                        .cursor_pointer()
                        .when(on, |el| {
                            el.bg(a.base.fill.raised.0)
                                .text_color(a.base.text.primary.0)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.doc.as_ref().is_some_and(|d| d.read(cx).preview)
                                != (label == "Preview")
                            {
                                this.toggle_preview(window, cx);
                            }
                        }))
                        .child(label)
                };
                let bar = div()
                    .h(px(48.))
                    .flex_shrink_0()
                    .px(px(18.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(hairline)
                    .child(
                        a.text(div(), &a.base.text_style.meta)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(a.base.text.tertiary.0)
                            .child("notes / ")
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(a.base.text.primary.0)
                                    .child(note.title.clone()),
                            )
                            .flex()
                            .gap(px(4.)),
                    )
                    .child(
                        a.text(state, &a.base.text_style.meta)
                            .text_color(a.base.text.secondary.0),
                    )
                    .child(
                        a.text(div(), &a.base.text_style.meta)
                            .p(px(3.))
                            .flex()
                            .rounded(px(a.frame.radius.button))
                            .bg(a.base.surface.well.alpha(0.5))
                            .text_color(a.base.text.secondary.0)
                            .child(segment("Preview", preview, cx))
                            .child(segment("Markdown", !preview, cx)),
                    )
                    .child(widgets::keycap("⌘E", cx));
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(bar)
                    .child(div().flex_1().min_h_0().child(doc.clone()))
                    .into_any_element()
            }
            _ => div()
                .p(px(24.))
                .text_color(a.base.text.secondary.0)
                .child(if self.notes.is_empty() {
                    "No notes yet. ⌘N makes one."
                } else {
                    "Select a note."
                })
                .into_any_element(),
        };
        div()
            .key_context("Notes")
            .size_full()
            .flex()
            .gap(px(a.frame.layout.panel_gap))
            .on_action(cx.listener(|this, _: &Edit, window, cx| this.edit(window, cx)))
            .on_action(cx.listener(|this, _: &Leave, window, cx| this.leave(window, cx)))
            .on_action(
                cx.listener(|this, _: &TogglePreview, window, cx| this.toggle_preview(window, cx)),
            )
            .on_action(cx.listener(|_, _: &NewNote, window, cx| new_note(window, cx)))
            .on_action(cx.listener(|this, _: &FocusFilter, window, cx| {
                this.filter.update(cx, |f, cx| f.focus(window, cx))
            }))
            .on_action(
                cx.listener(|this, _: &ClearFilter, window, cx| this.clear_filter(window, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                this.list.update(cx, |l, cx| l.step(1, cx))
            }))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.list.update(cx, |l, cx| l.step(-1, cx))
            }))
            .on_action(cx.listener(|this, _: &ToList, window, cx| {
                window.focus(&this.list.read(cx).focus_handle(), cx)
            }))
            .on_action(cx.listener(|this, _: &OpenExternal, _, cx| {
                if let Some(note) = this.selected(cx) {
                    cx.open_url(&format!("file://{}", note.path.display()));
                }
            }))
            .child(
                widgets::panel(Surface::Card, cx)
                    .w(px(LIST_WIDTH))
                    .flex_shrink_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div().key_context("Search").p(px(8.)).child(
                            div()
                                .h(px(30.))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .rounded(px(a.frame.radius.chip))
                                .bg(a.base.surface.well.alpha(0.5))
                                .child(Input::new(&self.filter).appearance(false)),
                        ),
                    )
                    .child(div().flex_1().min_h_0().child(self.list.clone())),
            )
            .child(
                widgets::panel(Surface::Reading, cx)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .when(a.hairline(), |el| el.border_l_1().border_color(hairline))
                    .when(editing, |el| {
                        el.border_1()
                            .border_color(a.accent.line)
                            .shadow(vec![BoxShadow {
                                color: a.accent.glow,
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(0.),
                                spread_radius: px(3.),
                                inset: false,
                            }])
                    })
                    .child(document),
            )
    }
}

impl Row for Item {
    type Id = String;

    fn id(&self) -> String {
        self.0.id.clone()
    }

    fn render(&self, selected: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        let a = appearance::get(cx);
        let note = &self.0;
        div()
            .px(px(12.))
            .py(px(a.base.rows.note_item.padding))
            .flex()
            .gap(px(10.))
            .child(
                Icon::new(IconName::FileText)
                    .size(px(a.base.icon.size))
                    .text_color(if selected {
                        a.accent.accent
                    } else {
                        a.base.text.secondary.0
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(note.title.clone()),
                    )
                    .when(self.1 && !note.folder.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(12.))
                                .text_color(a.base.text.secondary.0)
                                .truncate()
                                .child(note.folder.clone()),
                        )
                    }),
            )
            .into_any_element()
    }
}

/// Notes at the top of `notes/` first, then a folded section per folder.
/// `notes` comes sorted by folder.
fn tree(notes: &[NoteView]) -> Vec<Section<Item>> {
    let mut sections: Vec<Section<Item>> = Vec::new();
    for n in notes {
        let title = if n.folder.is_empty() {
            "Notes"
        } else {
            &n.folder
        };
        match sections.last_mut() {
            Some(s) if s.title == title => s.rows.push(Item(n.clone(), false)),
            _ => sections.push(Section {
                title: title.to_string().into(),
                color: None,
                aside: None,
                foldable: !n.folder.is_empty(),
                rows: vec![Item(n.clone(), false)],
            }),
        }
    }
    sections
}

/// Notes holding every term: those that name it in title or folder first,
/// then those that only mention it.
fn matches(notes: &[NoteView], terms: &[&str]) -> Vec<Section<Item>> {
    let has = |hay: String| {
        let hay = hay.to_lowercase();
        terms.iter().all(|t| hay.contains(t))
    };
    let (named, mentioned): (Vec<&NoteView>, Vec<&NoteView>) = notes
        .iter()
        .filter(|n| has(format!("{} {} {}", n.title, n.folder, n.text)))
        .partition(|n| has(format!("{} {}", n.title, n.folder)));
    vec![Section {
        title: "Matches".into(),
        color: None,
        aside: None,
        foldable: false,
        rows: named
            .into_iter()
            .chain(mentioned)
            .map(|n| Item(n.clone(), true))
            .collect(),
    }]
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
