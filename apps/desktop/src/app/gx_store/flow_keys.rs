//! The keys that go from chat to chat in Ghostex Flow. Chat 1 to 9 and project 1 to 9 are Classic's
//! (sidebar_session_slot.rs, sidebar_slot_jump.rs).

use ghostex_gx_core::SessionKey;
use ghostex_gx_core::protocol::LifecycleState;

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// The next and previous chat keys go through the chats that are open.
    pub(super) fn gx_store_walk_flow_chats(
        &mut self,
        reverse: bool,
        skip_sleeping: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let sleeps = |app: &Self, session: &SessionKey| {
            let row = app.gx_store.core.presentation().session(session);
            row.is_some_and(|row| row.lifecycle_state == LifecycleState::Sleeping)
        };
        self.islands_walk_chats(
            reverse,
            |app, session| skip_sleeping && sleeps(app, session),
            cx,
        );
    }
}
