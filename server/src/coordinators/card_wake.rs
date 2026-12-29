//! Wakes the coordinator lists when a thread's card changes.
//!
//! CDXC:Coordinators 2026-12-24 WHY: a coordinator's chat, pill, Inbox and board were rebuilt only on the supervisor's next pass, so an approval Autopilot had already answered still offered Allow and Deny there for seconds. A changed card wakes that pass at once; its clock stays for everything else.
//! SEE-ALSO: server/src/server/coordinator_runtime/ and coordinator_remote_runtime.rs (the passes).

use serde_json::Value;
use tokio::sync::Notify;

use super::relay::{end_card, local_key, relay_card, RelayKey};
use crate::server::AppState;

static CARD_CHANGED: Notify = Notify::const_new();

/// A thread's card was stored, replaced or cleared, here or on another computer.
pub(crate) fn thread_card_changed() {
    // A card read from another computer is in no table the panels' skip check looks at.
    super::panel::mark_coordinator_panels_dirty();
    CARD_CHANGED.notify_one();
}

/// [`thread_card_changed`] for a thread here, by its session's row as just stored: the card it no
/// longer asks leaves every list now, before the pass has run.
pub(crate) fn session_card_changed(state: &AppState, session: &Value) {
    let text = |key: &str| session[key].as_str().unwrap_or_default().to_string();
    let thread = local_key(&(text("projectId"), text("sessionId")));
    end_replaced_card(state, &thread, relay_card(session).as_ref());
    thread_card_changed();
}

/// The same for a thread on another computer, by what that computer just answered about it.
pub(crate) fn remote_thread_read_arrived(state: &AppState, thread: &RelayKey, read: Value) {
    let card = read["card"].clone();
    // First: a pass that starts after the end must not find the ended card in the last read.
    super::note_remote_thread_read(thread, Some(read));
    end_replaced_card(state, thread, Some(&card));
}

/// Ends the card `thread` showed when `card` is the one it shows now, and tells the lists.
fn end_replaced_card(state: &AppState, thread: &RelayKey, card: Option<&Value>) {
    if end_card(thread, card.and_then(|card| card["key"].as_str())) {
        super::republish_relaying_coordinators(state, &thread.1, &thread.2);
        crate::inbox_list::hurry();
    }
}

/// Waits for the next [`thread_card_changed`], or returns at once for one nobody took yet.
pub(crate) async fn thread_card_change() {
    CARD_CHANGED.notified().await;
}
