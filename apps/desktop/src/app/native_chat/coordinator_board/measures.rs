//! The board's sizes: its columns, cards and chips, worked out before drawing.

use super::*;
use ghostex_gx_chat_core::extras::work_panel;

/// The column's width (unscaled): floating, and docked until its edge is dragged (width.rs).
pub(crate) const BOARD_WIDTH: f32 = 380.0;
/// The chat keeps at least this much (unscaled) beside a docked board; narrower, the board floats.
const CHAT_MIN_WIDTH: f32 = 620.0;

/// A pane `pane` wide (scaled) has room for a panel docked beside the chat: the Work panel's rule,
/// which Session details follows too (session_details/mod.rs). One panel holds the spot at a time,
/// so the other's width never counts.
pub(in crate::app::native_chat) fn side_panel_fits(pane: f32, scale: f32) -> bool {
    pane >= (BOARD_WIDTH + CHAT_MIN_WIDTH) * scale
}
/// The pill's menu-toggle key and its pill-menu id (chat_pills.rs).
pub(in crate::app::native_chat) const BOARD_TRIGGER: &str = "chat-pill-board";
pub(in crate::app::native_chat) const BOARD_MENU: &str =
    ghostex_gx_chat_core::extras::coordinator_board::BOARD_PILL;
/// The columns overlay's menu-toggle key and pill-menu id.
pub(in crate::app::native_chat) const BOARD_COLUMNS_TRIGGER: &str = "chat-board-columns";
pub(in crate::app::native_chat) const BOARD_COLUMNS_MENU: &str = "boardColumns";
/// The setting that says which view the pill opens, and its two values.
pub(super) const VIEW_SETTING: &str = "coordinatorBoardView";
pub(super) const LIST_VIEW: &str = "list";
pub(in crate::app::native_chat) const COLUMNS_VIEW: &str = "columns";
/// A collapsed column's strip in the columns view, unscaled.
pub(super) const STRIP_WIDTH: f32 = 36.0;
/// The overlay's distance from the chat's edges, and a column's least width, unscaled.
pub(super) const OVERLAY_MARGIN: f32 = 16.0;
pub(super) const COLUMN_MIN_WIDTH: f32 = 240.0;
/// The setting that lists the columns collapsed to their strip (group ids, comma-separated).
pub(super) const COLLAPSED_SETTING: &str = "coordinatorBoardCollapsedColumns";

/// Where a header is drawn: the docked column, the floating card, or the columns overlay.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum BoardPlace {
    Docked,
    Floating,
    Columns,
}

/// Fixed heights (unscaled), so the floating card knows its size before it opens. Every card has
/// the same two lines, so the same height.
pub(super) const HEADER_HEIGHT: f32 = 34.0;
pub(super) const GROUP_HEIGHT: f32 = 34.0;
pub(super) const CARD_HEIGHT: f32 = 72.0;
pub(super) const CARD_GAP: f32 = 8.0;
pub(super) const MORE_HEIGHT: f32 = 28.0;
/// How far the groups in the fold at the end stand in from its line.
pub(super) const FOLD_INDENT: f32 = 12.0;
/// The panel's padding under its list, which its height counts too.
const LIST_BOTTOM: f32 = 16.0;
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

/// An open card's height (unscaled), estimated from its words: its title and latest line wrap at
/// the list's width, then its chips and its buttons.
fn expanded_card_height(row: &Value) -> f32 {
    let room = (BOARD_WIDTH - 2.0 * 10.0 - 2.0 * CARD_PAD - BADGE_ROOM) / 7.0;
    let lines = |words: &str| (words.chars().count() as f32 / room).ceil().max(1.0);
    let line = Some(text(row, "detail"))
        .filter(|line| !line.is_empty())
        .unwrap_or_else(|| text(row, "note"));
    let body = if line.is_empty() {
        0.0
    } else {
        lines(&line) * 19.0 + 6.0
    };
    // A work ask's whole detail under its title (`board_card`).
    let detail = match text(row, "body").as_str() {
        "" => 0.0,
        words => lines(words) * 19.0 + 6.0,
    };
    let landed = if text(row, "landedLabel").is_empty() {
        0.0
    } else {
        22.0
    };
    // Q636 Option A: quoted user request + per-ask checklist rows inside the expanded card.
    let req_rows = row["requests"]["rows"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let requests_h = if req_rows.is_empty() {
        0.0
    } else {
        let first_quote = text(&req_rows[0], "text");
        let quote_h = 26.0 + lines(&first_quote) * 17.0 + 8.0;
        let check_h: f32 = req_rows
            .iter()
            .map(|req| lines(&text(req, "text")) * 17.0 + 6.0)
            .sum();
        quote_h + check_h + 6.0
    };
    // Q638 Option A: nested child rows inside the expanded parent card.
    let child_rows = row["children"]["rows"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let children_h = if child_rows.is_empty() {
        0.0
    } else {
        child_rows.len() as f32 * 24.0 + 10.0
    };
    20.0 + lines(&text(row, "title")) * 20.0
        + landed
        + detail
        + body
        + requests_h
        + children_h
        + 28.0
        + 32.0
}

/// A Needs you card's height (unscaled), drawn as its dock row (`board_dock_card`): its title's
/// lines at the list's width, any preview/note/command block (including relayed approval commands),
/// and the answers' line under it when it has any.
fn dock_card_height(dock: &Value) -> f32 {
    use super::chat_text_look::PROSE_LINE_HEIGHT;
    let room = (BOARD_WIDTH - 2.0 * 10.0 - BADGE_ROOM - 2.0 * 8.0 - 23.0 - 34.0) / 7.0;
    // A page's title line also holds its answered/total count ("0/3") at its right end.
    let words = format!("{} {}", text(dock, "title"), text(dock, "count"));
    let lines = (words.trim().chars().count() as f32 / room).ceil().max(1.0);
    let answers = dock["buttons"].as_array().is_some_and(|b| !b.is_empty())
        || dock["open"].is_object()
        || dock["reply"].is_object();
    // A Needs you command block (`commandLines`: relayed approval command preview + optional
    // "Show N more lines" row) or single-line command chip (`dock_command_chip`).
    let command = if text(dock, "command").trim().is_empty() {
        0.0
    } else if dock["commandLines"] == true {
        let more = dock["commandMore"].as_u64().unwrap_or(0);
        let shown = if more > 0 && !text(dock, "commandPreview").trim().is_empty() {
            text(dock, "commandPreview")
        } else {
            text(dock, "command")
        };
        let code_room = ((BOARD_WIDTH - 2.0 * 10.0 - 2.0 * 8.0 - 16.0) / 7.2).max(20.0);
        let code_lines: f32 = shown
            .lines()
            .map(|line| (line.chars().count() as f32 / code_room).ceil().max(1.0))
            .sum::<f32>()
            .max(1.0);
        6.0 + 8.0 + code_lines * 18.0 + if more > 0 { 22.0 } else { 0.0 } + 6.0
    } else if dock["commandRun"].is_object() {
        let state = text(&dock["commandRun"], "state");
        if state == "waiting" {
            6.0 + 74.0 + 6.0
        } else {
            6.0 + 38.0 + 6.0
        }
    } else if dock["runCommand"].is_object() {
        6.0 + 34.0 + 6.0
    } else {
        6.0 + 19.0 + 6.0
    };
    let note_text = text(&dock["note"], "text");
    let note_height = if note_text.trim().is_empty() {
        0.0
    } else {
        let note_lines = (note_text.trim().chars().count() as f32 / room)
            .ceil()
            .max(1.0);
        4.0 + note_lines * PROSE_LINE_HEIGHT
    };
    let preview_text = text(dock, "preview");
    let preview_height = if preview_text.trim().is_empty() {
        0.0
    } else {
        let preview_lines = (preview_text.trim().chars().count() as f32 / room)
            .ceil()
            .max(1.0);
        preview_lines * PROSE_LINE_HEIGHT
    };
    // The card's 2px inset and border, the row's 6px sides, the title's lines, the preview/note,
    // the answers' line (6px over a 28px button), and the command block/chip.
    2.0 * 3.0
        + 12.0
        + lines * PROSE_LINE_HEIGHT
        + preview_height
        + note_height
        + if answers { 34.0 } else { 0.0 }
        + command
}

/// Whether the board draws its own title row: only an older gxserver's "Board", which no header
/// button names (`board_header`).
pub(super) fn board_has_title_row(board: &Value) -> bool {
    board["title"] != "Work"
}

/// No group to show: the panel's only line says "Nothing open".
pub(super) fn board_groups_empty(board: &Value) -> bool {
    board["groups"].as_array().is_none_or(Vec::is_empty)
}

/// The same for the docked panel, whose Inbox lists some of the groups.
pub(super) fn docked_groups_empty(board: &Value) -> bool {
    (board["groups"].as_array().into_iter().flatten()).all(|group| group["inInbox"] == true)
}

/// The board's content height (unscaled): its header, each group's line, an open group's rows
/// and its "N more" line.
pub(super) fn board_height_with<'a, F, G>(
    board: &'a Value,
    agent_fold_open: bool,
    mut enrich_dock: F,
    mut group_rows: G,
) -> f32
where
    F: FnMut(&Value) -> Value,
    G: FnMut(&str, &'a Value) -> (&'a [Value], String),
{
    // The header (the Work panel has none, only "Nothing open" when no group shows), and room
    // under the last group's line: the panel's own bottom padding cut the last line ("Finished
    // today") when everything fit.
    let header = if board_has_title_row(board) {
        HEADER_HEIGHT
    } else if board_groups_empty(board) {
        GROUP_HEIGHT
    } else {
        0.0
    };
    let mut height = header + 8.0 + LIST_BOTTOM + super::work_topic::topic_height(board);
    let folds = board["agentFold"].is_object();
    if folds {
        height += GROUP_HEIGHT;
    }
    for group in board["groups"].as_array().into_iter().flatten() {
        let id = text(group, "id");
        if folds && !agent_fold_open && work_panel::in_agent_fold(&id) {
            continue;
        }
        let (rows, more_label) = group_rows(&id, group);
        height += GROUP_HEIGHT;
        for row in rows {
            height += CARD_GAP
                + if row["dock"].is_object() {
                    let enriched = enrich_dock(row);
                    dock_card_height(&enriched)
                } else if row["expanded"] == true {
                    expanded_card_height(row).max(CARD_HEIGHT)
                } else {
                    CARD_HEIGHT
                };
        }
        if !more_label.is_empty() {
            height += MORE_HEIGHT;
        }
    }
    height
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
