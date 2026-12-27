//! Back and Forward in Flow: where the two buttons stand, and the panes that are stops of Flow's
//! trail besides its chats and terminals.
//!
//! CDXC:Navigation 2026-12-26 DECISION in packages/settings-catalog/src/pages/flow.rs: the user asked for Classic's buttons in Flow behind a switch, off by default.
//!
//! CDXC:Navigation 2026-12-26 WHY:
//! No row was added for them, since the user does not want the strip at the top back (bar_buttons.rs). They stand at the start of the sidebar's top row, which does not move when Back goes to another pane. While the sidebar is closed, or too narrow for them, they are at the start of the bar of the pane the user is in, where Classic's header has them.
//! SEE-ALSO: navigation_history/controller.rs (the walk), native_sidebar/navigation.rs and bar.rs (the two places).

use ghostex_gx_core::navigation_history::{
    NAVIGATION_PAGE_STOP, NAVIGATION_VIEW_STOP, NavigationHistoryEntry,
};
use ghostex_islands_core::ContentId;
use ghostex_settings_catalog::FLOW_BACK_FORWARD;
use gpui::Context;
use serde_json::Value;

use super::pages::PageKey;
use crate::GhostexGpuiApp;
use crate::app::model::BrowserTabId;
use crate::shared_settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackForwardPlace {
    Sidebar,
    Pane,
}

fn switched_on() -> bool {
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    settings
        .object()
        .get(FLOW_BACK_FORWARD)
        .and_then(Value::as_bool)
        == Some(true)
}

impl GhostexGpuiApp {
    pub(crate) fn flow_back_forward_on(&self) -> bool {
        self.islands_on() && switched_on()
    }

    /// Where Flow has the two buttons; `None` while it does not show them.
    pub(crate) fn flow_back_forward_place(&self) -> Option<BackForwardPlace> {
        if !self.flow_back_forward_on() {
            return None;
        }
        let docked = !self.sidebar_layout_collapsed();
        Some(
            match docked && self.docked_top_row_has_room_for_back_forward() {
                true => BackForwardPlace::Sidebar,
                false => BackForwardPlace::Pane,
            },
        )
    }

    /// The pane with the focus as a stop. A page or view is named by the id the saved layout keeps
    /// for it, so it is the same stop after a restart.
    pub(crate) fn islands_navigation_stop(&self) -> Option<NavigationHistoryEntry> {
        if let Some(session) = self.islands_focused_session() {
            return Some(NavigationHistoryEntry {
                project_id: session.project_key().to_workspace_project_id(),
                session_id: Some(session.to_sidebar_session_id()),
                ..Default::default()
            });
        }
        let contents = &self.islands.contents;
        let focused = self.islands.focused?;
        let (project_id, stop) = match contents.page(focused) {
            Some(page) => (
                page.project.clone(),
                format!("{NAVIGATION_PAGE_STOP}{}", page.tab.0),
            ),
            // Files and the like follow their strip's project, so the stop names none.
            None => (
                NAVIGATION_VIEW_STOP.to_string(),
                format!("{NAVIGATION_VIEW_STOP}{}", contents.view(focused)?.id),
            ),
        };
        Some(NavigationHistoryEntry {
            project_id,
            session_id: Some(stop),
            ..Default::default()
        })
    }

    /// Goes to the page or view a stop names. `None` when it names neither, `false` when that is
    /// closed.
    pub(crate) fn islands_go_to_pane_stop(
        &mut self,
        stop: &NavigationHistoryEntry,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let name = stop.session_id.as_deref()?;
        let pane = if let Some(tab) = name.strip_prefix(NAVIGATION_PAGE_STOP) {
            tab.parse().ok().and_then(|tab| {
                self.islands.contents.id_of_page(&PageKey {
                    project: stop.project_id.clone(),
                    tab: BrowserTabId(tab),
                })
            })
        } else {
            let view = name.strip_prefix(NAVIGATION_VIEW_STOP)?;
            view.parse()
                .ok()
                .and_then(|view| self.islands.contents.id_of_view(view))
        };
        let open = |pane: &ContentId| self.island_content(*pane, cx).is_some();
        let pane = pane.filter(open);
        if let Some(pane) = pane {
            self.islands_go_to(pane, cx);
        }
        Some(pane.is_some())
    }
}
