//! The board's sizes: its columns, cards and chips, worked out before drawing.

use super::*;

/// The panel's width (unscaled): over the chat, and docked until its edge is dragged (width.rs).
pub(crate) const BOARD_WIDTH: f32 = 380.0;
/// The pill's menu-toggle key and its pill-menu id (chat_pills.rs).
pub(in crate::app::native_chat) const BOARD_TRIGGER: &str = "chat-pill-board";
pub(in crate::app::native_chat) const BOARD_MENU: &str =
    ghostex_gx_chat_core::extras::coordinator_board::BOARD_PILL;

/// Fixed heights (unscaled). Every card has the same two lines, so the same height.
pub(super) const HEADER_HEIGHT: f32 = 34.0;
pub(super) const GROUP_HEIGHT: f32 = 34.0;
pub(super) const CARD_HEIGHT: f32 = 72.0;
pub(super) const CARD_GAP: f32 = 8.0;
pub(super) const MORE_HEIGHT: f32 = 28.0;
/// How far the groups in the fold at the end stand in from its line.
pub(super) const FOLD_INDENT: f32 = 12.0;
/// The chat's body text size (render.rs), which the board's titles use; its chips one step down.
pub(super) const TITLE_SIZE: f32 = 14.0;
pub(in crate::app::native_chat) const CHIP_SIZE: f32 = 12.5;
/// A card's side padding and border, and the room a column keeps for the floating × badge.
pub(super) const CARD_PAD: f32 = 12.0;
pub(super) const BADGE_ROOM: f32 = 8.0;
/// Chip measures (unscaled): the gap between chips, a character's width at `CHIP_SIZE` (generous,
/// so an estimate never runs past the card), the widest a chip may grow, the narrowest a truncated
/// chip may shrink to, and the "+N" chip.
pub(super) const CHIP_GAP: f32 = 6.0;
pub(super) const CHIP_CHAR: f32 = 7.6;
const CHIP_MAX: f32 = 170.0;
const CHIP_MIN: f32 = 56.0;
const PLUS_WIDTH: f32 = 34.0;

/// A chip's width (unscaled) before any cap: its label, its icon and its padding.
pub(super) fn chip_width(tag: &Value) -> f32 {
    let chars = text(tag, "label").chars().count() as f32;
    let icon = if chip_icon(&text(tag, "kind")).is_some() || !text(tag, "icon").is_empty() {
        18.0
    } else {
        0.0
    };
    chars * CHIP_CHAR + icon + 22.0
}

/// The chips that fit in `room` (unscaled) with the width each gets, and how many are left for a
/// "+N" chip: each chip at its width up to `CHIP_MAX`; the last that fits only in part is cut to
/// the room left (with an ellipsis) when that is at least `CHIP_MIN`.
///
/// CDXC:Coordinators 2026-11-05 WHY:
/// User, of chips running past a card's edge ("Held \u{b7} next full release + Tes"): "stuff cut off
/// man". A card's chip line never overflows: long chips are cut with an ellipsis (their tooltip
/// keeps the words) and what does not fit is counted in a "+N" chip, so every card keeps two lines.
pub(super) fn fit_chips(tags: &[Value], room: f32) -> (Vec<(Value, f32)>, usize) {
    let mut out = Vec::new();
    let mut used = 0.0;
    for (index, tag) in tags.iter().enumerate() {
        let gap = if index == 0 { 0.0 } else { CHIP_GAP };
        let rest = tags.len() - index - 1;
        let reserve = if rest > 0 { CHIP_GAP + PLUS_WIDTH } else { 0.0 };
        let left = room - used - gap - reserve;
        let want = chip_width(tag).min(CHIP_MAX);
        if want <= left {
            out.push((tag.clone(), want));
            used += gap + want;
        } else if left >= CHIP_MIN {
            out.push((tag.clone(), left));
            return (out, rest);
        } else {
            return (out, tags.len() - index);
        }
    }
    (out, 0)
}

/// Whether the board draws its own title row: only an older gxserver's "Board", which no header
/// button names (`board_header`).
pub(super) fn board_has_title_row(board: &Value) -> bool {
    board["title"] != "Work"
}

/// No group to show under the panel's Inbox, which lists some of them.
pub(super) fn docked_groups_empty(board: &Value) -> bool {
    (board["groups"].as_array().into_iter().flatten()).all(|group| group["inInbox"] == true)
}

/// Measures the card it sits in and scrolls `scroll`'s list until the whole card is in view (just
/// below the list's top when it has to move), a few tries at most. `header` is what covers the
/// list's top (unscaled): a heading that sticks there.
pub(in crate::app::native_chat) fn scroll_into_view(
    scroll: ScrollHandle,
    tries: std::rc::Rc<std::cell::Cell<u8>>,
    header: f32,
    s: f32,
) -> impl IntoElement {
    gpui::canvas(
        move |card, window, _| {
            if tries.get() == 0 {
                return;
            }
            tries.set(tries.get() - 1);
            let list = scroll.bounds();
            if list.size.height <= px(0.0) {
                window.refresh();
                return;
            }
            let top = list.top() + px(header * s);
            if card.top() >= top && card.bottom() <= list.bottom() {
                tries.set(0);
                return;
            }
            let offset = scroll.offset();
            let max = scroll.max_offset();
            let y = (offset.y - (card.top() - top - px(8.0 * s))).clamp(-max.y, px(0.0));
            if (y - offset.y).abs() < px(1.0) {
                tries.set(0);
                return;
            }
            scroll.set_offset(gpui::point(offset.x, y));
            window.refresh();
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}
