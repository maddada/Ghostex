//! The Session Tags moves: the handle panel's Move Up, Move Down and Move to top, and a dropped
//! drag. Each gives the list it leads to, or `None` when it would move nothing.
//!
//! CDXC:Sidebar 2026-12-03 WHY: a move used to reorder only the rows the page shows, among their own places, so while Group sessions by tags was off the rows between the old and the new place slid past the hidden status entries and changed the order of the groups the user had set. At the maintainer's request the computer now moves an entry the way the phone does: it is taken out and put back next to one row, and every other entry keeps its order. A drag still lands where the live order shows it, next to the row it passed last, so Move Up, Move Down and Move to top give the same list as the same drag.
//! SEE-ALSO: apps/mobile/app/src/contract/sessionTagList.ts (`movedEntries`).
use super::{TagListItem, listed_place};

/// A button of the handle panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HandleMove {
    Up,
    Down,
    Top,
}

/// The side of its anchor row a moved entry is put back on.
#[derive(Clone, Copy)]
enum Side {
    Before,
    After,
}

/// `items` with the entry at `from` taken out and put back right before or right after the entry
/// at `anchor`; every other entry keeps its order. `None` when it would stay where it is.
fn moved_next_to(
    items: &[TagListItem],
    from: usize,
    anchor: usize,
    side: Side,
) -> Option<Vec<TagListItem>> {
    if from == anchor {
        return None;
    }
    // Where the anchor stands once the entry is out of the list.
    let anchor = if anchor > from { anchor - 1 } else { anchor };
    let to = match side {
        Side::Before => anchor,
        Side::After => anchor + 1,
    };
    (to != from).then(|| super::reorder::move_index(items, from, to))
}

/// The list after the handle panel's `action` on the entry `id`, wherever that entry stands now:
/// Move Up puts it right before the row above, Move Down right after the row below, Move to top
/// right before the first row. `None` when it is no longer listed or would stay where it is.
pub(super) fn handle_menu_move(
    items: &[TagListItem],
    listed: &[usize],
    id: &str,
    action: HandleMove,
) -> Option<Vec<TagListItem>> {
    let place = listed_place(items, listed, id)?;
    let (anchor, side) = match action {
        HandleMove::Up => (*listed.get(place.checked_sub(1)?)?, Side::Before),
        HandleMove::Down => (*listed.get(place + 1)?, Side::After),
        HandleMove::Top => (*listed.first()?, Side::Before),
    };
    moved_next_to(items, listed[place], anchor, side)
}

/// The list after the listed row at `from` is dragged to the live place `to`: it lands next to the
/// row it passed last (`listed[to]`), right before it when dragged up and right after it when
/// dragged down. `None` when it is dropped where it was.
pub(super) fn dropped(
    items: &[TagListItem],
    listed: &[usize],
    from: usize,
    to: usize,
) -> Option<Vec<TagListItem>> {
    let side = if to > from { Side::After } else { Side::Before };
    moved_next_to(items, *listed.get(from)?, *listed.get(to)?, side)
}
