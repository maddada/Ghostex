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

impl SideListPlace {
    /// The chevron on a row that opens a side list: it points at the side the list opens on.
    pub(crate) fn chevron(self) -> &'static str {
        match self {
            SideListPlace::Left => "titlebar/chevron-left.svg",
            SideListPlace::Right | SideListPlace::Over => "titlebar/chevron-right.svg",
        }
    }
}

/// Where a list `width` wide goes beside a card spanning `card_left..card_right`, with `min..max`
/// to stay inside. The chat's picker (native_chat/option_menu/window.rs) and Settings'
/// (settings_modal/fields/model_picker.rs) share it.
///
/// CDXC:SessionChat 2026-12-20 DECISION:
/// User: "I want right to be default, left only when making it appear on the right would shift the main model picker menu". The picker never moves or resizes for its side lists (Reasoning, Context, Account, a backend's models). They open on its right, on its left only when the right has no room, and over the picker when neither side has. Supersedes the same day's left-first order.
pub(crate) fn side_list_place(
    card_left: Pixels,
    card_right: Pixels,
    width: Pixels,
    min: Pixels,
    max: Pixels,
    gap: Pixels,
) -> SideListPlace {
    if card_right + gap + width <= max {
        SideListPlace::Right
    } else if card_left - gap - width >= min {
        SideListPlace::Left
    } else {
        SideListPlace::Over
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    /// A 304px picker at `card_left` with a 232px list, in a window `window` wide.
    fn place(card_left: f32, window: f32) -> SideListPlace {
        side_list_place(
            px(card_left),
            px(card_left + 304.0),
            px(232.0),
            px(8.0),
            px(window - 8.0),
            px(4.0),
        )
    }

    #[test]
    fn opens_right_when_the_right_has_room() {
        assert_eq!(place(635.0, 1700.0), SideListPlace::Right);
        assert_eq!(place(8.0, 1700.0), SideListPlace::Right);
        // The last pixel that fits.
        assert_eq!(place(1152.0, 1700.0), SideListPlace::Right);
    }

    #[test]
    fn opens_left_only_when_the_right_has_no_room() {
        assert_eq!(place(1153.0, 1700.0), SideListPlace::Left);
        assert_eq!(place(1388.0, 1700.0), SideListPlace::Left);
    }

    #[test]
    fn opens_over_the_picker_when_neither_side_has_room() {
        assert_eq!(place(98.0, 500.0), SideListPlace::Over);
    }
}
