//! What a click on a lane does, and a new chat in one.

use gpui::Window;

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Goes to a lane: its coordinator opens. A lane without one gets an empty chat instead, whose
    /// first message starts the coordinator.
    ///
    /// CDXC:Islands 2026-12-23 DECISION: User (Q11): a lane's row is its coordinator.
    pub(super) fn open_flow_lane(
        &mut self,
        lane: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.close_sidebar_extension_view(window, cx);
        let _ = self.go_to_flow_lane(lane, cx);
    }

    /// Opens a lane's coordinator, and returns its row's session, or an empty chat to start one.
    pub(crate) fn go_to_flow_lane(
        &mut self,
        lane: &str,
        cx: &mut gpui::Context<Self>,
    ) -> Option<String> {
        let list = self.gx_store_flow_list()?;
        let coordinator = list.lane(lane)?.coordinator.as_ref();
        let coordinator =
            coordinator.and_then(|chat| Some(chat.row.as_ref()?.sidebar_session_id.clone()));
        let Some(coordinator) = coordinator else {
            self.gx_store_start_flow_chat(lane, true, cx);
            return None;
        };
        let pending = ghostex_gx_core::SessionKey::parse_sidebar_session_id(&coordinator)
            .is_some_and(|key| ghostex_gx_core::is_pending_session_id(&key.session_id));
        if pending {
            return None;
        }
        self.open_flow_chat(&coordinator, cx);
        Some(coordinator)
    }

    pub(super) fn new_flow_chat(&mut self, lane: &str, cx: &mut gpui::Context<Self>) {
        self.gx_store_start_flow_chat(lane, false, cx);
    }
}
