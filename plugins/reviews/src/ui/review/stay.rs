//! A column that stays in sight while a longer one beside it scrolls.

use gpui::{
    AlignSelf, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, ScrollHandle, Style, Window, point, px, relative,
};

/// Beside a taller column, `child` moves down as `scroll` passes it, as far as
/// the column goes. Above one, it stays where it is.
pub(super) struct Stay {
    pub child: AnyElement,
    pub scroll: ScrollHandle,
}

impl IntoElement for Stay {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Stay {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let child = self.child.request_layout(window, cx);
        let mut style = Style {
            flex_grow: 1.,
            flex_basis: px(280.).into(),
            align_self: Some(AlignSelf::Stretch),
            ..Style::default()
        };
        style.min_size.width = px(260.).into();
        style.max_size.width = relative(1.).into();
        (window.request_layout(style, [child], cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        column: Bounds<Pixels>,
        child: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let room = column.size.height - window.layout_bounds(*child).size.height;
        let passed = self.scroll.bounds().top() + px(8.) - column.top();
        let down = passed.min(room).max(px(0.));
        window.with_element_offset(point(px(0.), down), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
