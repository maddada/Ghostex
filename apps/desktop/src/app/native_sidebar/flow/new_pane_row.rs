//! The "New pane" row above the Inbox while the window shows Ghostex Flow.
//!
//! CDXC:Islands 2026-12-25 WHY:
//! The sidebar is Classic's in both windows (mod.rs), but New pane is Flow's only way to Files, Changes, the Board and Automate, also in a project with nothing open. So its row stays where it was until the user has picked where it goes with Start, Open and Commit: "i dont like that we're bringing back the strip at the top", about a row over the panes that held them.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::h_flex;

use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar_svg_icon;
use crate::app::native_sidebar::appearance::{SIDEBAR_ROW_RADIUS, SidebarAppearance};
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::session_list::{SESSION_HEIGHT, SESSION_INSET_X};

const NEW_PANE_STOP: &str = "flow-new-pane";

impl GhostexGpuiApp {
    pub(in crate::app::native_sidebar) fn render_flow_new_pane_row(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if !self.islands_on() {
            return None;
        }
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
        let row = div()
            .w_full()
            .flex_shrink_0()
            .pl(px(list.left + SESSION_INSET_X * scale))
            .pr(px(list.right + SESSION_INSET_X * scale))
            .child(row);
        Some(row.into_any_element())
    }
}
