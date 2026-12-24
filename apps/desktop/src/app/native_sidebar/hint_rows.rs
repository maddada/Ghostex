//! Takes a row's hint away when the row leaves the pointer rather than the pointer the row.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, Bounds, Pixels, Window};

type PlacedRow = (String, Bounds<Pixels>);

/// Where the rows that have a hint are this frame, and which one the pointer was on last frame.
///
/// CDXC:Tooltips 2026-12-24 DECISION:
/// User picked "Fix it" for a project's card that now and then stayed after the list jumped, with the pointer on another row by then: "Take the hint away when the list moves, for both layouts?" (Q69).
///
/// CDXC:Tooltips 2026-12-24 WHY:
/// A tooltip is let go when the pointer leaves the place it was shown for (gpui-component `TooltipOverlay::request_hide_for`), which a row that a scroll, a jump, a fold or another list took away never reports. So each frame compares the row that was under the pointer with where that row is now.
#[derive(Clone, Default)]
pub(crate) struct HintRows(Rc<RefCell<Rows>>);

#[derive(Default)]
struct Rows {
    placed: Vec<PlacedRow>,
    pointed: Option<PlacedRow>,
}

impl HintRows {
    /// The rows report themselves again as they are laid out.
    pub(super) fn begin_frame(&self) {
        self.0.borrow_mut().placed.clear();
    }

    /// Called as the row `id` is laid out. The pinned copy of a header has the id of its row.
    pub(super) fn note(&self, id: &str, bounds: Bounds<Pixels>) {
        self.0.borrow_mut().placed.push((id.to_string(), bounds));
    }

    /// Called once every row of the frame is laid out. `list` is what shows of them.
    pub(super) fn settle(&self, list: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let mut rows = self.0.borrow_mut();
        let pointer = window.mouse_position();
        let mut placed = rows.placed.iter().rev();
        let pointed = placed.find(|(_, place)| list.contains(&pointer) && place.contains(&pointer));
        let pointed = pointed.cloned();
        let was = std::mem::replace(&mut rows.pointed, pointed);
        if was.is_some_and(|was| !rows.placed.contains(&was)) {
            // Nothing asks for another frame while this one is drawn.
            window.defer(cx, |window, cx| {
                gpui_component::Root::hide_tooltip(window, cx);
            });
        }
    }
}
