//! The project Flow's views (Files, Changes, Project Board, Automate) and its top row (Start, Open,
//! Commit) are about.

use ghostex_gx_core::computer_short_names::computer_short_name;
use ghostex_gx_core::{ProjectKey, SessionKey, project_context_payload, quick_projectless_payload};
use ghostex_islands_core::{ContentId, Lane};
use gpui::{App, Context};

use crate::GhostexGpuiApp;
use crate::app::connect_computer_lifecycle::saved_machine_name;
use crate::app::helpers::{
    gpui_active_project_id_from_snapshot, gpui_project_snapshot_from_sidebar_contract_value,
};
use crate::app::model::{GpuiProjectSnapshot, TitlebarMode};

impl GhostexGpuiApp {
    /// The project the views of this window's layout show: in Flow the one of the chat or lane the
    /// user is in, in Classic the one selected in its sidebar.
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// `latest_sidebar_project_snapshot` stays Classic's while Flow is on screen, because Classic's tabs, code windows and extension pages follow it and must come back as they were left (the 2026-12-23 decision in mod.rs). Files and Changes in Flow read it too and showed Classic's project. So Flow has a project of its own, and every view Flow can draw asks here.
    pub(crate) fn view_project_snapshot(&self) -> Option<&GpuiProjectSnapshot> {
        // The app works for one pane, whose project is in Classic's place (`in_view_scope`).
        let flow = self.islands_on() && self.view_scope().is_none();
        match flow {
            true => self.islands.project.as_ref(),
            false => self.latest_sidebar_project_snapshot.as_ref(),
        }
    }

    pub(crate) fn view_project_id(&self) -> Option<&str> {
        gpui_active_project_id_from_snapshot(self.view_project_snapshot())
    }

    /// Whether Flow holds a pane of `mode`, on screen or behind Classic.
    pub(crate) fn islands_hold_view(&self, mode: TitlebarMode) -> bool {
        let contents = &self.islands.contents;
        let mut views = contents
            .ids()
            .into_iter()
            .filter_map(|id| contents.view(id));
        views.any(|view| view.mode == Some(mode))
    }

    /// The user went to another chat or lane, or the projects changed.
    pub(crate) fn islands_follow_project(&mut self, cx: &mut Context<Self>) {
        let project = self.islands_on().then(|| self.islands_project_now(cx));
        let project = project.flatten();
        self.refresh_view_projects(cx);
        if self.islands.project == project {
            return;
        }
        let before = gpui_active_project_id_from_snapshot(self.islands.project.as_ref());
        let moved = before != gpui_active_project_id_from_snapshot(project.as_ref());
        self.islands.project = project;
        if moved {
            self.gx_store_git_active_project_changed(cx);
            self.restore_gpui_titlebar_project_selections();
            self.refresh_titlebar_actions_in_background(cx);
        }
        self.island_view_pages_due(cx);
        cx.notify();
    }

    /// Makes the strip be about `project`: goes to its strip and there to a chat or terminal of it,
    /// the one used last if it is one. Returns whether the views and the top row are about it now.
    pub(crate) fn islands_focus_project(
        &mut self,
        project: &ProjectKey,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stage) = self.islands.stage.clone().filter(|_| self.islands_on()) else {
            return false;
        };
        let strip = self.gx_store_flow_lane_of_project(project);
        let lane = strip.and_then(|strip| self.islands.lanes.lane(&strip));
        let of_project = |id: ContentId| {
            let key = self.islands.contents.key(id);
            key.is_some_and(|key| key.project_key() == *project)
        };
        let chat = lane.and_then(|lane| {
            let lane = stage.read(cx).scene.lanes.get(lane)?;
            let last = self.islands.last_chats.get(&lane.id).copied();
            let open = lane.contents().filter(|content| of_project(content.id));
            open.min_by_key(|content| Some(content.id) != last)
        });
        match chat {
            Some(chat) => {
                self.islands_uncover();
                stage.update(cx, |stage, cx| stage.open_beside(chat, None, true, cx));
                self.islands_reconcile(cx);
            }
            // Nothing of it is open, so its strip is about it only when nothing else there says so.
            None => {
                self.islands_go_to_project(&project.to_sidebar_group_id(), cx);
            }
        }
        self.islands_follow_project(cx);
        self.view_project_id() == Some(project.to_workspace_project_id().as_str())
    }

    fn islands_project_now(&mut self, cx: &App) -> Option<GpuiProjectSnapshot> {
        let stage = self.islands.stage.clone()?;
        let lane = stage.read(cx).scene.lanes.current();
        if let Some(lane) = lane
            && let Some(focused) = lane.focused().map(|tile| tile.content().id)
            && self.islands.contents.key(focused).is_some()
        {
            self.islands.last_chats.insert(lane.id, focused);
        }
        let project = lane.and_then(|lane| self.islands_lane_project(lane));
        let payload = project
            .and_then(|key| project_context_payload(self.gx_store.core.presentation(), &key))
            .unwrap_or_else(quick_projectless_payload);
        gpui_project_snapshot_from_sidebar_contract_value(&payload).ok()
    }

    /// The project the strip in view works in, which is the one the top row names.
    pub(crate) fn islands_project_in_view(&self, cx: &App) -> Option<ProjectKey> {
        let stage = self.islands.stage.as_ref()?.read(cx);
        self.islands_lane_project(stage.scene.lanes.current()?)
    }

    fn islands_own_project(&self, lane: &Lane) -> Option<ProjectKey> {
        let list = self.gx_store_flow_list()?;
        let lane = list.lane(self.islands.lanes.flow(lane.id)?)?;
        self.gx_store_flow_lane_project(lane)
    }

    /// The project of the sidebar the top row names, which is the one its buttons work in. None in
    /// the strips without one.
    pub(super) fn islands_row_project(&self) -> Option<&GpuiProjectSnapshot> {
        let project = ProjectKey::parse_workspace_project_id(self.view_project_id()?)?;
        self.view_project_snapshot()
            .filter(|_| self.gx_store_is_project(&project))
    }

    /// What the computer of that project is called, when it is not this one.
    pub(super) fn islands_row_computer(&self) -> Option<String> {
        let project = ProjectKey::parse_workspace_project_id(self.view_project_id()?)?;
        let machine = project.machine.remote_id()?;
        let picked = crate::app::gx_store::computer_picked_short_name(machine);
        let name = saved_machine_name(machine);
        Some(computer_short_name(&name, picked.as_deref()))
    }

    /// The project of the chat or terminal the user is in or was in last in this strip, else of the
    /// one its focused page or view was opened from, else of any other in it, else the strip's own.
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// A chat dragged here from another project's strip keeps working in its own project and does not count: Commit or Files beside it would be about another project than the strip's. The page the user approved for one strip per project (Q135) said of New chat, Files, VS Code and Commit "in this one". A worktree has its parent's strip, and a coordinator's threads in other projects have the coordinator's, so those chats do count (`gx_store_flow_works_for`).
    fn islands_lane_project(&self, lane: &Lane) -> Option<ProjectKey> {
        let contents = &self.islands.contents;
        let strip = self.islands.lanes.flow(lane.id);
        let works_here = |session: &&SessionKey| {
            strip.is_none_or(|strip| self.gx_store_flow_works_for(session, strip))
        };
        let here = |id: &ContentId| lane.place(*id).is_some();
        let from = lane
            .focused()
            .and_then(|tile| contents.goes_with(tile.content().id));
        let last = self.islands.last_chats.get(&lane.id).copied();
        let open = lane.contents().map(|content| content.id);
        let chats = last.into_iter().chain(from).filter(here).chain(open);
        let mut sessions = chats.chain(from).filter_map(|id| contents.key(id));
        sessions
            .find(works_here)
            .map(SessionKey::project_key)
            .or_else(|| self.islands_own_project(lane))
    }
}
