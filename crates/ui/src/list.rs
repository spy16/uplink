//! Rows grouped into section panels, driven from the keyboard. Selection
//! follows a row's id across updates, so a row that moves keeps its highlight
//! and stays in view.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, BoxShadow, Context, Div, FocusHandle, Focusable, Hsla, MouseButton,
    Pixels, Render, ScrollHandle, SharedString, Window, actions, canvas, div, point, prelude::*,
    px,
};

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;

use crate::appearance::{self, Surface};
use crate::widgets;

actions!(
    list,
    [SelectNext, SelectPrev, SelectFirst, SelectLast, ToList]
);

pub trait Row: 'static {
    type Id: Clone + PartialEq + 'static;

    fn id(&self) -> Self::Id;
    /// The row's content; the list draws hover and selection around it.
    fn render(&self, selected: bool, window: &mut Window, cx: &mut App) -> AnyElement;
}

pub struct Section<R> {
    /// Empty for rows under no header.
    pub title: SharedString,
    /// A lane dot before the title; without one the title is a quiet label.
    pub color: Option<Hsla>,
    /// Said at the right of the header.
    pub aside: Option<SharedString>,
    /// Shown as its header alone until the header is clicked open.
    pub foldable: bool,
    pub rows: Vec<R>,
}

pub struct List<R: Row> {
    sections: Vec<Section<R>>,
    selected: Option<R::Id>,
    scroll: ScrollHandle,
    /// Set when the selection must be scrolled into view on the next paint.
    reveal: Rc<Cell<bool>>,
    /// Sections without panels, for a list that sits in a panel of its own.
    plain: bool,
    /// Foldable sections clicked open, by title.
    unfolded: HashSet<SharedString>,
    /// Set by [`Self::select_id`]: the selected row's section opens once the
    /// row is listed.
    open_selected: bool,
    focus_handle: FocusHandle,
}

impl<R: Row> List<R> {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            sections: Vec::new(),
            selected: None,
            scroll: ScrollHandle::new(),
            reveal: Rc::default(),
            plain: false,
            unfolded: HashSet::new(),
            open_selected: false,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn selected(&self) -> Option<&R::Id> {
        self.selected.as_ref()
    }

    pub fn select_first(&mut self, cx: &mut Context<Self>) {
        self.edge(false, cx);
    }

    /// Select the row with `id`, now or once it is listed.
    pub fn select_id(&mut self, id: R::Id, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.open_selected = true;
        self.unfold_selected();
        self.reveal.set(true);
        cx.notify();
    }

    /// Replace every row. The selection stays on its id, even while that row
    /// is absent, and the list scrolls only if the row moved.
    pub fn set_sections(&mut self, sections: Vec<Section<R>>, cx: &mut Context<Self>) {
        let before = self.position();
        self.sections = sections;
        self.unfold_selected();
        if self.position().is_some_and(|at| Some(at) != before) {
            self.reveal.set(true);
        }
        cx.notify();
    }

    /// Every shown row's id, in display order.
    fn ids(&self) -> Vec<R::Id> {
        self.sections
            .iter()
            .filter(|s| !self.folded(s))
            .flat_map(|s| s.rows.iter().map(Row::id))
            .collect()
    }

    fn unfold_selected(&mut self) {
        let Some(id) = self.selected.as_ref().filter(|_| self.open_selected) else {
            return;
        };
        if let Some(s) = self
            .sections
            .iter()
            .find(|s| s.rows.iter().any(|r| &r.id() == id))
        {
            self.unfolded.insert(s.title.clone());
            self.open_selected = false;
        }
    }

    fn folded(&self, section: &Section<R>) -> bool {
        section.foldable && !self.unfolded.contains(&section.title)
    }

    /// Opens the foldable section `title`, or folds it again.
    pub fn toggle_fold(&mut self, title: SharedString, cx: &mut Context<Self>) {
        if !self.unfolded.remove(&title) {
            self.unfolded.insert(title);
        }
        cx.notify();
    }

    fn position(&self) -> Option<usize> {
        let id = self.selected.as_ref()?;
        self.ids().iter().position(|i| i == id)
    }

    fn select(&mut self, id: R::Id, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.reveal.set(true);
        cx.notify();
    }

    /// Select the first row, or the last.
    fn edge(&mut self, last: bool, cx: &mut Context<Self>) {
        let ids = self.ids();
        let target = if last { ids.last() } else { ids.first() };
        if let Some(id) = target.cloned() {
            self.select(id, cx);
        }
    }

    /// Move `delta` rows; from nothing, start at an end.
    pub fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let ids = self.ids();
        if ids.is_empty() {
            return;
        }
        let next = match self.position() {
            Some(at) => (at as isize + delta).clamp(0, ids.len() as isize - 1) as usize,
            None if delta < 0 => ids.len() - 1,
            None => 0,
        };
        self.select(ids[next].clone(), cx);
    }

    fn render_section(
        &self,
        section: &Section<R>,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let a = appearance::get(cx);
        let types = &a.base.text_style;
        let title =
            match section.color {
                Some(color) => {
                    a.text(div(), &types.section)
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().size(px(8.)).rounded_full().bg(color).shadow(vec![
                            BoxShadow {
                                color: color.alpha(0.6),
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(10.),
                                spread_radius: px(0.),
                                inset: false,
                            },
                        ]))
                        .child(section.title.clone())
                }
                None => a
                    .text(div(), &types.label)
                    .text_color(a.base.text.tertiary.0)
                    .child(types.label.case(&section.title)),
            };
        let folded = self.folded(section);
        // Where the header sits, so its first row scrolls into view with it.
        let head_top: Rc<Cell<Option<Pixels>>> = Rc::default();
        let header = div()
            .id(section.title.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .pt(px(11.))
            .pb(px(7.))
            .pl(px(18.))
            .pr(px(16.))
            .when(section.foldable, |el| {
                let title = section.title.clone();
                el.cursor_pointer()
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_fold(title.clone(), cx)),
                    )
                    .child(
                        Icon::new(if folded {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        })
                        .size(px(a.base.icon.size_small))
                        .text_color(a.base.text.tertiary.0),
                    )
            })
            .child(title)
            .child(
                a.text(div(), &types.mono_meta)
                    .text_size(px(11.))
                    .px(px(6.))
                    .rounded(px(7.))
                    .bg(a.base.fill.raised.0)
                    .text_color(a.base.text.secondary.0)
                    .child(section.rows.len().to_string()),
            )
            .child(div().flex_1())
            .when_some(section.aside.clone(), |el, aside| {
                el.child(
                    a.text(div(), &types.meta)
                        .text_color(a.base.text.secondary.0)
                        .child(aside),
                )
            })
            .child({
                let head_top = head_top.clone();
                canvas(
                    move |bounds, _, _| head_top.set(Some(bounds.top())),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0()
            });
        let shown = if folded { &[][..] } else { &section.rows[..] };
        let rows: Vec<Div> = shown
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let id = row.id();
                let selected = self.selected.as_ref() == Some(&id);
                let content = row.render(selected, window, cx);
                let reveal = self.reveal.clone();
                let scroll = self.scroll.clone();
                let head_top = (i == 0).then(|| head_top.clone());
                div()
                    .relative()
                    .border_1()
                    .mx(px(6.))
                    .rounded(px(a.frame.radius.control))
                    .border_color(gpui::transparent_black())
                    .hover(|el| el.bg(a.base.fill.hover.0))
                    .when(selected && focused, |el| {
                        el.bg(a.accent.soft)
                            .border_color(a.accent.line)
                            .shadow(vec![BoxShadow {
                                color: a.accent.glow,
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(0.),
                                spread_radius: px(3.),
                                inset: false,
                            }])
                    })
                    .when(selected && !focused, |el| {
                        el.bg(a.base.selection.inactive_fill.0)
                            .border_color(a.base.selection.inactive_border.0)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.select(id.clone(), cx)),
                    )
                    .child(content)
                    .when(selected, |el| {
                        el.child(
                            canvas(
                                move |bounds, window, _| {
                                    if !reveal.replace(false) {
                                        return;
                                    }
                                    let top = head_top.and_then(|t| t.get());
                                    let bounds = match top {
                                        Some(top) => Bounds::from_corners(
                                            point(bounds.left(), top),
                                            bounds.bottom_right(),
                                        ),
                                        None => bounds,
                                    };
                                    into_view(&scroll, bounds, window);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                    })
            })
            .collect();
        let bare = section.title.is_empty();
        let section = if self.plain {
            div()
        } else {
            widgets::panel(Surface::Card, cx)
        };
        section
            .flex_shrink_0()
            .pb(px(if folded { 4. } else { 6. }))
            .map(|el| match bare {
                true => el.pt(px(6.)),
                false => el.child(header),
            })
            .child(div().flex().flex_col().gap(px(2.)).children(rows))
    }
}

impl<R: Row> Render for List<R> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.contains_focused(window, cx);
        let panels: Vec<Div> = self
            .sections
            .iter()
            .filter(|s| !s.rows.is_empty())
            .map(|s| self.render_section(s, focused, window, cx))
            .collect();
        div()
            .id("list")
            .key_context("List")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.edge(false, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.edge(true, cx)))
            .child(if self.plain {
                div().flex().flex_col().children(panels)
            } else {
                widgets::stack(panels, cx)
            })
    }
}

impl<R: Row> Focusable for List<R> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// j/k and arrows move, g/G jump; bare letters stay out of text fields.
/// In a list's search box, keyed `Search`, the arrows and ⌃N ⌃P move the
/// list and Escape goes back to it; the screen forwards both.
pub fn bindings() -> Vec<gpui::KeyBinding> {
    use gpui::KeyBinding;
    let keys = Some("List && !Input");
    let search = Some("Search > Input");
    vec![
        KeyBinding::new("j", SelectNext, keys),
        KeyBinding::new("k", SelectPrev, keys),
        KeyBinding::new("down", SelectNext, keys),
        KeyBinding::new("up", SelectPrev, keys),
        KeyBinding::new("g", SelectFirst, keys),
        KeyBinding::new("shift-g", SelectLast, keys),
        KeyBinding::new("down", SelectNext, search),
        KeyBinding::new("up", SelectPrev, search),
        KeyBinding::new("ctrl-n", SelectNext, search),
        KeyBinding::new("ctrl-p", SelectPrev, search),
        KeyBinding::new("escape", ToList, search),
    ]
}

/// Scrolls the least that shows `row` whole, with a little room.
fn into_view(scroll: &ScrollHandle, row: gpui::Bounds<gpui::Pixels>, window: &mut Window) {
    const ROOM: f32 = 12.;
    let view = scroll.bounds();
    let mut offset = scroll.offset();
    if row.top() < view.top() {
        offset.y += view.top() - row.top() + px(ROOM);
    } else if row.bottom() > view.bottom() {
        offset.y -= row.bottom() - view.bottom() + px(ROOM);
    } else {
        return;
    }
    offset.y = offset.y.min(px(0.));
    scroll.set_offset(offset);
    window.refresh();
}
