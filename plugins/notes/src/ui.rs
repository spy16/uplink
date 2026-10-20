use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, SharedString, Task,
    Window, actions, div, prelude::*, px, rgb,
};
use gpui_kit::component::IconName;
use gpui_kit::component::text::TextView;
use uplink_ui::list::{List, Row, Section};
use uplink_ui::{
    AnyScreen, Command, Hint, Page, Route, Screen, UiPlugin, ctx, navigate, prompt, report, theme,
};

use crate::api::{self, ID, NoteView};

actions!(notes, [OpenInEditor]);

pub struct NotesUi;

fn route() -> Route {
    Route::new(ID, "list")
}

impl UiPlugin for NotesUi {
    fn id(&self) -> &'static str {
        ID
    }

    fn pages(&self, _: &App) -> Vec<Page> {
        vec![Page {
            route: route(),
            title: "Notes".into(),
            icon: IconName::BookOpen,
            pinned: false,
        }]
    }

    fn open(&self, _: &Route, _: &mut Window, cx: &mut App) -> Option<Box<dyn AnyScreen>> {
        Some(Box::new(cx.new(NotesScreen::new)))
    }

    fn commands(&self, _: &App) -> Vec<Command> {
        vec![
            Command::new("Go to", "Notes", |window, cx| navigate(route(), window, cx)),
            Command::new("Notes", "New note…", |window, cx| {
                prompt(
                    "New note",
                    "Its title",
                    |title, window, cx| {
                        let host = ctx::host(cx);
                        let made = api::create(&host, &ctx::workspace(cx), &title, "");
                        match made {
                            Ok(note) => cx.open_url(&format!("file://{}", note.path.display())),
                            Err(e) => report(Err(e), window, cx),
                        }
                    },
                    window,
                    cx,
                )
            }),
        ]
    }

    fn bindings(&self) -> Vec<KeyBinding> {
        let keys = Some("Notes && !Input");
        vec![
            KeyBinding::new("o", OpenInEditor, keys),
            KeyBinding::new("enter", OpenInEditor, keys),
        ]
    }
}

struct NotesScreen {
    list: Entity<List<Item>>,
    notes: Vec<NoteView>,
    /// The selected note's text, read when the selection changes.
    shown: Option<(String, String)>,
    _events: Task<()>,
}

struct Item(NoteView);

impl NotesScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| List::new(px(44.), cx));
        cx.observe(&list, |this, _, cx| this.show_selected(cx))
            .detach();
        let events = ctx::subscribe(cx, |this, event, cx| {
            if ctx::concerns(event, cx) {
                this.reload(cx);
            }
        });
        let mut screen = Self {
            list,
            notes: Vec::new(),
            shown: None,
            _events: events,
        };
        screen.reload(cx);
        screen
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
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
                    rows: vec![Item(note.clone())],
                }),
            }
        }
        self.list.update(cx, |l, cx| l.set_sections(sections, cx));
        self.shown = None;
        self.show_selected(cx);
    }

    fn selected(&self, cx: &App) -> Option<NoteView> {
        let id = self.list.read(cx).selected()?;
        self.notes.iter().find(|n| &n.id == id).cloned()
    }

    fn show_selected(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.selected(cx) else {
            return;
        };
        if self.shown.as_ref().is_some_and(|(id, _)| *id == note.id) {
            return;
        }
        let host = ctx::host(cx);
        let text = api::read(&host, &ctx::workspace(cx), &note.id).unwrap_or_default();
        self.shown = Some((note.id, text));
        cx.notify();
    }
}

impl Screen for NotesScreen {
    fn title(&self, _: &App) -> SharedString {
        "Notes".into()
    }

    fn subtitle(&self, _: &App) -> Option<SharedString> {
        Some(format!("{} notes · agents keep them", self.notes.len()).into())
    }

    fn hints(&self) -> Vec<Hint> {
        vec![Hint::new("J K", "Move"), Hint::new("O", "Open in editor")]
    }
}

impl Focusable for NotesScreen {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.read(cx).focus_handle()
    }
}

impl Render for NotesScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.shown.as_ref().map(|(_, t)| t.clone());
        div()
            .key_context("Notes")
            .size_full()
            .flex()
            .on_action(cx.listener(|this, _: &OpenInEditor, _, cx| {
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
                div()
                    .id("note")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .p(px(24.))
                    .child(match text {
                        Some(t) => TextView::markdown("note-md", t).into_any_element(),
                        None => div()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(if self.notes.is_empty() {
                                "No notes yet. Agents add them with `uplink note new`."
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
