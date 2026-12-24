//! Wakes the coordinator lists when a thread's card changes.
//!
//! CDXC:Coordinators 2026-12-24 WHY: a coordinator's chat, pill, Inbox and board were rebuilt only on the supervisor's next pass, so an approval Autopilot had already answered still offered Allow and Deny there for seconds. A changed card wakes that pass at once; its clock stays for everything else.
//! SEE-ALSO: server/src/server/coordinator_runtime.rs and coordinator_remote_runtime.rs (the passes).

use tokio::sync::Notify;

static CARD_CHANGED: Notify = Notify::const_new();

/// A thread's card was stored, replaced or cleared, here or on another computer.
pub(crate) fn thread_card_changed() {
    // A card read from another computer is in no table the panels' skip check looks at.
    super::panel::mark_coordinator_panels_dirty();
    CARD_CHANGED.notify_one();
}

/// Waits for the next [`thread_card_changed`], or returns at once for one nobody took yet.
pub(crate) async fn thread_card_change() {
    CARD_CHANGED.notified().await;
}
