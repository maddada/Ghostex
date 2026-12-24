//! What stands above the list: New chat, New pane, the Inbox, the Space row, New lane and the chat with Flow.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::{h_flex, v_flex};

use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar_svg_icon;
use crate::app::native_sidebar::appearance::{SIDEBAR_ROW_RADIUS, SidebarAppearance};
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::model::NativeSidebarSnapshot;
use crate::app::native_sidebar::new_session_row::new_session_button_shown;
use crate::app::native_sidebar::selectors::{
    SIDEBAR_INBOX_ROW_GAP, SIDEBAR_TOP_LIST_GAP, SIDEBAR_TOP_ROW_GAP,
};
use crate::app::native_sidebar::session_list::{SESSION_HEIGHT, SESSION_INSET_X};

const NEW_PANE_STOP: &str = "flow-new-pane";

impl GhostexGpuiApp {
    pub(in crate::app::native_sidebar) fn render_native_flow_header(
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
            .child(self.render_flow_new_pane_row(appearance, cx))
            .child(gap(SIDEBAR_INBOX_ROW_GAP))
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

    /// The "New pane" button at the top of the Flow sidebar (Q99 A, Q100 B, Q102).
    fn render_flow_new_pane_row(
        &mut self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let list =
            crate::app::native_sidebar::render::native_sidebar_list_insets(insets, false, scale);
        let label = ghostex_i18n::tr("New pane");
        let row = h_flex()
            .id("native-flow-new-pane")
            .role(gpui::Role::Button)
            .aria_label(label)
            .h(px(SESSION_HEIGHT * scale))
            .pl(px(5.0 * scale))
            .pr(px(6.0 * scale))
            .gap(px(6.0 * scale))
            .rounded(px(SIDEBAR_ROW_RADIUS * scale))
            .font_weight(FontWeight::LIGHT)
            .text_color(appearance.muted)
            .hover(|row| row.bg(appearance.session_hover))
            .child(
                div()
                    .size(px(15.0 * scale))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(titlebar_svg_icon(
                        "titlebar/layout-board-split.svg",
                        14.0 * scale,
                        appearance.muted,
                    )),
            )
            .child(label)
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                app.islands_open_new_pane(cx);
            }))
            .map(|row| {
                self.sidebar_focus_stop(row, NEW_PANE_STOP, SidebarStopPlace::Fixed, appearance, cx)
            });
        div()
            .w_full()
            .flex_shrink_0()
            .pl(px(list.left + SESSION_INSET_X * scale))
            .pr(px(list.right + SESSION_INSET_X * scale))
            .child(row)
            .into_any_element()
    }
}
