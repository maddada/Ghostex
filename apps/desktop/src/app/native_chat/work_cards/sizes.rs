//! The Inbox's measures: heights, gaps and how wide a row's text and buttons are.

use super::*;

/// A chip's glyph by what it says.
/// The dock's cards stop growing here (unscaled) and scroll inside it.
pub(super) const DOCK_MAX_HEIGHT: f32 = 360.0;
/// The Inbox's bar, which stays in view in the lowest pane; open it has a hairline under it too.
pub(in crate::app::native_chat) const DOCK_BAR_HEIGHT: f32 = 34.0;
/// An opened row's (and an opened Work panel card's) space between its title with its work item
/// line, its description and its answers: a question card's (question.rs `body` gap 12).
pub(in crate::app::native_chat) const OPENED_ROW_GAP: f32 = 12.0;
/// The share of the window's height the dock's rows may take at most, so a short window always
/// keeps the transcript in view above the dock and the chat box (the phone's `dockHeightCap`).
///
/// CDXC:Coordinators 2026-11-12 DECISION:
/// User, of the phone's opened dock that hid the chat: the dock never takes more than a share of
/// the space above the chat box; the desktop keeps the same rule.
pub(super) const DOCK_WINDOW_SHARE: f32 = 0.4;
/// A dock row's metrics (unscaled): its side paddings, the gap between its parts, and the glyph
/// with its gap that leads every line. The list has no inset of its own, so a row's hover fill
/// covers it from one side of the Inbox to the other.
///
/// CDXC:Inbox 2026-12-30 DECISION:
/// User, of the open Inbox's rows: "Please make the rows, when I hover over them, fill completely, and shift the checkmark here so it matches the alignment of the chevrons." Rows and section headers touch each other and the Inbox's sides, with square corners; the list clips them to the card's own rounded bottom. The same goes for the Inbox in the docked Work panel.
pub(in crate::app::native_chat) const DOCK_ROW_PAD_X: f32 = 12.0;
/// Both sides of a row drawn as a Work panel card, which has a border of its own.
pub(super) const CARD_ROW_PAD_X: f32 = 8.0;
/// A row's side padding: in the Inbox (`in_dock`), or as a Work panel card.
pub(super) fn dock_row_pad(in_dock: bool) -> f32 {
    if in_dock {
        DOCK_ROW_PAD_X
    } else {
        CARD_ROW_PAD_X
    }
}
pub(in crate::app::native_chat) const DOCK_GAP: f32 = 10.0;
pub(super) const DOCK_LEAD: f32 = 23.0;
/// The chevron that ends an Inbox group header (Pings, Suggestions, Finished, In progress,
/// Snoozed, Recent): the Inbox bar's own chevron, a 14px glyph in a 24px box, with the header's
/// buttons 2px apart before it as the bar's are, and the box ending where the bar's does.
///
/// CDXC:Coordinators 2026-12-12 DECISION: User, of the section headers under the Inbox bar: "pls
/// make the chevron and the 3 dots buttons align here on the right with the ones on the titlebar
/// of the inbox. make chevron same size if it's different size now".
pub(in crate::app::native_chat) const DOCK_CHEVRON: f32 = 14.0;
pub(in crate::app::native_chat) const DOCK_CHEVRON_BOX: f32 = 24.0;
/// What the Inbox bar's last glyph or label keeps to its right edge (unscaled).
pub(super) const DOCK_BAR_PAD_R: f32 =
    super::pills_strip::STRIP_PAD + (DOCK_CHEVRON_BOX - DOCK_CHEVRON) / 2.0;
/// A group header's right padding: the bar's (`DOCK_BAR_PAD_R` less the chevron box's own inset).
pub(in crate::app::native_chat) const DOCK_HEADER_PAD_R: f32 =
    DOCK_BAR_PAD_R - (DOCK_CHEVRON_BOX - DOCK_CHEVRON) / 2.0;
/// A row's trailing button (a ping's ⋯, a status's Seen check), which takes the age's place under
/// the pointer: a square the size of the row's other buttons (`tone_square_icon_button`), its
/// icon on the group chevrons' centre line (`dock_trail_out`).
///
/// CDXC:Coordinators 2026-12-15 DECISION: User, of a ping's ⋯: "please make the 3 dots button
/// here look like the other buttons there in terms of size when i hover on it and make it have
/// gap from the right side so it appears in the right spot. right now it sticks to the right edge
/// of the row which is wrong". Supersedes the 2026-12-07 rule that pulled the trailing icons past
/// the row's padding onto the group chevrons' centre line ("make this check mark align with the
/// chevrons please"); the Seen check keeps the ⋯'s spot so the two still line up. Since 2026-12-30
/// (`DOCK_ROW_PAD_X`) both are on the chevrons' line again, now with a gap to the row's right edge as
/// wide as the one above and below them.
pub(in crate::app::native_chat) fn dock_trail_button() -> f32 {
    NativeChatView::tone_button_height()
}
/// How far a trailing button reaches past the end of its row's text, so its icon stands under the
/// group chevrons.
pub(in crate::app::native_chat) fn dock_trail_out() -> f32 {
    DOCK_ROW_PAD_X + dock_trail_button() / 2.0 - (DOCK_HEADER_PAD_R + DOCK_CHEVRON_BOX / 2.0)
}
/// The least room of the age a trailing button takes the place of: the rest of the button.
pub(in crate::app::native_chat) fn dock_trail_slot() -> f32 {
    dock_trail_button() - dock_trail_out()
}
/// The rows' width before the dock has painted once (the chat box's own width).
pub(super) const DOCK_ROW_WIDTH_GUESS: f32 = 736.0;
/// The Inbox bar's gap between its items, and the padding inside each count (and the Inbox
/// label) that its hover fill covers: together one even space between everything on the bar.
pub(in crate::app::native_chat) const HEAD_GAP: f32 = 2.0;
pub(super) const HEAD_CHIP_PAD: f32 = 4.0;

/// How a dock row is drawn (`dock_row_look`): the dock's own (the default), or a Work panel Needs
/// you card's (coordinator_board/card.rs `board_dock_card`).
#[derive(Default)]
pub(in crate::app::native_chat) struct DockRowLook {
    /// The row's width (unscaled) with its sides; `None` for the dock's.
    pub width: Option<f32>,
    /// The title wraps over as many lines as it needs, with the answers on the line under it.
    pub wrap: bool,
    /// Leads the row's ids, so the same row drawn in the dock and in the panel stays apart.
    pub scope: &'static str,
    /// What takes the age's place (the panel card's age and ⋯); `None` for the dock's age and
    /// ⋯ with its right-click menu.
    pub age: Option<AnyElement>,
    /// What a click on the row opens in place of the dock's (its modal, or the page).
    pub click: Option<Value>,
    /// What shows in the answers' place (a thread's relayed approval buttons).
    pub buttons: Option<AnyElement>,
    /// What an ⌥-click puts in the chat box (a Work panel card's `reference`), "" for none.
    pub reference: String,
    /// Keyboard-focused row in Session Inbox triage mode (Q4687).
    pub focused: bool,
    /// A row under a Snoozed or Recent group header: the size, padding and columns of a ping
    /// above, with a dimmer title (`GROUP_ROW_TITLE_ALPHA`).
    pub quiet: bool,
}

/// A Snoozed or Recent group row's title alpha over the muted colour (works in light and dark,
/// where the muted colours differ). The only thing that sets these rows apart from a ping's.
pub(super) const GROUP_ROW_TITLE_ALPHA: f32 = 0.6;

/// How wide `label` is in the chat's font at `size` (both unscaled).
pub(in crate::app::native_chat) fn dock_text_width(
    label: &str,
    size: f32,
    p: &ChatAppearance,
    cx: &gpui::App,
) -> f32 {
    super::fonts::label_width(label, &p.font, gpui::FontWeight::NORMAL, size * p.scale, cx)
        / p.scale
}

/// The dock's rows' width (unscaled) at its last paint, or a guess before the first.
pub(in crate::app::native_chat) fn dock_rows_width(view: &NativeChatView) -> f32 {
    if view.board.drawing_panel.get() {
        // The panel's width less the line at its left.
        view.board_width() - 1.0
    } else {
        match view.board.dock_width.get() {
            width if width > 0.0 => width,
            _ => DOCK_ROW_WIDTH_GUESS,
        }
    }
}

/// Whether `label`, drawn on one line at `size` and `weight`, is cut with an ellipsis in `room`
/// (unscaled): such a line shows its whole text in a tooltip, one that fits shows none.
///
/// CDXC:Coordinators 2026-12-09 DECISION:
/// User, of the Inbox's In progress rows: "max 1 line for description here please for each so
/// they all have same height. make hovering on the description show the full thing in a tooltip
/// if the text is truncated. same for the title if it's truncated". Inbox rows keep every line to
/// one line, and a cut title or description shows its full text on hover; the phone keeps one
/// line and shows the rest when the row is opened.
pub(in crate::app::native_chat) fn dock_text_cut(
    label: &str,
    size: f32,
    weight: gpui::FontWeight,
    room: f32,
    p: &ChatAppearance,
    cx: &gpui::App,
) -> bool {
    !label.is_empty()
        && super::fonts::label_width(label, &p.font, weight, size * p.scale, cx) / p.scale > room
}

/// One answer button's width (unscaled), as `tone_button` draws it: its label, its 11px sides
/// and border, an icon (`icon`) or the star or check (`mark`) with their gaps.
pub(in crate::app::native_chat) fn dock_button_width(
    label: &str,
    icon: bool,
    mark: bool,
    p: &ChatAppearance,
    cx: &gpui::App,
) -> f32 {
    dock_text_width(label, PROSE_SIZE, p, cx)
        + 24.0
        + if icon { 20.0 } else { 0.0 }
        + if mark { 16.0 } else { 0.0 }
}

/// A run of answer buttons' width with their 6px gaps.
pub(in crate::app::native_chat) fn buttons_width(widths: &[f32]) -> f32 {
    widths.iter().sum::<f32>() + 6.0 * widths.len().saturating_sub(1) as f32
}

/// What a row shows in its answers' place: Details for a question with details to read first
/// (its answers wait in the panel, gx-chat-core `details_fields`), Answer (or Open for a page that
/// asks nothing) for a page or form, Reply for a question with no preset answers
/// (`work_actions.rs` `work_row_action`).
pub(super) fn dock_row_action(row: &Value) -> Option<&'static str> {
    if row["details"] == true {
        Some("Details")
    } else if row["open"].is_object() {
        Some(if text(row, "openLabel") == "Answer" {
            "Answer"
        } else {
            "Open"
        })
    } else if row["reply"].is_object() {
        Some("Reply")
    } else {
        None
    }
}

/// How often a drawn page row asks its gxserver for its counts (`refresh_page_counts`).
pub(super) const PAGE_COUNTS_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// The dock's rows' fold, as the chat's disclosure motion knows it.
pub(super) const DOCK_MOTION_KEY: &str = "work-dock:rows";
/// The folds inside the dock, as the chat's disclosure motion knows them (`dock_fold`): the rows
/// past the first `limit`, Snoozed and Recent. A row's own folds add its key to a prefix:
/// `work-dock:bundle:`, `work-dock:dupes:`, `work-dock:command:` and `work-dock:output:`.
pub(super) const DOCK_ALL_MOTION: &str = "work-dock:all";
pub(super) const DOCK_SNOOZED_MOTION: &str = "work-dock:snoozed";
pub(super) const DOCK_RECENT_MOTION: &str = "work-dock:recent";

/// The fold key that shows every dock row in place instead of the first `limit`.
pub(in crate::app::native_chat) const DOCK_ALL_ROWS: &str = "dock-rows:all";
/// `NativeChatView::expanded`'s key for the dock's Snoozed row opened (`work_dock_snoozed`).
pub(super) const DOCK_SNOOZED_ROWS: &str = "dock-rows:snoozed";
/// `NativeChatView::expanded`'s key for the dock's Recent drawer opened (`work_dock_recent`).
pub(super) const DOCK_RECENT_ROWS: &str = "dock-rows:recent";
/// Legacy keys from before Done and Handled merged into Recent; migrated on read and toggle.
pub(super) const DOCK_LEGACY_DONE_ROWS: &str = "dock-rows:done";
pub(super) const DOCK_LEGACY_ANSWERED_ROWS: &str = "dock-rows:answered";

/// The opened Moving list draws as a table once the transcript is at least this wide (unscaled):
/// its Item, Who and Age columns plus a "Where it stands" column of at least 260 px, so neither
/// text column is squeezed below a few words a line.
pub(super) const MOVING_TABLE_MIN_WIDTH: f32 = 640.0;
pub(super) const MOVING_ITEM_COLUMN: f32 = 200.0;
pub(super) const MOVING_AGE_COLUMN: f32 = 36.0;
