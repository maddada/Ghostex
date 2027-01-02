//! Which rows of the sidebar are open as panes in Ghostex Flow, and the mark they carry.
//!
//! Classic fills the rows of its other panes (`SidebarAppearance::visible`), from the store's list
//! of what is on screen. A strip holds more than is on screen, so Flow says here what it has open
//! (islands/open_rows.rs).

use std::collections::HashSet;

use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};

use super::appearance::SidebarAppearance;
use super::model::{NativeSidebarGroup, NativeSidebarSession};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;

/// The rows with a pane in the strips, by the sidebar's ids. Empty in Classic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OpenInFlow {
    pub(crate) rows: HashSet<String>,
    /// The coordinators above them, which stand in for them while folded.
    pub(crate) above: HashSet<String>,
    /// The projects they are in, which stand in for them while folded.
    pub(crate) projects: HashSet<String>,
}

impl OpenInFlow {
    fn has(&self, row: &str) -> bool {
        self.rows.contains(row)
    }
}

impl GhostexGpuiApp {
    /// Whether this row's chat has a pane, or one below it that it hides while folded.
    pub(crate) fn sidebar_row_open(&self, session: &NativeSidebarSession) -> bool {
        let open = &self.native_sidebar.open_in_flow;
        open.has(&session.session_id)
            || super::threads::coordinator_fold_state(session) == Some(true)
                && open.above.contains(&session.session_id)
    }

    /// Whether a folded project hides a chat that has a pane.
    pub(crate) fn sidebar_project_hides_open(&self, group: &NativeSidebarGroup) -> bool {
        let open = &self.native_sidebar.open_in_flow;
        let holds = open.projects.contains(&group.group_id);
        group.collapsed && (holds || group.sessions.iter().any(|row| open.has(&row.session_id)))
    }
}

impl GhostexGpuiApp {
    /// The dot at the left edge of a row whose chat is open and not the one in front.
    ///
    /// CDXC:Islands 2027-01-01 DECISION:
    /// User, on the pictures of four looks for what is open in Flow: "make it just a smaller faded dot instead of a line but don't show this dot on the active session". It stands at the left edge, away from the status dots at the right, and moves nothing in the row.
    pub(super) fn open_in_flow_dot(
        &self,
        row: &str,
        appearance: &SidebarAppearance,
        cx: &gpui::App,
    ) -> AnyElement {
        const SIZE: f32 = 4.0;
        // What the pointer can rest on, up to the row's icon.
        const REACH: f32 = 14.0;
        let scale = appearance.scale;
        let middle = super::session_list::SESSION_HEIGHT / 2.0;
        let dot = div()
            .w(px((1.0 + SIZE) * scale))
            .h(px(REACH * scale))
            .pl(px(1.0 * scale))
            .flex()
            .items_center()
            .child(
                div()
                    .size(px(SIZE * scale))
                    .rounded_full()
                    .bg(gpui::Hsla::from(chrome_ink()).opacity(0.42)),
            )
            .into_any_element();
        div()
            .absolute()
            .left_0()
            .top(px((middle - REACH / 2.0) * scale))
            .child(self.dot_with_placed_tooltip(
                format!("native-open-in-flow-{row}"),
                dot,
                ghostex_i18n::tr("Open in Flow").to_string(),
                gpui_component::tooltip::ManagedTooltipPlacement::BelowRight,
                appearance,
                cx,
            ))
            .into_any_element()
    }
}
