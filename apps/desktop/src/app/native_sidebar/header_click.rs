//! What a click on the header of a project or a GBot does: the first one goes there, and once it is
//! in view a click folds or unfolds it. Its chevron folds and unfolds right away.
//!
//! CDXC:Projects 2026-12-30 DECISION:
//! User (Q4034 note): "maybe we do the same for projects from now on too as default and have setting to revert / so clicking on a project always takes u to it's flow lane showing it as it was when u left it and u can click again to expand or u can click the chevron to just expand from beginning / Same for gbots first click focuses 2nd click expands, chevron expands from first click". A bot is gone to by its main chat, "clicking on bot usually just speaks to that main bot".
//! A project follows Settings > General > Sidebar > Click a project to open it
//! (`sidebarProjectClickOpens`); a bot always does. Supersedes, for projects while that is on, the
//! 2026-12-27 decision in app/islands/flow.rs.

use serde_json::Value;

use super::model::NativeSidebarGroup;
use crate::GhostexGpuiApp;

impl NativeSidebarGroup {
    /// The project of a GBot.
    pub(crate) fn is_gbot(&self) -> bool {
        let project = self.project_context.as_ref();
        project
            .and_then(|project| project.get("gbot"))
            .is_some_and(|bot| !bot.is_null())
    }

    /// Whether a click on this header goes there before it folds.
    pub(super) fn click_goes_there(&self, hud: &Value) -> bool {
        let is_project = self.lane.is_none()
            && self.owner_group_id.is_none()
            && !self.is_no_project
            && !self.is_home
            && self.bot_status().is_none();
        self.is_gbot()
            || is_project && hud["settings"]["sidebarProjectClickOpens"].as_bool() == Some(true)
    }

    /// The chat a project shows when nothing of it is open: the one used last.
    fn last_used_session(&self) -> Option<&str> {
        let chats = self.sessions.iter();
        let last = chats.max_by_key(|session| session.last_interaction_at.as_deref());
        last.map(|session| session.session_id.as_str())
    }
}

impl GhostexGpuiApp {
    /// Goes to the project or bot of a header. `false` when it is in view already, or has no chat
    /// to show: the click folds it then.
    pub(super) fn go_to_header(
        &mut self,
        group_id: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let snapshot = self.native_sidebar.listed().cloned();
        let group = snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.groups.iter().find(|it| it.group_id == group_id));
        let Some(group) = group else {
            return false;
        };
        let covered = self.close_sidebar_extension_view(window, cx) || self.islands_covered();
        if let Some(look) = group.gbot() {
            let main = super::gbots_space::main_session(group);
            match main {
                Some(main) if main.is_focused && !covered => return false,
                Some(main) => self.open_own_line(&main.session_id, window, cx),
                None => self.open_native_sidebar_gbot_main(&group.machine_id(), look.bot_id, cx),
            }
            return true;
        }
        let in_view = match self.islands_on() {
            true => self.islands_project_strip_in_view(group_id, cx),
            false => group.is_active || group.holds_active_session_group,
        };
        if in_view && !covered {
            return false;
        }
        if self.islands_go_to_project(group_id, cx) {
            return true;
        }
        let last = (group.only_coordinator.as_deref()).or_else(|| group.last_used_session());
        let Some(session_id) = last else {
            return false;
        };
        self.open_own_line(session_id, window, cx);
        true
    }
}
