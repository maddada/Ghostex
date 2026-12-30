//! The Board and Blocked pills, the Work panel's group, and opening the board on a row.

use super::*;

/// The Board pill, ahead of Resources and Workers (extras/document.rs). Its renderers draw `pillCounts` beside its label, so it has no
/// count of its own and no corner dot.
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User, of the pill with its coloured counts and the strip's amber and pink corner dots: "pls don't
/// show the top right dots on the board". The counts already say what needs the user and what
/// moves, so the Board pill alone never takes the waiting or running dot; other pills keep theirs.
pub fn pill(board: &Value) -> Option<ChatPill> {
    if !board.is_object() {
        return None;
    }
    let meta = text(board, "meta").to_string();
    let title = match text(board, "title") {
        "" => "Board".to_string(),
        title => title.to_string(),
    };
    // The counts in words while the strip has room ("Work · 4 need you · 7 in progress"); a tight
    // strip drops the label and keeps the coloured counts (the renderers), the tooltip saying them.
    let count_of = |id: &str| {
        board["pillCounts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|pair| pair[0] == id)
            .and_then(|pair| pair[1].as_u64())
            .unwrap_or(0)
    };
    let mut words = vec![title.clone()];
    let needs = count_of("needs");
    if needs > 0 {
        words.push(needs_you(needs as usize));
    }
    let moving = count_of("moving");
    if moving > 0 {
        words.push(format!("{moving} in progress"));
    }
    let label = words.join(" \u{b7} ");
    Some(ChatPill {
        supervisor_row: None,
        collapsed: None,
        hint: String::new(),
        switch: None,
        menu: Vec::new(),
        id: BOARD_PILL.to_string(),
        label,
        count: String::new(),
        waiting: String::new(),
        running: false,
        aria_label: if meta.is_empty() {
            title.clone()
        } else {
            format!("{title}, {meta}")
        },
        meta,
        // Needs you (pink) and In progress (amber), the order the board lists them; Blocked has its own
        // pill (`blocked_pill`).
        dots: board["pillCounts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|pair| {
                let tone = match pair[0].as_str()? {
                    "needs" => "question",
                    "blocked" => return None,
                    _ => "working",
                };
                Some(crate::document::PillDot {
                    tone: tone.to_string(),
                    count: pair[1].as_u64()?.to_string(),
                })
            })
            .collect(),
    })
}

/// The Blocked pill's id; a click opens the board at its Blocked group (`show_group`).
pub const BLOCKED_PILL: &str = "boardBlocked";

/// The Blocked pill beside the Board pill: a red dot and how many cards are blocked, only while
/// any is.
///
/// CDXC:Coordinators 2026-11-06 DECISION:
/// User, of the strip reading "? •1" then "Board •1 •1 •5" in pink, red and amber: "also red for
/// blocked need to be it's own pill :))". Blocked is a pill of its own next to Board, shown only
/// when something is blocked, and a click opens the board at the Blocked group; the Board pill
/// keeps only its pink Needs you and amber In progress counts. Same on the phone.
///
/// CDXC:Coordinators 2026-11-06 DECISION:
/// User, of the strip reading "? •1 | Board •4 | Blocked •1 | Workers | How to use": "why blocked
/// is to the right of the board and question is to the left of it. also please remove the word
/// Blocked from the pill for this case". The pill sits left of Board, next to the ? pill (?,
/// Blocked, Board, ...), and is drawn like the ? pill: its icon, the red dot and the count, with
/// no label. "Blocked" stays in its tooltip (`meta`) and its accessibility label. Same on the phone.
pub fn blocked_pill(board: &Value) -> Option<ChatPill> {
    let blocked = board["pillCounts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|pair| pair[0] == "blocked")
        .and_then(|pair| pair[1].as_u64())
        .filter(|count| *count > 0)?;
    Some(ChatPill {
        supervisor_row: None,
        collapsed: None,
        hint: String::new(),
        switch: None,
        menu: Vec::new(),
        id: BLOCKED_PILL.to_string(),
        // An icon pill like the ? pill: no word, the word is its tooltip.
        label: String::new(),
        count: String::new(),
        waiting: String::new(),
        running: false,
        meta: "Blocked".to_string(),
        aria_label: format!("Blocked, {blocked}"),
        dots: vec![crate::document::PillDot {
            tone: "blocked".to_string(),
            count: blocked.to_string(),
        }],
    })
}

/// The Work panel group holding the row `key`, when the panel has it.
pub fn work_panel_group(state: &ChatState, key: &str) -> Option<String> {
    work_panel_row(state, key).map(|(group, _)| group)
}

/// The Work panel's group and row key for `key`. An item the panel lists only through its asks
/// (one that is with the user just for them, `only_asking` in `work_panel::work_board_at`) has no
/// row of its own, so its first ask's row stands for it.
fn work_panel_row(state: &ChatState, key: &str) -> Option<(String, String)> {
    let work = crate::extras::work_source::work_of(state)?;
    let board = crate::extras::work_panel::work_board(work);
    let groups = board["groups"].as_array()?;
    let find = |pick: &dyn Fn(&Value) -> bool| {
        groups.iter().find_map(|group| {
            group["rows"]
                .as_array()?
                .iter()
                .find(|row| pick(row))
                .map(|row| (text(group, "id").to_string(), text(row, "key").to_string()))
        })
    };
    if let Some(found) = find(&|row| row["key"] == key) {
        return Some(found);
    }
    let reference = work["items"]
        .as_array()?
        .iter()
        .find(|item| item["key"] == key)
        .map(|item| text(item, "ref"))
        .filter(|reference| !reference.is_empty())?;
    find(&|row| row["askRow"] == true && row["ref"] == reference)
}

/// The Work panel opens at the row `key` (an item's `work:12`, an ask's `work-ask:W3:Q12`): its
/// group unfolds and shows every row, and the renderers open the panel and ring the row, the chat
/// staying where it is (`open_questions::show`).
pub fn focus_row(state: &mut ChatState, key: &str) -> Vec<crate::effect::Effect> {
    let Some((group, key)) = work_panel_row(state, key) else {
        return vec![crate::effect::Effect::Toast {
            level: "info".to_string(),
            message: "That isn't on this chat's Work panel any more.".to_string(),
        }];
    };
    let panels = &mut state.extras.panels;
    if crate::extras::work_panel::folded_by_default(&group) != panels.board_toggled.contains(&group)
    {
        toggle(&mut panels.board_toggled, &group);
    }
    open_agent_fold(panels, &group);
    panels.board_expanded.insert(group);
    let seq = panels.board_focus.as_ref().map_or(0, |(_, seq)| *seq) + 1;
    panels.board_focus = Some((key.to_string(), seq));
    panels.board_focus_group = None;
    Vec::new()
}

/// Opens the Work panel's bottom fold when `group` sits in it, so what is shown is on screen.
fn open_agent_fold(panels: &mut crate::state::PanelsState, group: &str) {
    use crate::extras::work_panel::{in_agent_fold, AGENT_FOLD};
    if in_agent_fold(group) {
        panels.board_toggled.insert(AGENT_FOLD.to_string());
    }
}

/// `showCoordinatorBoardGroup {group}`: the board opens at `group` (unfolded, no filtering) and
/// briefly highlights that group (Q4681).
pub fn show_group(state: &mut ChatState, group: &str) -> Vec<crate::effect::Effect> {
    let threads = crate::extras::work_source::work_holder(state);
    let built = threads
        .and_then(|threads| threads.get("work"))
        .map(crate::extras::work_panel::work_board);
    let key = built
        .as_ref()
        .or_else(|| threads.and_then(|threads| threads.get("board")))
        .and_then(|board| board.get("groups"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|sent| text(sent, "id") == group)
        .and_then(|sent| {
            sent["rows"]
                .as_array()?
                .first()
                .map(|row| text(row, "key").to_string())
        });
    let key = key.or_else(|| {
        (group == "needs")
            .then(|| question_rows(state, 0).into_iter().next())
            .flatten()
            .map(|row| row.key)
    });
    let Some(key) = key else {
        return Vec::new();
    };
    let work_mode = built.is_some();
    let panels = &mut state.extras.panels;
    let folded = if work_mode {
        crate::extras::work_panel::folded_by_default(group)
    } else {
        folded_by_default(group)
    };
    if folded != panels.board_toggled.contains(group) {
        toggle(&mut panels.board_toggled, group);
    }
    open_agent_fold(panels, group);
    panels.board_expanded.insert(group.to_string());
    let seq = panels.board_focus.as_ref().map_or(0, |(_, seq)| *seq) + 1;
    panels.board_focus = Some((key, seq));
    panels.board_focus_group = Some(group.to_string());
    Vec::new()
}

/// The `kind` of a board item's reference entry.
pub const BOARD_REFERENCE_KIND: &str = "board";

/// What a board pill says on hover.
pub const SHOW_ON_BOARD: &str = "Show on the board";

/// What a board pill says on hover when its card has left the board (it draws dimmed).
pub const BOARD_ITEM_GONE: &str = "No longer on the board";

/// The item number of a board link's destination, `board:B4` (what a card's click puts in the chat
/// box, [`insert_reference`]). `board:W4` names the same item (W4 and B4 are one item): the Work
/// panel's menu wrote that form before 2026-11-25 and messages sent then still carry it.
pub fn board_item(href: &str) -> Option<u64> {
    let number = crate::transcript::jsstr::js_trim(href)
        .strip_prefix("board:")?
        .strip_prefix(['B', 'b', 'W', 'w'])?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse().ok().filter(|item| *item > 0)
}

/// A Markdown link to a board item as a `board` reference: the board's icon and the link's text
/// (the item's title when a card put it there) in a pill, which shows the item on the board.
///
/// The renderers draw it as the board's own tinted chip, and on a chat with a board they read
/// its label from the board's `itemTitles` under `item` (the card's title now), or draw it dimmed
/// with `goneTitle` as its tooltip when the board no longer has it (CDXC:Coordinators 2026-11-08
/// on `board_value` in server/src/coordinators/board.rs). The look is
/// `board_mention_link` in apps/desktop/src/app/native_chat/markdown_links.rs and the phone's
/// `SessionPill.tsx`.
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User, of a card click that left `[Release 10.47.0](board:B8)` as raw text in the chat box while
/// a thread's card left a pill: "why does this not show as a pill?". A board item's link is a pill
/// wherever a session mention is one: in the chat box, in the sent message and in the transcript,
/// with the board's icon, and a click on a sent one opens the board scrolled to that item.
pub fn board_reference(href: &str, label: &str) -> Option<Value> {
    let item = board_item(href)?;
    Some(json!({
        "href": href,
        "sourceLabel": label,
        "label": crate::transcript::session_mentions::pill_label(label),
        "title": SHOW_ON_BOARD,
        "goneTitle": BOARD_ITEM_GONE,
        "kind": BOARD_REFERENCE_KIND,
        "item": format!("B{item}"),
    }))
}

/// A board pill was clicked: the board opens at item `item`. Its group unfolds and shows every
/// row, so the list has the card to scroll to; an item the chat's board does not have (gone, or a
/// chat with no board) is said in a toast instead.
pub fn show_item(state: &mut ChatState, item: u64) -> Vec<crate::effect::Effect> {
    let reference = format!("B{item}");
    let group = state
        .session
        .coordinator_threads
        .as_deref()
        .and_then(|threads| threads.get("board"))
        .and_then(|board| board.get("groups"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find_map(|group| {
            group["rows"]
                .as_array()?
                .iter()
                .find(|row| text(row, "kind") == "item" && text(row, "ref") == reference)
                .map(|row| (text(group, "id").to_string(), text(row, "key").to_string()))
        });
    let Some((group, key)) = group else {
        return vec![crate::effect::Effect::Toast {
            level: "info".to_string(),
            message: "That item isn't on this board any more.".to_string(),
        }];
    };
    let panels = &mut state.extras.panels;
    if folded_by_default(&group) != panels.board_toggled.contains(&group) {
        // Folded: open it.
        toggle(&mut panels.board_toggled, &group);
    }
    open_agent_fold(panels, &group);
    panels.board_expanded.insert(group);
    // The card opens too, so the pill shows what it names.
    let card = format!("{CARD_KEY_PREFIX}{key}");
    if !panels.board_toggled.contains(&card) {
        toggle(&mut panels.board_toggled, &card);
    }
    let seq = panels.board_focus.as_ref().map_or(0, |(_, seq)| *seq) + 1;
    panels.board_focus = Some((key, seq));
    panels.board_focus_group = None;
    Vec::new()
}
