//! What stands above the list: New chat, the Inbox, the Space row, New lane and the chat with Flow.

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use gpui_component::v_flex;

use crate::GhostexGpuiApp;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::model::NativeSidebarSnapshot;
use crate::app::native_sidebar::new_session_row::new_session_button_shown;
use crate::app::native_sidebar::selectors::{
    SIDEBAR_INBOX_ROW_GAP, SIDEBAR_TOP_LIST_GAP, SIDEBAR_TOP_ROW_GAP,
};

impl GhostexGpuiApp {
    /// The header and the list, while the sidebar lists the lanes.
    pub(in crate::app::native_sidebar) fn render_native_flow(
        &mut self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        window: &gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<(AnyElement, AnyElement)> {
        if !self.flow_lanes_listed() {
            return None;
        }
        let header = self.render_native_flow_header(snapshot, appearance, window, cx);
        let leaving = self.native_sidebar.space_gesture.exiting_flow();
        let view = leaving.or(self.native_sidebar.flow.view.as_ref()).cloned();
        let list = match view {
            Some(view) => self.render_native_flow_list(view, &snapshot.hud, appearance, cx),
            None => div().into_any_element(),
        };
        Some((header, list))
    }

    fn render_native_flow_header(
        &mut self,
        snapshot: &NativeSidebarSnapshot,
        appearance: &SidebarAppearance,
        window: &gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let gap = |height: f32| div().h(px(height * appearance.scale)).flex_shrink_0();
        let spaces = self.render_native_sidebar_space_row(snapshot, appearance, false, cx);
        let space_gap = self.native_sidebar_space_row_gap();
        v_flex()
            .w_full()
            .flex_shrink_0()
            .when(new_session_button_shown(&snapshot.hud), |column| {
                column
                    .child(self.render_native_sidebar_new_session_row(appearance, window, cx))
                    .child(gap(SIDEBAR_INBOX_ROW_GAP))
            })
            .child(self.render_native_sidebar_inbox_row(appearance, cx))
            .children(
                spaces
                    .into_iter()
                    .flat_map(|row| [gap(space_gap).into_any_element(), row]),
            )
            .children(
                self.render_flow_space_panel(appearance, window, cx)
                    .map(|panel| div().relative().child(panel)),
            )
            .child(gap(SIDEBAR_TOP_ROW_GAP))
            .child(self.render_flow_new_lane_row(appearance, window, cx))
            .child(gap(SIDEBAR_TOP_LIST_GAP))
            .children(self.render_flow_agent_row(appearance, cx))
            .into_any_element()
    }
}
