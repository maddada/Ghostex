//! An island's bar while the lanes zoom: a picture of it, tabs and all, that shrinks with the
//! island. Elements have no scale, and a row of tabs laid out smaller on every frame would jump
//! about. Further out, where nobody could read it, `small_bar` fades in instead.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ghostex_islands_core::TileId;
use gpui::{AnyElement, Bounds, IntoElement as _, PaintedGroup, Pixels, Size, Styled as _, canvas};

use super::bar::BarLook;
use super::picture::paint_shrunk;

/// The pictures' textures are told apart by number, and the chats use theirs.
const FIRST_ID: u64 = 1 << 62;
/// More than show at rest, so none is missing as zooming begins. Zooming in may want many at once.
const PER_FRAME: usize = 6;

struct Kept {
    look: BarLook,
    size: Size<Pixels>,
    /// Empty until the frame it is recorded in has.
    group: Rc<RefCell<Option<PaintedGroup>>>,
}

#[derive(Default)]
pub(super) struct BarPictures {
    kept: HashMap<TileId, Kept>,
    recorded: usize,
}

impl BarPictures {
    pub(super) fn begin(&mut self) {
        self.recorded = 0;
    }

    /// Everything rests at its full size again.
    pub(super) fn drop_all(&mut self) {
        self.kept.clear();
    }

    /// The bar of `id` at `scale`, from the top left corner of the space it is given. `None` when it
    /// has to wait for its picture. `bar` makes the bar at its full `size`.
    pub(super) fn draw(
        &mut self,
        id: TileId,
        look: BarLook,
        size: Size<Pixels>,
        scale: f32,
        bar: impl FnOnce() -> AnyElement,
    ) -> Option<AnyElement> {
        let same = |kept: &Kept| kept.look == look && kept.size == size;
        let mut record = None;
        if !self.kept.get(&id).is_some_and(same) {
            if self.recorded == PER_FRAME {
                return None;
            }
            self.recorded += 1;
            record = Some(bar());
            let group = Rc::default();
            self.kept.insert(id, Kept { look, size, group });
        }
        let group = self.kept[&id].group.clone();
        let recorded = group.clone();
        let picture = canvas(
            move |bounds, window, cx| {
                if let Some(bar) = record {
                    let whole = Bounds::new(bounds.origin, size);
                    let group = window.record_element(FIRST_ID + id.0, whole, bar, cx);
                    *recorded.borrow_mut() = Some(group);
                }
            },
            move |bounds, (), window, _| {
                if let Some(group) = group.borrow().as_ref() {
                    paint_shrunk(group, bounds.origin, scale, window);
                }
            },
        );
        Some(picture.size_full().into_any_element())
    }
}
