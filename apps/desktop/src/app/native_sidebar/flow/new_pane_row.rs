//! The "New pane" row above the Inbox while the window shows Ghostex Flow, and at its end an arrow
//! with a menu of the project's views (islands/new_pane_menu.rs).
//!
//! CDXC:Islands 2026-12-25 WHY:
//! The sidebar is Classic's in both windows (mod.rs), but New pane is Flow's only way to Files, Changes, the Board and Automate, also in a project with nothing open. So its row stays where it was until the user has picked where it goes with Start, Open and Commit: "i dont like that we're bringing back the strip at the top", about a row over the panes that held them.

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, StatefulInteractiveElement};

use crate::GhostexGpuiApp;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::top_rows::top_row_in_sidebar;

const NEW_PANE_STOP: &str = "flow-new-pane";
/// The arrow's focus stop, and what its menu is told apart by.
const MENU_STOP: &str = "flow-new-pane:menu";
/// The arrow's name, as the empty pane says it.
const MENU_LABEL: &str = "Open a view";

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
        let row = self.top_row(appearance, false);
        let button = row
            .button(
                "native-flow-new-pane",
                "titlebar/column-insert-right.svg",
                true,
            )
            .role(gpui::Role::Button)
            .aria_label(label)
            .child(row.label(label))
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                app.islands_open_new_pane(cx);
            }))
            .map(|row| {
                self.sidebar_focus_stop(row, NEW_PANE_STOP, SidebarStopPlace::Fixed, appearance, cx)
            });
        let arrow = self.top_row_menu_arrow(row, MENU_STOP, MENU_LABEL, cx, |app, cx| {
            app.new_pane_menu(cx)
        });
        let line = arrow.on_line(row.line().child(button));
        Some(top_row_in_sidebar(insets, line).into_any_element())
    }
}
