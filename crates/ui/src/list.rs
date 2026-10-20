//! Rows grouped under section headers, driven from the keyboard. Only the
//! visible rows render. Selection follows a row's id across updates, so a row
//! that moves keeps its highlight and stays in view.

use gpui::{
    AnyElement, App, Context, FocusHandle, MouseButton, Pixels, Render, ScrollStrategy,
    SharedString, UniformListScrollHandle, Window, actions, div, prelude::*, uniform_list,
};

actions!(list, [SelectNext, SelectPrev, SelectFirst, SelectLast]);

pub trait Row: 'static {
    type Id: Clone + PartialEq + 'static;

    fn id(&self) -> Self::Id;
    fn render(&self, selected: bool, window: &mut Window, cx: &mut App) -> AnyElement;
}

pub struct Section<R> {
    pub title: SharedString,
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
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.step(isize::MIN / 2, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.step(isize::MAX / 2, cx)))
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
                                    Entry::Header(s) => entry
                                        .flex()
                                        .items_end()
                                        .px_2()
                                        .pb_1()
                                        .text_xs()
                                        .opacity(0.6)
                                        .child(format!(
                                            "{} · {}",
                                            this.sections[s].title,
                                            this.sections[s].rows.len()
                                        )),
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

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, px};

    use super::*;

    struct Item(u32);

    impl Row for Item {
        type Id = u32;

        fn id(&self) -> u32 {
            self.0
        }

        fn render(&self, _: bool, _: &mut Window, _: &mut App) -> AnyElement {
            div().into_any_element()
        }
    }

    fn sections(lanes: &[&[u32]]) -> Vec<Section<Item>> {
        lanes
            .iter()
            .map(|ids| Section {
                title: "lane".into(),
                rows: ids.iter().map(|&id| Item(id)).collect(),
            })
            .collect()
    }

    #[gpui::test]
    fn steps_skip_headers_and_empty_sections(cx: &mut TestAppContext) {
        let list = cx.new(|cx| List::new(px(20.), cx));
        list.update(cx, |list, cx| {
            list.set_sections(sections(&[&[1, 2], &[], &[3]]), cx);
            list.step(1, cx);
            assert_eq!(list.selected(), Some(&1));
            list.step(1, cx);
            list.step(1, cx);
            assert_eq!(list.selected(), Some(&3));
            list.step(1, cx);
            assert_eq!(list.selected(), Some(&3));
            list.step(isize::MIN / 2, cx);
            assert_eq!(list.selected(), Some(&1));
        });
    }

    #[gpui::test]
    fn selection_follows_the_id_and_survives_absence(cx: &mut TestAppContext) {
        let list = cx.new(|cx| List::new(px(20.), cx));
        list.update(cx, |list, cx| {
            list.set_sections(sections(&[&[1, 2, 3]]), cx);
            list.step(1, cx);
            list.step(1, cx);
            assert_eq!(list.selected(), Some(&2));

            list.set_sections(sections(&[&[3], &[2, 1]]), cx);
            assert_eq!(list.selected(), Some(&2));
            list.step(1, cx);
            assert_eq!(list.selected(), Some(&1));

            list.set_sections(sections(&[&[3]]), cx);
            assert_eq!(list.selected(), Some(&1));
            list.set_sections(sections(&[&[3, 1]]), cx);
            list.step(-1, cx);
            assert_eq!(list.selected(), Some(&3));
        });
    }
}
