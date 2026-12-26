//! The "New pane" row above the Inbox while the window shows Ghostex Flow.
//!
//! CDXC:Islands 2026-12-25 WHY:
//! The sidebar is Classic's in both windows (mod.rs), but New pane is Flow's only way to Files, Changes, the Board and Automate, also in a project with nothing open. So its row stays where it was until the user has picked where it goes with Start, Open and Commit: "i dont like that we're bringing back the strip at the top", about a row over the panes that held them.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
};

use crate::GhostexGpuiApp;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::top_rows::top_row_in_sidebar;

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
        let insets = self.native_sidebar_side_insets(appearance.scale);
        let label = ghostex_i18n::tr("New pane");
        let row = self.top_row(appearance);
        let button = row
            .button(
                "native-flow-new-pane",
                "titlebar/column-insert-right.svg",
                false,
            )
            .role(gpui::Role::Button)
            .aria_label(label)
            .child(row.label(label).text_ellipsis())
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                app.islands_open_new_pane(cx);
            }))
            .map(|row| {
                self.sidebar_focus_stop(row, NEW_PANE_STOP, SidebarStopPlace::Fixed, appearance, cx)
            });
        Some(top_row_in_sidebar(insets, row.line().child(button)).into_any_element())
    }
}
