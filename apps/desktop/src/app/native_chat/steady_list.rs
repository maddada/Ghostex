//! A scrolled list that stays where the reader left it when rows come in or go above what is on
//! screen: the scroll moves by as much in the same frame. At its very top a new row is seen coming in.
//!
//! CDXC:Coordinators 2026-12-26 WHY: gpui keeps a list's distance from its top, so a row that joined
//! above pushed everything under the pointer down by one ("the list doesn't jump", W1083). Moving the
//! scroll after the rows are drawn showed the jump for a frame, so the rows' places are read from
//! the layout, before they are drawn.

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, ScrollHandle, SharedString, Window, point, px,
};
use std::cell::RefCell;
use std::rc::Rc;

/// Kept by the view that draws the list.
#[derive(Clone, Default)]
pub(crate) struct SteadyList(Rc<RefCell<Kept>>);

#[derive(Default)]
struct Kept {
    /// The rows of this frame, from the top.
    rows: Vec<(SharedString, LayoutId)>,
    /// The first row on screen in the last frame and its distance from the top of the list.
    first: Option<(SharedString, Pixels)>,
}

impl SteadyList {
    /// A row of the list, by a name that stays the same.
    pub(crate) fn row(&self, name: impl Into<SharedString>, child: AnyElement) -> AnyElement {
        SteadyRow {
            list: self.clone(),
            name: name.into(),
            child,
        }
        .into_any_element()
    }

    /// Everything in the list's scroll. `holds` is false while the list itself is on the move.
    pub(crate) fn content(
        &self,
        scroll: &ScrollHandle,
        holds: bool,
        child: AnyElement,
    ) -> AnyElement {
        SteadyContent {
            list: self.clone(),
            scroll: scroll.clone(),
            holds,
            child,
        }
        .into_any_element()
    }
}

struct SteadyRow {
    list: SteadyList,
    name: SharedString,
    child: AnyElement,
}

struct SteadyContent {
    list: SteadyList,
    scroll: ScrollHandle,
    holds: bool,
    child: AnyElement,
}

impl SteadyContent {
    /// How far the rows on screen would move this frame, taken up by the scroll.
    fn hold(&self, content: Bounds<Pixels>, window: &mut Window) -> Pixels {
        let mut kept = self.list.0.borrow_mut();
        let view = self.scroll.bounds();
        let mut offset = self.scroll.offset();
        let rows = std::mem::take(&mut kept.rows);
        // A row's distance from the top of the list, and its height.
        let mut from_top = |id: LayoutId| {
            let row = window.layout_bounds(id);
            (row.top() - content.top(), row.size.height)
        };
        let mut shift = px(0.0);
        if self.holds
            && offset.y < px(-1.0)
            && let Some((name, before)) = &kept.first
            && let Some((_, id)) = rows.iter().find(|(row, _)| row == name)
        {
            let most = (content.size.height - view.size.height).max(px(0.0));
            let now = from_top(*id).0;
            let held = (offset.y + *before - now).clamp(-most, px(0.0));
            shift = held - offset.y;
            offset.y = held;
        }
        kept.first = rows.into_iter().find_map(|(name, id)| {
            let (top, height) = from_top(id);
            (top + height + offset.y > px(0.0)).then_some((name, top))
        });
        if shift != px(0.0) {
            self.scroll.set_offset(offset);
            window.refresh();
        }
        shift
    }
}

impl IntoElement for SteadyRow {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl IntoElement for SteadyContent {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for SteadyRow {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let id = self.child.request_layout(window, cx);
        (self.list.0.borrow_mut().rows).push((self.name.clone(), id));
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

impl Element for SteadyContent {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.list.0.borrow_mut().rows.clear();
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let shift = self.hold(bounds, window);
        window.with_element_offset(point(px(0.0), shift), |window| {
            self.child.prepaint(window, cx)
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
