//! The Session Tags moves: the handle panel's Move Up, Move Down and Move to top, and a dropped
//! drag. Each gives the list it leads to, or `None` when it would move nothing.
use super::{TagListItem, listed_place};

/// The list after the listed row at `from` moves to `to`: the rows not listed (the status entries
/// while grouping is off) keep their places and the listed ones change places among the rest.
fn move_listed(
    items: &[TagListItem],
    listed: &[usize],
    from: usize,
    to: usize,
) -> Vec<TagListItem> {
    let moved: Vec<TagListItem> = listed.iter().map(|index| items[*index].clone()).collect();
    let moved = super::reorder::move_index(&moved, from, to);
    let mut next = items.to_vec();
    for (slot, item) in listed.iter().zip(moved) {
        next[*slot] = item;
    }
    next
}

/// A button of the handle panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HandleMove {
    Up,
    Down,
    Top,
}

impl HandleMove {
    /// The listed place an entry at `place` of `len` listed rows moves to.
    fn target(self, place: usize, len: usize) -> usize {
        match self {
            Self::Up => place.saturating_sub(1),
            Self::Down => (place + 1).min(len.saturating_sub(1)),
            Self::Top => 0,
        }
    }
}

/// The list after the handle panel's `action` on the entry `id`, wherever that entry stands now;
/// `None` when it is no longer listed or the move would leave it where it is.
pub(super) fn handle_menu_move(
    items: &[TagListItem],
    listed: &[usize],
    id: &str,
    action: HandleMove,
) -> Option<Vec<TagListItem>> {
    let place = listed_place(items, listed, id)?;
    let to = action.target(place, listed.len());
    (to != place).then(|| move_listed(items, listed, place, to))
}

/// The list after the listed row at `from` is dragged to the live place `to`; `None` when it is
/// dropped where it was.
pub(super) fn dropped(
    items: &[TagListItem],
    listed: &[usize],
    from: usize,
    to: usize,
) -> Option<Vec<TagListItem>> {
    (from != to).then(|| move_listed(items, listed, from, to))
}
