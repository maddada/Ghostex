//! The colours and glyphs of groups, tags and chips.

use super::*;

/// Each group's icon and colour: the sidebar's question pink, approval red and working amber, so a
/// row reads as its sidebar dot does.
pub(in crate::app::native_chat) fn group_look(group: &str) -> (&'static str, Option<u32>) {
    match group {
        "needs" => (
            "titlebar/circle-dot.svg",
            Some(crate::app::native_sidebar::status::QUESTION_COLOR),
        ),
        "blocked" => (
            "titlebar/circle-minus-filled.svg",
            Some(crate::app::native_sidebar::status::APPROVAL_COLOR),
        ),
        // On hold / Waiting: a pause in a calm blue-grey, never the red of Blocked (Q4781 C).
        "hold" => ("titlebar/player-pause.svg", Some(HOLD_COLOR)),
        "moving" => (
            "titlebar/circle-half.svg",
            Some(crate::app::native_sidebar::status::WORKING_COLOR),
        ),
        // Finished / Done: outline green circle-check (Q4775 B).
        "done" => ("titlebar/circle-check.svg", Some(GOOD_COLOR)),
        // Idle / Later / Removed: distinct muted icons (Q4782 A).
        "idle" => ("titlebar/circle-dashed.svg", None),
        "later" => ("titlebar/calendar-clock.svg", None),
        "removed" => ("titlebar/circle-off.svg", None),
        // Backlog.
        "ideas" => ("titlebar/archive.svg", None),
        _ => ("titlebar/circle-dashed.svg", None),
    }
}

const GOOD_COLOR: u32 = 0x2fa865;
const HELD_COLOR: u32 = 0x8b78f0;
/// On hold's colour, a calm blue-grey (the phone's `GROUP_COLOR.hold`).
const HOLD_COLOR: u32 = 0x7fa1c4;

/// A tag's tint (`BoardTag::tone`), or `None` for the muted chip.
pub(in crate::app::native_chat) fn tone_color(tone: &str) -> Option<u32> {
    match tone {
        "question" => Some(crate::app::native_sidebar::status::QUESTION_COLOR),
        "bad" => Some(crate::app::native_sidebar::status::APPROVAL_COLOR),
        "running" | "warn" => Some(crate::app::native_sidebar::status::WORKING_COLOR),
        "good" => Some(GOOD_COLOR),
        "hold" => Some(HOLD_COLOR),
        "held" | "merged" => Some(HELD_COLOR),
        "closed" => Some(0x8a8f98),
        _ => None,
    }
}

/// A chip's icon by what it links to.
/// Whether a board action leaves the board for a chat: a thread's chat, or a question or page
/// (`jumpToQuestion`, or the question link a card's chip carries).
pub(super) fn board_action_jumps(action: &Value) -> bool {
    match action["type"].as_str() {
        // `openResource`: a card's form or page (gx-chat-core `go`, its Open). `showInChat`: a
        // card's Show in chat or Jump to context, the reply that asked it.
        Some("jumpToQuestion" | "openCoordinatorThread" | "openResource" | "showInChat") => true,
        Some("openMarkdownLink") => action["href"].as_str().is_some_and(|href| {
            href.starts_with(ghostex_gx_chat_core::transcript::open_questions::QUESTION_LINK_PREFIX)
        }),
        _ => false,
    }
}

pub(super) fn chip_icon(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "pr" => "titlebar/git-pull-request.svg",
        "issue" => "titlebar/brand-github.svg",
        "linear" => "titlebar/brand-linear.svg",
        "branch" => "titlebar/git-branch.svg",
        "link" => "titlebar/link.svg",
        "question" => "titlebar/help-circle.svg",
        // A work item's chips (gx-chat-core work_panel.rs).
        "usageLimit" => "titlebar/clock.svg",
        "owner" => "titlebar/user.svg",
        "steps" => "titlebar/checklist.svg",
        // Q634, Q636, Q637, Q638 Option A neutral pills.
        "overdue" | "waitTarget" | "recheck" => "titlebar/clock.svg",
        "repeat" => "titlebar/refresh.svg",
        "askedBefore" => "titlebar/history.svg",
        "asks" => "titlebar/list-check.svg",
        "children" => "titlebar/list-details.svg",
        "livePage" => "titlebar/file-text.svg",
        _ => return None,
    })
}

/// The fill of a group a dragged card is over.
pub(super) fn p_drop(p: &ChatAppearance) -> gpui::Hsla {
    p.foreground.opacity(0.06)
}

/// A `#rrggbb` colour (a user tag's), or `None`.
pub(super) fn hex_color(hex: &str) -> Option<gpui::Hsla> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    u32::from_str_radix(digits, 16)
        .ok()
        .map(|color| rgb(color).into())
}

/// A card's answers with Reply after them when it offers both (work_actions.rs `reply_answer`):
/// locked once one is given, showing the words once a reply was sent from here (`replied`).
pub(super) fn with_reply(row: &Value, answers: &[Value]) -> Vec<Value> {
    let mut all = answers.to_vec();
    let reply = &row["actions"]["reply"];
    if !answers.is_empty() && reply.is_object() {
        let locked = answers.iter().any(|answer| answer["locked"] == true);
        all.push(NativeChatView::reply_answer(
            reply,
            &text(row, "replied"),
            locked,
        ));
    }
    all
}

/// A request's pieces with the quote marks its plain words get.
pub(super) fn quoted(pieces: &Value) -> Value {
    let mut quoted = vec![serde_json::json!({ "text": "\"" })];
    quoted.extend(pieces.as_array().into_iter().flatten().cloned());
    quoted.push(serde_json::json!({ "text": "\"" }));
    Value::Array(quoted)
}
