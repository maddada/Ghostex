//! Wakes the coordinator lists when a thread's card changes.
//!
//! CDXC:Coordinators 2026-12-24 WHY: a coordinator's chat, pill, Inbox and board were rebuilt only on the supervisor's next pass, so an approval Autopilot had already answered still offered Allow and Deny there for seconds. A changed card wakes that pass at once; its clock stays for everything else.
//! SEE-ALSO: server/src/server/coordinator_runtime/ and coordinator_remote_runtime.rs (the passes).

use std::sync::{Mutex, PoisonError};

use serde_json::Value;
use tokio::sync::Notify;

use super::records::SessionKey;
use super::relay::{local_key, show_card, RelayKey};
use super::state::TurnAfterCard;
use crate::server::AppState;

static CARD_CHANGED: Notify = Notify::const_new();

/// A thread's card was stored, replaced or cleared, here or on another computer.
pub(crate) fn thread_card_changed() {
    // A card read from another computer is in no table the panels' skip check looks at.
    super::panel::mark_coordinator_panels_dirty();
    CARD_CHANGED.notify_one();
}

/// [`thread_card_changed`] for a thread here, by its session's row as just stored: every list
/// follows now, before the pass has run (`with_current_cards` in panel.rs).
pub(crate) fn session_card_changed(state: &AppState, session: &Value) {
    if super::screen_questions::reads_screen_first(state, session) {
        return;
    }
    show_session(state, &super::state::session_key(session));
    thread_card_changed();
}

pub(super) fn stored_session(state: &AppState, thread: &SessionKey) -> Option<Value> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&thread.0, &thread.1)
        .ok()?
}

/// The lists follow what the thread asks now; `false` when it is nothing to them. Its row is read
/// here, one at a time: whoever stored it can be late, and a card that came since must not end by
/// the row before it.
pub(super) fn show_session(state: &AppState, thread: &SessionKey) -> bool {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let thread_key = local_key(thread);
    let news = {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        stored_session(state, thread).is_some_and(|session| {
            let (card, turn) = super::remote_relay::card_and_turn(&session);
            // With its reason, as the pass lists it.
            let card = card.map(|card| super::relay::with_why(&state.paths, &session, card));
            show_card(&thread_key, card.as_ref(), turn)
        })
    };
    // Not while the others wait: sending can wait for a pass that holds the panels.
    if news {
        send_lists(state, &thread_key);
    }
    news
}

/// A session's row changed: after a thread's card has ended the lists follow its turn, which can end
/// or begin again before a pass reads the row.
pub(crate) fn follow_turn(state: &AppState, project_id: &str, session_id: &str) {
    let thread = (project_id.to_string(), session_id.to_string());
    if super::relay::is_ahead_of_pass(&local_key(&thread)) {
        show_session(state, &thread);
    }
}

/// [`show_session`] for a thread on another computer, by what that computer just answered about it,
/// or by `None` once it is known to wait on nothing (`works`: because its agent works).
pub(crate) fn remote_thread_read_arrived(
    state: &AppState,
    thread: &RelayKey,
    read: Option<Value>,
    works: bool,
) {
    let card = (read.as_ref()).and_then(|read| read.get("card").filter(|card| card.is_object()));
    let card = card.cloned();
    let said = (read.as_ref()).map_or(TurnAfterCard::Unknown, TurnAfterCard::of_read);
    let turn = match said {
        TurnAfterCard::Unknown if works => TurnAfterCard::Works,
        said => said,
    };
    // First: a pass that starts after this must not find the old card in the last read.
    super::note_remote_thread_read(thread, read);
    if show_card(thread, card.as_ref(), turn) {
        send_lists(state, thread);
    }
}

fn send_lists(state: &AppState, thread: &RelayKey) {
    crate::inbox_list::hurry();
    publish_lists(state, thread);
}

/// Sends the chats that list a card of `thread` as they are now. A pass can hold the lists for a
/// while, and the caller may be a hook the agent waits for or a press on its way back.
pub(super) fn publish_lists(state: &AppState, thread: &RelayKey) {
    let (state, project, session) = (state.clone(), thread.1.clone(), thread.2.clone());
    let publish = move || super::republish_relaying_coordinators(&state, &project, &session);
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => drop(runtime.spawn_blocking(publish)),
        Err(_) => publish(),
    }
}

/// Waits for the next [`thread_card_changed`], or returns at once for one nobody took yet.
pub(crate) async fn thread_card_change() {
    CARD_CHANGED.notified().await;
}
