//! Takes a row's hint away when the row leaves the pointer rather than the pointer the row.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, Bounds, Pixels, Window};

type PlacedRow = (String, Bounds<Pixels>);

/// Where the rows that have a hint are this frame, and where they were the last time the sidebar was drawn.
///
/// CDXC:Tooltips 2026-12-24 DECISION:
/// User picked "Fix it" for a project's card that now and then stayed after the list jumped, with the pointer on another row by then: "Take the hint away when the list moves, for both layouts?" (Q69).
///
/// CDXC:Tooltips 2026-12-24 WHY:
/// A tooltip is let go when the pointer leaves the place it was shown for (gpui-component `TooltipOverlay::request_hide_for`), which a row that a scroll, a jump, a fold or another list took away never reports. So each frame compares where the row under the pointer was with where that row is now.
///
/// CDXC:Tooltips 2026-12-28 WHY:
/// The pointer is read after the frame, never while the sidebar is laid out: the engine draws a view that read the pointer again at every pointer move (`read_pointer` in zed's `fast/dependencies.rs`), so the whole sidebar was rebuilt while the pointer moved anywhere in the window.
#[derive(Clone, Default)]
pub(crate) struct HintRows(Rc<RefCell<Rows>>);

#[derive(Default)]
struct Rows {
    placed: Vec<PlacedRow>,
    before: Vec<PlacedRow>,
}

impl HintRows {
    /// The rows report themselves again as they are laid out.
    pub(super) fn begin_frame(&self) {
        let mut rows = self.0.borrow_mut();
        let rows = &mut *rows;
        std::mem::swap(&mut rows.placed, &mut rows.before);
        rows.placed.clear();
    }

    /// Called as the row `id` is laid out. The pinned copy of a header has the id of its row.
    pub(super) fn note(&self, id: &str, bounds: Bounds<Pixels>) {
        self.0.borrow_mut().placed.push((id.to_string(), bounds));
    }

    /// Called once every row of the frame is laid out. `list` is what shows of them.
    pub(super) fn settle(&self, list: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        {
            let rows = self.0.borrow();
            if rows.before.is_empty() || rows.before == rows.placed {
                return;
            }
        }
        let rows = self.clone();
        window.defer(cx, move |window, cx| {
            if rows.moved_from(window.mouse_position(), list) {
                gpui_component::Root::hide_tooltip(window, cx);
            }
        });
    }

    /// Whether the row that was at `pointer` is no longer there.
    fn moved_from(&self, pointer: gpui::Point<Pixels>, list: Bounds<Pixels>) -> bool {
        let rows = self.0.borrow();
        let mut before = rows.before.iter().rev();
        list.contains(&pointer)
            && before
                .find(|(_, place)| place.contains(&pointer))
                .is_some_and(|was| !rows.placed.contains(was))
    }
}
