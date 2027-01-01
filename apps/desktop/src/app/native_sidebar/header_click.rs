//! What a click on the header of a project or a GBot does: the first one goes there, and once it is
//! in view a click folds or unfolds it. Its chevron folds and unfolds right away.
//!
//! CDXC:Projects 2026-12-30 DECISION:
//! User (Q4034 note): "maybe we do the same for projects from now on too as default and have setting to revert / so clicking on a project always takes u to it's flow lane showing it as it was when u left it and u can click again to expand or u can click the chevron to just expand from beginning / Same for gbots first click focuses 2nd click expands, chevron expands from first click". A bot is gone to by its main chat, "clicking on bot usually just speaks to that main bot".
//! A project follows Settings > Sidebar > Click a project to open it (`sidebarProjectClickOpens`); a bot always does. Supersedes, for projects while that is on, the
//! 2026-12-27 decision in app/islands/flow.rs.

#[cfg(not(ghostex_web))]
use ghostex_gx_core::ProjectKey;
use ghostex_gx_core::SessionKey;
use serde_json::Value;

use super::model::NativeSidebarGroup;
use super::threads::thread_depth;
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
        // What was there is back once Claude's page over it is gone.
        let closed = self.close_sidebar_extension_view(window, cx);
        let covered = self.strips_are_covered();
        if let Some(look) = group.gbot() {
            let main = super::gbots_space::main_session(group);
            match main {
                Some(main) if main.is_focused && !covered => return closed,
                Some(main) => self.open_own_line(&main.session_id, window, cx),
                None => self.open_native_sidebar_gbot_main(&group.machine_id(), look.bot_id, cx),
            }
            return true;
        }
        let in_view = self
            .strip_of_header_in_view(group_id, cx)
            .unwrap_or(group.is_active || group.holds_active_session_group);
        if in_view && !covered {
            return closed;
        }
        if self.go_to_strip_of_header(group_id, cx) {
            return true;
        }
        let Some(session_id) = self.chat_to_go_to(group, covered) else {
            return closed;
        };
        self.open_own_line(&session_id, window, cx);
        true
    }

    /// The chat a click on a project opens while its strip is closed, or while nothing of it is in
    /// view in Classic: the one used last. Never a coordinator's thread, which works by itself, one
    /// that is snoozed, or a draft nobody wrote in. `None` when the user is in it already, as with a
    /// chat they brought to another strip, so the click folds the project.
    fn chat_to_go_to(&self, group: &NativeSidebarGroup, covered: bool) -> Option<String> {
        if let Some(chat) = self.chat_of_strip_to_go_to(group, covered) {
            return chat;
        }
        let own = group.sessions.iter().filter(|session| {
            let key = SessionKey::parse_sidebar_session_id(&session.session_id);
            thread_depth(session) == 0.0
                && !key.is_some_and(|key| self.gx_store_chat_is_set_aside(&key))
        });
        let last = own.max_by_key(|session| session.last_interaction_at.as_deref())?;
        (!last.is_focused).then(|| last.session_id.clone())
    }
}

/// The part of Ghostex Flow, whose strips stand beside the sidebar.
#[cfg(not(ghostex_web))]
impl GhostexGpuiApp {
    fn strips_are_covered(&self) -> bool {
        self.islands_covered()
    }

    /// `None` in Classic, which has no strips.
    fn strip_of_header_in_view(&self, group_id: &str, cx: &gpui::App) -> Option<bool> {
        self.islands_on()
            .then(|| self.islands_project_strip_in_view(group_id, cx))
    }

    fn go_to_strip_of_header(&mut self, group_id: &str, cx: &mut gpui::Context<Self>) -> bool {
        self.islands_go_to_project(group_id, cx)
    }

    /// The outer `None` in Classic.
    fn chat_of_strip_to_go_to(
        &self,
        group: &NativeSidebarGroup,
        covered: bool,
    ) -> Option<Option<String>> {
        let chat = || {
            let project = ProjectKey::parse_sidebar_group_id(&group.group_id)?;
            let strip = self.gx_store_flow_lane_of_project(&project)?;
            let (chat, _) = self.gx_store_flow_last_used(&strip, 1).pop()?;
            let here = self.islands_focused_session() == Some(&chat) && !covered;
            (!here).then(|| chat.to_sidebar_session_id())
        };
        self.islands_on().then(chat)
    }
}

/// The page in the browser has no strips.
#[cfg(ghostex_web)]
impl GhostexGpuiApp {
    fn strips_are_covered(&self) -> bool {
        false
    }

    fn strip_of_header_in_view(&self, _group_id: &str, _cx: &gpui::App) -> Option<bool> {
        None
    }

    fn go_to_strip_of_header(&mut self, _group_id: &str, _cx: &mut gpui::Context<Self>) -> bool {
        false
    }

    fn chat_of_strip_to_go_to(
        &self,
        _group: &NativeSidebarGroup,
        _covered: bool,
    ) -> Option<Option<String>> {
        None
    }
}
