//! The project Flow's views (Files, Changes, Project Board, Automate) and its top row (Start, Open,
//! Commit) are about.

use ghostex_gx_core::{ProjectKey, SessionKey, project_context_payload, quick_projectless_payload};
use ghostex_islands_core::{ContentId, Lane};
use gpui::{App, Context};

use crate::GhostexGpuiApp;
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
        match self.islands_on() {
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
        cx.notify();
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

    /// The project of the strip in view: its own, else the one of what is open in it.
    pub(crate) fn islands_project_in_view(&self, cx: &App) -> Option<ProjectKey> {
        let stage = self.islands.stage.as_ref()?.read(cx);
        let lane = stage.scene.lanes.current()?;
        self.islands_own_project(lane)
            .or_else(|| self.islands_lane_project(lane))
    }

    fn islands_own_project(&self, lane: &Lane) -> Option<ProjectKey> {
        let list = self.gx_store_flow_list()?;
        let lane = list.lane(self.islands.lanes.flow(lane.id)?)?;
        self.gx_store_flow_lane_project(lane)
    }

    /// The project of the sidebar the top row names and its buttons work in. None in the strips
    /// without one.
    pub(super) fn islands_row_project(&self, cx: &App) -> Option<ProjectKey> {
        let stage = self.islands.stage.as_ref()?.read(cx);
        let project = self.islands_lane_project(stage.scene.lanes.current()?)?;
        self.gx_store_is_project(&project).then_some(project)
    }

    /// The project of the chat or terminal the user is in or was in last in this strip, else of the
    /// one its focused page or view was opened from, else of any other in it, else the strip's own.
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// A chat dragged here from another project's strip keeps working in its own project and does not count: Commit or Files beside it would be about another project than the strip's. The page the user approved for one strip per project (Q135) said of New chat, Files, VS Code and Commit "in this one". A worktree has its parent's strip, so its chats do count.
    fn islands_lane_project(&self, lane: &Lane) -> Option<ProjectKey> {
        let contents = &self.islands.contents;
        let strip = self.islands.lanes.flow(lane.id);
        let of_strip = |project: &ProjectKey| {
            strip.is_none() || self.gx_store_flow_lane_of_project(project).as_deref() == strip
        };
        let here = |id: &ContentId| lane.place(*id).is_some();
        let from = lane
            .focused()
            .and_then(|tile| contents.goes_with(tile.content().id));
        let last = self.islands.last_chats.get(&lane.id).copied();
        let open = lane.contents().map(|content| content.id);
        let chats = last.into_iter().chain(from).filter(here).chain(open);
        let mut projects = chats
            .chain(from)
            .filter_map(|id| Some(contents.key(id)?.project_key()));
        projects
            .find(of_strip)
            .or_else(|| self.islands_own_project(lane))
    }
}
