//! Delete, under Close in a chat's menu: which rows offer it, and what its row asks.
//!
//! CDXC:ContextMenus 2026-12-31 DECISION:
//! User (GitHub #3529): "please make it i need to click twice and we need to have undo in the toast". The first click turns the row into its question in the same place (crate::confirm_in_place), whatever Confirm before closing says; the second one deletes.
//!
//! CDXC:ContextMenus 2026-12-31 WHY:
//! The question says what else happens, because the row is the only thing read before the click: a chat at work is stopped, a coordinator's threads stay.
//! SEE-ALSO: server/src/server/session_delete_http.rs (what goes, what stays, and which chats can't be deleted), apps/desktop/src/app/native_sidebar/delete_chat.rs (the toast with Undo).

use crate::core::Core;
use crate::overlay::is_pending_session_id;
use crate::sidebar_view::view::SessionRow;

use super::group::MenuGroup;

/// What the armed row reads for a chat at work, instead of "Are you sure?".
pub const STOPS_WORK: &str = "Stop it and delete?";
/// The same for a coordinator with open threads.
pub const THREADS_STAY: &str = "Delete? Its threads stay";
/// The same for a coordinator that is at work itself.
pub const STOPS_WORK_THREADS_STAY: &str = "Stop and delete? Threads stay";

/// Delete on one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeleteOffer {
    /// The question, when it says more than "Are you sure?".
    pub question: Option<&'static str>,
}

/// Whether `row` offers Delete now. A chat of a computer that is away or older has none: it could
/// not be brought back.
pub(crate) fn delete_offer(
    core: &Core,
    row: &SessionRow,
    group: &MenuGroup<'_>,
) -> Option<DeleteOffer> {
    let key = row.key.as_ref()?;
    let loaded = core.presentation().loaded_live(&key.machine)?;
    let session = loaded.server_session(&key.project_id, &key.session_id)?;
    let away = row.is_out_of_reach.unwrap_or(group.is_stale);
    // Ghostex itself goes on with these, or they have a way of their own to go.
    let kept = row.is_browser
        || row.is_plain_terminal
        || row.is_draft
        || row.is_chief
        || row.is_autopilot_supervisor
        || row.is_main_coordinator
        || row.is_computers_main
        || row.claude_cloud.is_some()
        || row.menu_facts.is_side_chat
        || session.is_flow_chat
        || session.gbots_chat.is_some()
        || is_pending_session_id(&key.session_id);
    let can = loaded
        .capabilities
        .as_ref()
        .is_some_and(|capabilities| capabilities.delete_session);
    if away || kept || !can {
        return None;
    }
    let works = row.activity == "working" || row.has_background_work;
    let leads =
        row.is_coordinator && crate::sidebar_actions::coordinator_has_open_threads(core, key);
    let question = match (works, leads) {
        (false, false) => None,
        (true, false) => Some(STOPS_WORK),
        (false, true) => Some(THREADS_STAY),
        (true, true) => Some(STOPS_WORK_THREADS_STAY),
    };
    Some(DeleteOffer { question })
}
