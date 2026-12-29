//! Wakes the coordinator lists when a thread's card changes.
//!
//! CDXC:Coordinators 2026-12-24 WHY: a coordinator's chat, pill, Inbox and board were rebuilt only on the supervisor's next pass, so an approval Autopilot had already answered still offered Allow and Deny there for seconds. A changed card wakes that pass at once; its clock stays for everything else.
//! SEE-ALSO: server/src/server/coordinator_runtime/ and coordinator_remote_runtime.rs (the passes).

use serde_json::Value;
use tokio::sync::Notify;

use super::relay::{local_key, relay_card, show_card, RelayKey};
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
    let text = |key: &str| session[key].as_str().unwrap_or_default().to_string();
    let thread = (text("projectId"), text("sessionId"));
    // Not when another card takes its place: a second subagent's request is stored while the first
    // one's prompt is still on the screen.
    if crate::agents::session_chat_prompt_setting(session).is_none() {
        super::state::note_card_over(&thread);
    }
    show(state, &local_key(&thread), relay_card(session).as_ref());
    thread_card_changed();
}

/// The same for a thread on another computer, by what that computer just answered about it, or by
/// `None` once it is known to wait on nothing.
pub(crate) fn remote_thread_read_arrived(state: &AppState, thread: &RelayKey, read: Option<Value>) {
    let card = (read.as_ref()).and_then(|read| read.get("card").filter(|card| card.is_object()));
    let card = card.cloned();
    // First: a pass that starts after this must not find the old card in the last read.
    super::note_remote_thread_read(thread, read);
    show(state, thread, card.as_ref());
}

fn show(state: &AppState, thread: &RelayKey, card: Option<&Value>) {
    if !show_card(thread, card) {
        return;
    }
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
