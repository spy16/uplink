//! Rows grouped under section headers, driven from the keyboard. Only the
//! visible rows render. Selection follows a row's id across updates, so a row
//! that moves keeps its highlight and stays in view.

use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, MouseButton, Pixels, Render, ScrollStrategy,
    SharedString, UniformListScrollHandle, Window, actions, div, prelude::*, px, rgb, uniform_list,
};

use crate::theme;

actions!(list, [SelectNext, SelectPrev, SelectFirst, SelectLast]);

pub trait Row: 'static {
    type Id: Clone + PartialEq + 'static;

    fn id(&self) -> Self::Id;
    fn render(&self, selected: bool, window: &mut Window, cx: &mut App) -> AnyElement;
}

pub struct Section<R> {
    pub title: SharedString,
    /// A dot before the title.
    pub color: Option<u32>,
    pub rows: Vec<R>,
}

pub struct List<R: Row> {
    sections: Vec<Section<R>>,
    /// Display order: each non-empty section's header, then its rows.
    entries: Vec<Entry>,
    selected: Option<R::Id>,
    row_height: Pixels,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
}

impl<R: Row> List<R> {
    pub fn new(row_height: Pixels, cx: &mut Context<Self>) -> Self {
        Self {
            sections: Vec::new(),
            entries: Vec::new(),
            selected: None,
            row_height,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn selected(&self) -> Option<&R::Id> {
        self.selected.as_ref()
    }

    /// Select the row with `id`, now or once it is listed.
    pub fn select_id(&mut self, id: R::Id, cx: &mut Context<Self>) {
        self.selected = Some(id);
        if let Some(ix) = self.selected_entry() {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Replace every row. The selection stays on its id, even while that row
    /// is absent, and the list scrolls only if the row moved.
    pub fn set_sections(&mut self, sections: Vec<Section<R>>, cx: &mut Context<Self>) {
        let before = self.selected_entry();
        self.sections = sections;
        self.entries = self
            .sections
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.rows.is_empty())
            .flat_map(|(s, section)| {
                std::iter::once(Entry::Header(s))
                    .chain((0..section.rows.len()).map(move |r| Entry::Row(s, r)))
            })
            .collect();
        if let Some(ix) = self.selected_entry().filter(|&ix| Some(ix) != before) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn row(&self, entry: &Entry) -> Option<&R> {
        match *entry {
            Entry::Row(s, r) => self.sections.get(s)?.rows.get(r),
            Entry::Header(_) => None,
        }
    }

    fn selected_entry(&self) -> Option<usize> {
        let id = self.selected.as_ref()?;
        self.entries
            .iter()
            .position(|e| self.row(e).is_some_and(|r| &r.id() == id))
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.entries.get(ix).and_then(|e| self.row(e)) {
            self.selected = Some(row.id());
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// Select the first row, or the last.
    fn edge(&mut self, last: bool, cx: &mut Context<Self>) {
        let mut rows =
            (0..self.entries.len()).filter(|&ix| matches!(self.entries[ix], Entry::Row(..)));
        let target = if last { rows.next_back() } else { rows.next() };
        if let Some(ix) = target {
            self.select(ix, cx);
        }
    }

    /// Move `delta` rows, skipping headers; from nothing, start at an end.
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows: Vec<usize> = (0..self.entries.len())
            .filter(|&ix| matches!(self.entries[ix], Entry::Row(..)))
            .collect();
        let Some(&last) = rows.last() else { return };
        let at = self
            .selected_entry()
            .and_then(|ix| rows.iter().position(|&r| r == ix));
        let next = match at {
            Some(at) => rows[(at as isize + delta).clamp(0, rows.len() as isize - 1) as usize],
            None if delta < 0 => last,
            None => rows[0],
        };
        self.select(next, cx);
    }
}

impl<R: Row> Render for List<R> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row_height = self.row_height;
        div()
            .key_context("List")
            .track_focus(&self.focus_handle)
            .size_full()
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.edge(false, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.edge(true, cx)))
            .child(
                uniform_list(
                    "list",
                    self.entries.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                        let selected = this.selected_entry();
                        range
                            .map(|ix| {
                                let entry = div().id(ix).h(row_height).w_full();
                                match this.entries[ix] {
                                    Entry::Header(s) => {
                                        let section = &this.sections[s];
                                        entry
                                            .flex()
                                            .items_end()
                                            .gap_2()
                                            .px_3()
                                            .pb(px(6.))
                                            .text_xs()
                                            .when_some(section.color, |el, c| {
                                                el.child(
                                                    div()
                                                        .size(px(8.))
                                                        .mb(px(3.))
                                                        .rounded_full()
                                                        .bg(rgb(c)),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_color(rgb(theme::TEXT))
                                                    .child(section.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_color(rgb(theme::TEXT_MUTED))
                                                    .child(section.rows.len().to_string()),
                                            )
                                    }
                                    Entry::Row(s, r) => entry
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| this.select(ix, cx)),
                                        )
                                        .child(this.sections[s].rows[r].render(
                                            selected == Some(ix),
                                            window,
                                            cx,
                                        )),
                                }
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            )
    }
}

enum Entry {
    Header(usize),
    Row(usize, usize),
}

impl<R: Row> Focusable for List<R> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// j/k and arrows move, g/G jump; bare letters stay out of text fields.
pub fn bindings() -> Vec<gpui::KeyBinding> {
    use gpui::KeyBinding;
    let keys = Some("List && !Input");
    vec![
        KeyBinding::new("j", SelectNext, keys),
        KeyBinding::new("k", SelectPrev, keys),
        KeyBinding::new("down", SelectNext, keys),
        KeyBinding::new("up", SelectPrev, keys),
        KeyBinding::new("g", SelectFirst, keys),
        KeyBinding::new("shift-g", SelectLast, keys),
    ]
}
