//! What the Inbox's section buttons and menu rows do, said on hover: in the Inbox above the chat
//! box and in the Inbox of every project, so both use the same words.
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User, of Mark all as read and Dismiss all in Pings: "I want hovering on them to give me this
//! explanation, please". Each says what happens when it is picked, never its name again.
//! SEE-ALSO: the phone has no hover; its menu rows show the same words as a second line
//! (src/chat/native/cards/InboxPings.tsx, and `InboxCopy.dismissAllNote` in src/copy.ts).

/// Mark all as read on Pings: they are dimmed and leave the count.
pub const PINGS_READ: &str = "They stay here, but no longer count as new. Answer them later.";

/// Dismiss all on Pings (`inbox_dismiss_all::stays` says which ones stay).
pub const PINGS_DISMISS: &str =
    "They go away without an answer, except permissions and secrets. You can undo it.";

/// Mark all seen on Review (`inbox_review::mark_all_seen`).
pub const REVIEW_SEEN: &str =
    "They leave this list, and no agent starts anything. You can undo it.";

/// Merge everything on Pings, with how many it is (`inbox_dismiss_all::merge_of`).
pub fn pings_merge(count: usize) -> String {
    match count {
        1 => "Tells the agent to merge the 1 that waits for your yes. You can undo it.".to_string(),
        count => format!(
            "Tells the agents to merge the {count} that wait for your yes. You can undo it."
        ),
    }
}

/// Clear all on Finished.
pub const FINISHED_CLEAR: &str =
    "They leave this list, but stay in the chat's Recent for a day. You can undo it.";

/// Restore on a done item of Catch up's list (W1073), and why one has none.
pub const RESTORE: &str = "Put it back in your Inbox, unread";
/// [`RESTORE`] on the icon button of a hovered row, which shows no word of its own.
///
/// CDXC:Inbox 2026-12-26 DECISION:
/// User, of the hovered done rows: "make restore just an icon button please not a whole word fam". The key stands in the tip only on the row that is open, the one it works on.
pub const RESTORE_ICON: &str = "Restore: put it back in your Inbox, unread";
/// Take back answer, on an answered page (page_menu.rs).
pub const TAKE_BACK: &str =
    "Change your answer and send it again. The agent isn't told until you do.";
/// [`TAKE_BACK`] on the icon button of a hovered row.
pub const TAKE_BACK_ICON: &str =
    "Take back answer: change it and send it again. The agent isn't told until you do.";
/// Put answer back, the same page's way back.
pub const PUT_BACK: &str = "Your answer counts again as it was. The agent isn't told anything.";
/// What the open item says of an answered page.
pub const ANSWERED_PAGE: &str =
    "Your answer was sent. Take it back to change it and send it again.";

/// Whether `command` takes an answer back instead of putting its item back in the Inbox.
pub fn takes_back(command: &serde_json::Value) -> bool {
    command["type"] == "takeBackAnswer"
}

/// The words of a done row's button that runs `command`, for a screen reader.
pub fn restore_label(command: &serde_json::Value) -> &'static str {
    if takes_back(command) {
        "Take back answer"
    } else {
        "Restore"
    }
}

/// What [`restore_label`] does, beside its words.
pub fn restore_hint(command: &serde_json::Value) -> &'static str {
    if takes_back(command) {
        TAKE_BACK
    } else {
        RESTORE
    }
}

/// [`restore_label`]'s button on hover when it is an icon.
pub fn restore_tip(command: &serde_json::Value) -> &'static str {
    if takes_back(command) {
        TAKE_BACK_ICON
    } else {
        RESTORE_ICON
    }
}
pub const DONE: &str = "It is done. Restore puts it back in your Inbox, unread.";
pub const STAYS_APPROVED: &str = "You said to merge it and the agent was told, so it stays done.";
pub const STAYS_ANSWERED: &str = "Your answer was sent, so it stays done.";
/// [`STAYS_ANSWERED`] with what was answered, when it is known.
pub fn stays_answered(answer: &str) -> String {
    if answer.is_empty() {
        return STAYS_ANSWERED.to_string();
    }
    format!("Your answer: {answer}. It was sent, so it stays done.")
}
pub const STAYS_CLOSED: &str = "It is closed, so it stays done.";

/// Queue all on Suggestions (`suggestion_queue::queue_all`).
pub const SUGGESTIONS_QUEUE: &str =
    "Each one waits in the queue at the chat box and goes to the agent on its own, one after the other. You can undo it.";

/// Dismiss all on Suggestions (server/src/session_needs_you/suggestions.rs keeps them away).
pub const SUGGESTIONS_DISMISS: &str =
    "They leave this list, and agents don't send them again. You can undo it.";

/// Remove all answers not sent: each belongs to a chat that was deleted, so no agent waits for it.
pub const ANSWERS_REMOVE: &str =
    "They leave your Inbox for good. Their chats are deleted, so no agent waits for them. You can undo it.";
