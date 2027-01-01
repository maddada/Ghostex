//! The rows and the chat box's stack laid over them, laid out in one frame.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Style, Window, px, relative, size,
};

use super::low_pane::StackRoom;

/// Makes one part of the stage, as often as it is laid out.
pub(super) type StagePart = Box<dyn Fn() -> AnyElement>;

/// CDXC:SessionChat 2026-12-28 WHY:
/// User: "when I click here in the sidebar to switch between different ones here, the session here like moves around and doesn't appear smooth". The rows end where the stack (the Inbox and the chat box) begins, and they took that place from the frame before. A chat whose Inbox had grown or shrunk while it was off screen therefore came back with its last lines behind the Inbox, or with a gap over it, and jumped a frame later. The stack is measured by laying it out, and it must lie over the rows, so both are laid out for the height it had, and once more in the same frame when it turned out another one. That second time replaces the frame that used to follow, and a frame that leaves the stack's height alone has none.
pub(super) struct TranscriptStage {
    /// The rows, which end this far above the stage's bottom.
    pub(super) rows: Box<dyn Fn(f32) -> AnyElement>,
    /// The stack. Laying it out writes `stack_height`.
    pub(super) stack: StagePart,
    pub(super) stack_height: Rc<Cell<f32>>,
    /// The height the rows were laid out for last.
    pub(super) rows_end: Rc<Cell<f32>>,
    /// Laying the stack out also says whether the box goes without its row of pills.
    pub(super) stack_room: StackRoom,
    /// Moves the rows where they have to be for what this frame shows; says whether it did.
    pub(super) place_rows: Box<dyn Fn() -> bool>,
}

type Parts = [AnyElement; 2];

impl TranscriptStage {
    /// Both parts for the height the stack has as far as is known. They fill the stage.
    fn parts(&self) -> Parts {
        self.rows_end.set(self.stack_height.get());
        [(self.rows)(self.rows_end.get()), (self.stack)()]
    }

    /// Places `parts`, unless that shows that they were laid out for something else.
    fn place(
        &self,
        mut parts: Parts,
        window: &mut Window,
        cx: &mut App,
        mut place: impl FnMut(&mut AnyElement, &mut Window, &mut App),
    ) -> Option<Parts> {
        let without_pills = self.stack_room.without_pills();
        let placed = window.transact(|window| {
            for part in &mut parts {
                place(part, window, cx);
            }
            let holds = (self.stack_height.get() - self.rows_end.get()).abs() < 0.5
                && self.stack_room.without_pills() == without_pills
                && !(self.place_rows)();
            if holds { Ok(()) } else { Err(()) }
        });
        placed.ok().map(|()| parts)
    }
}

/// Lays `part` out on its own, over the whole stage.
fn place_again(part: &mut AnyElement, stage: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let room = size(
        AvailableSpace::Definite(stage.size.width),
        AvailableSpace::Definite(stage.size.height),
    );
    part.layout_as_root(room, window, cx);
    part.prepaint_at(stage.origin, window, cx);
}

impl IntoElement for TranscriptStage {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TranscriptStage {
    /// The parts, until they are placed.
    type RequestLayoutState = Option<Parts>;
    type PrepaintState = Parts;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Option<Parts>) {
        let mut style = Style {
            flex_grow: 1.0,
            flex_shrink: 1.0,
            flex_basis: relative(0.0).into(),
            ..Style::default()
        };
        style.size.width = relative(1.0).into();
        style.min_size = size(px(0.0).into(), px(0.0).into());
        // In the chat's own layout, so that a part that changes alone is drawn alone.
        let mut parts = self.parts();
        let layouts = parts.each_mut().map(|part| part.request_layout(window, cx));
        (window.request_layout(style, layouts, cx), Some(parts))
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        parts: &mut Option<Parts>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let first = parts.take().unwrap_or_else(|| self.parts());
        if let Some(parts) = self.place(first, window, cx, |part, window, cx| {
            part.prepaint(window, cx);
        }) {
            return parts;
        }
        // Once more for the stack's height, and once more for the rows' place in what is left.
        if let Some(parts) = self.place(self.parts(), window, cx, |part, window, cx| {
            place_again(part, bounds, window, cx)
        }) {
            return parts;
        }
        let mut parts = self.parts();
        for part in &mut parts {
            place_again(part, bounds, window, cx);
        }
        parts
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Option<Parts>,
        parts: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for part in parts {
            part.paint(window, cx);
        }
    }
}
