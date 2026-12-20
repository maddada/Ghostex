//! Which side of the model picker's card its side lists open on.

use gpui::Pixels;

/// Where a side list of the model picker opens from the picker's card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SideListPlace {
    Left,
    Right,
    /// Too narrow on both sides: over the card, beside the row the list belongs to.
    Over,
}

/// Where a list `width` wide goes beside a card spanning `card_left..card_right`, with `min..max`
/// to stay inside. The chat's picker (native_chat/option_menu/window.rs) and Settings'
/// (settings_modal/fields/model_picker.rs) share it.
///
/// CDXC:SessionChat 2026-12-20 DECISION:
/// User: "i dont like that we push the main model picker to the left here when we show the effort picker, we should instead show the effort picker to the left of the main model picker menu". The picker never moves or resizes for its side lists (Reasoning, Context, Account, a backend's models). They open on its left, on its right only when the left has no room, and over the picker when neither side has.
pub(crate) fn side_list_place(
    card_left: Pixels,
    card_right: Pixels,
    width: Pixels,
    min: Pixels,
    max: Pixels,
    gap: Pixels,
) -> SideListPlace {
    if card_left - gap - width >= min {
        SideListPlace::Left
    } else if card_right + gap + width <= max {
        SideListPlace::Right
    } else {
        SideListPlace::Over
    }
}
