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

/// Approve all on Review (`inbox_review::approve_command`).
pub const REVIEW_APPROVE: &str =
    "Tells the agents to go ahead and merge what still waits. You can undo it.";

/// Mark seen, or Clear all, on Finished.
pub const FINISHED_CLEAR: &str =
    "They leave this list, but stay in the chat's Recent for a day. You can undo it.";

/// Restore on a done item of Catch up's list (W1073), and why one has none.
pub const RESTORE: &str = "Put it back in your Inbox, unread";
/// [`RESTORE`] on the icon button of a hovered row, which shows no word of its own.
///
/// CDXC:Inbox 2026-12-26 DECISION:
/// User, of the hovered done rows: "make restore just an icon button please not a whole word fam". The key stands in the tip only on the row that is open, the one it works on.
pub const RESTORE_ICON: &str = "Restore: put it back in your Inbox, unread";
pub const DONE: &str = "It is done. Restore puts it back in your Inbox, unread.";
pub const STAYS_APPROVED: &str = "You approved it and the agent was told, so it stays done.";
pub const STAYS_ANSWERED: &str = "Your answer was sent, so it stays done.";
/// [`STAYS_ANSWERED`] with what was answered, when it is known.
pub fn stays_answered(answer: &str) -> String {
    if answer.is_empty() {
        return STAYS_ANSWERED.to_string();
    }
    format!("Your answer: {answer}. It was sent, so it stays done.")
}
pub const STAYS_CLOSED: &str = "It is closed, so it stays done.";

/// Dismiss all on Suggestions (server/src/session_needs_you/suggestions.rs keeps them away).
pub const SUGGESTIONS_DISMISS: &str =
    "They leave this list, and agents don't send them again. You can undo it.";

/// Remove all answers not sent: each belongs to a chat that was deleted, so no agent waits for it.
pub const ANSWERS_REMOVE: &str =
    "They leave your Inbox for good. Their chats are deleted, so no agent waits for them. You can undo it.";
