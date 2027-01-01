//! Which rows of the bell stop the user's work, and so count in its number.
//!
//! CDXC:Notifications 2026-12-28 DECISION:
//! User: "In notifications up here I feel these are useless, it's the same as the dots in the
//! sidebar. What do you think about not making the notifications show a dot with number unless
//! it's something blocker or account almost run out or something like that?" On the page "The
//! bell: only what really needs you" they picked `number` (Q3342): the number counts only what
//! blocks, and everything else stays in the list, looking read and without a number. What counts:
//! an agent that waits for a permission or an answer, is stuck or stopped on an error; work marked
//! as blocked; a message that was not sent; a limit running low with no account to take over, or
//! every account at its limit; an account signed out; a banked reset lost within a day; a disk
//! almost full or little memory; the security log's notices; and two rows the bell didn't have, a
//! failed update and a computer that can't be reached (standing_still.rs). The desktop and phone
//! notifications stay as they are (`as-they-are`, Q3343), so a row's `read` says what it always
//! said and only `blocks` is new. This narrows the 2026-11-08 decision in packages/gx-core/src/notification_feed.rs
//! (the bell and its list must match): a row that doesn't count is listed under READ.
//! SEE-ALSO: packages/gx-core/src/notification_feed.rs (`counts_in_bell`, the clients' side).

use super::store::*;

/// The `attentionEventId` (never sent to clients) of a row whose kind alone doesn't say that it
/// blocks: a chat out of usage, a reset in its last day.
pub(crate) const BLOCKS_MARK: &str = "blocks";
/// [`NEVER_MUTED_MARK`] on a row that blocks: an account that is signed out.
pub(crate) const NEVER_MUTED_BLOCKS_MARK: &str = "never-muted:blocks";
/// A worker's question its work stands still for; without it, the question can wait.
pub(crate) const WORKER_ASK_HOLDS_PREFIX: &str = "worker-ask:holds:";
/// Ghostex's question about a banked reset in its last day.
pub(crate) const RESET_ASK_LAST_DAY_PREFIX: &str = "worker-ask:reset:last-day:";

/// Whether a row counts, from what is stored about it. An open approval counts whatever its row is.
pub(crate) fn row_blocks(kind: &str, session_id: &str, event: &str) -> bool {
    if event == BLOCKS_MARK || event == NEVER_MUTED_BLOCKS_MARK {
        return true;
    }
    match kind {
        NOTIFICATION_FEED_KIND_NEEDS_INPUT => {
            !event.starts_with(WORKER_ASK_NOTIFICATION_PREFIX)
                || event.starts_with(WORKER_ASK_HOLDS_PREFIX)
                || event.starts_with(OWNER_ASK_NOTIFICATION_PREFIX)
                || event.starts_with(STUCK_WORKER_NOTIFICATION_PREFIX)
                || event.starts_with(RESET_ASK_LAST_DAY_PREFIX)
        }
        NOTIFICATION_FEED_KIND_FAILED
        | NOTIFICATION_FEED_KIND_SEND_FAILED
        | NOTIFICATION_FEED_KIND_COMPUTER_LOAD => true,
        // The other rows under this kind are about a settings file, not about someone getting in.
        NOTIFICATION_FEED_KIND_SECURITY => session_id
            .strip_prefix(SECURITY_NOTIFICATION_SESSION_PREFIX)
            .is_some_and(|entry| {
                entry.parse::<u64>().is_ok()
                    || session_id == crate::audit::CHAIN_NOTIFICATION_SESSION_ID
            }),
        // The low-space notice; what a cleanup freed has a kind of its own.
        NOTIFICATION_FEED_KIND_CUSTOM => {
            session_id.starts_with(STORAGE_NOTIFICATION_SESSION_PREFIX)
        }
        _ => false,
    }
}
