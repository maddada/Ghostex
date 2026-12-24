//! The keys that go from chat to chat in Ghostex Flow: the next and previous open one, and chat 1 to
//! 9 and lane 1 to 9 of the sidebar (Classic's Jump to Project keys).

use ghostex_gx_core::SessionKey;
use ghostex_gx_core::flow_lanes::flow_lane_of_group;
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

    /// Opens the chat of the `number`th row that is one.
    pub(super) fn gx_store_run_flow_chat_slot(
        &mut self,
        number: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        let lanes = self.gx_store.sidebar_list.model().lanes_view();
        let number = u32::try_from(number).unwrap_or(u32::MAX);
        let chat = lanes.and_then(|lanes| ghostex_gx_core::session_slot_plan(lanes, number));
        if let Some(chat) = chat {
            self.gx_store_go_to_flow_row(&chat.target_session_id, cx);
        }
    }

    /// The `number`th lane of the sidebar.
    pub(crate) fn gx_store_flow_lane_slot(&self, number: usize) -> Option<String> {
        let lanes = self.gx_store.sidebar_list.model().lanes_view()?;
        let mut lanes = lanes.groups.iter().filter_map(|group| {
            let lane = flow_lane_of_group(&group.core.group_id);
            lane.map(str::to_string)
        });
        lanes.nth(number.checked_sub(1)?)
    }

    /// Goes to the `number`th lane, as a click on its row does.
    pub(super) fn gx_store_run_flow_lane_slot(
        &mut self,
        number: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(lane) = self.gx_store_flow_lane_slot(number) {
            let _ = self.go_to_flow_lane(&lane, cx);
        }
    }

    fn gx_store_go_to_flow_row(&mut self, sidebar_session_id: &str, cx: &mut gpui::Context<Self>) {
        self.open_flow_chat(sidebar_session_id, cx);
        self.gx_store_reveal_walk_row(sidebar_session_id);
        cx.notify();
    }
}
