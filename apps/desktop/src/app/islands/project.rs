//! The project Flow's views (Files, Changes, Project Board, Automate), Start, Open and Commit are
//! about.

use ghostex_gx_core::{ProjectKey, SessionKey, project_context_payload, quick_projectless_payload};
use ghostex_islands_core::{ContentId, Lane};
use gpui::{App, Context};

use super::chats::shell_id;
use crate::GhostexGpuiApp;
use crate::app::gx_store::flow_lanes::NO_PROJECT_STRIP;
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

    /// A name for where the user is while the strip has nothing open, so one empty project is not
    /// taken for another.
    pub(crate) fn islands_empty_stop(&self) -> Option<String> {
        let project = gpui_active_project_id_from_snapshot(self.islands.project.as_ref())?;
        let nothing = self.islands.focused.is_none();
        nothing.then(|| format!("empty:{project}"))
    }

    /// The user went to another chat or lane, or the projects changed.
    pub(crate) fn islands_follow_project(&mut self, cx: &mut Context<Self>) {
        let chat = self.islands.chat_in_front;
        let project = self.islands_on().then(|| self.islands_project_now(cx));
        let project = project.flatten();
        // The views say which chat gets what is written in them.
        if self.islands.chat_in_front != chat {
            cx.notify();
        }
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
            self.islands_sidebar_shows_whose_page(cx);
        }
        self.island_view_pages_due(cx);
        cx.notify();
    }

    /// Makes the strip be about `project`: goes to its strip and there to a chat or terminal of it,
    /// the one used last if it is one. Returns whether the views are about it now.
    pub(crate) fn islands_focus_project(
        &mut self,
        project: &ProjectKey,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stage) = self.islands.stage.clone().filter(|_| self.islands_on()) else {
            return false;
        };
        self.islands_opened_group(&project.to_sidebar_group_id());
        let strip = self.gx_store_flow_lane_of_project(project);
        let lane = strip.and_then(|strip| self.islands.lanes.lane(&strip));
        let of_project = |id: ContentId| {
            let key = self.islands.contents.key(id);
            key.is_some_and(|key| key.project_key() == *project)
        };
        let chat = lane.and_then(|lane| {
            let lane = stage.read(cx).scene.lanes.get(lane)?;
            let last = self.islands.last_chats.get(&lane.id).map(|(chat, _)| *chat);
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
        let stage = stage.read(cx);
        let lane = stage.scene.lanes.current();
        if let Some(lane) = lane
            && let Some(focused) = lane.focused().map(|tile| tile.content().id)
            && let Some(session) = self.islands.contents.key(focused)
        {
            let project = session.project_key();
            let counts = self.islands_counts_for(session, lane);
            // On the way there after a swipe, fingers can still stop the strip somewhere else.
            let there = !stage.scene.coasting();
            // Notes find a project's chat in whichever strip it is (words.rs).
            if there && self.island_agent_icon(shell_id(focused)).is_some() {
                let agents = &mut self.islands.last_agents;
                agents.insert(project.clone(), focused);
            }
            if counts && there {
                self.islands.last_chats.insert(lane.id, (focused, project));
            }
        }
        let project = lane.and_then(|lane| self.islands_lane_project(lane));
        self.islands.chat_in_front = lane
            .zip(project.as_ref())
            .and_then(|(lane, project)| self.islands_find_chat_in_front(stage, lane, project));
        let payload = project
            .and_then(|key| project_context_payload(self.gx_store.core.presentation(), &key))
            .unwrap_or_else(quick_projectless_payload);
        gpui_project_snapshot_from_sidebar_contract_value(&payload).ok()
    }

    /// The project the strip in view works in, which is the one its views show.
    pub(crate) fn islands_project_in_view(&self, cx: &App) -> Option<ProjectKey> {
        let stage = self.islands.stage.as_ref()?.read(cx);
        self.islands_lane_project(stage.scene.lanes.current()?)
    }

    /// Whether a chat or terminal open in this strip says what the strip is about: one brought here
    /// from another project's strip doesn't.
    pub(super) fn islands_counts_for(&self, session: &SessionKey, lane: &Lane) -> bool {
        let strip = self.islands.lanes.flow(lane.id);
        strip.is_none_or(|strip| self.gx_store_flow_works_for(session, strip))
    }

    fn islands_own_project(&self, lane: &Lane) -> Option<ProjectKey> {
        let list = self.gx_store_flow_list()?;
        let strip = self.islands.lanes.flow(lane.id)?;
        if !lane.is_empty() {
            return self.gx_store_flow_lane_project(list.lane(strip)?);
        }
        // With all of it closed it is still about the copy the user was in, on that computer.
        // Not about a worktree of it, whose work may be over: the strip only names the project.
        let own = |project: &ProjectKey| match strip {
            NO_PROJECT_STRIP => {
                self.gx_store_flow_lane_of_project(project).as_deref() == Some(strip)
            }
            _ => self.gx_store_flow_projects_of(strip).contains(project),
        };
        let last = self.islands.last_chats.get(&lane.id);
        let last = last.map(|(_, last)| last).filter(|last| own(last));
        last.cloned().or_else(|| match strip {
            NO_PROJECT_STRIP => self.gx_store_no_project(),
            _ => self.gx_store_flow_lane_project(list.lane(strip)?),
        })
    }

    /// The project of the chat or terminal the user is in or was in last in this strip, also once
    /// that is closed while another chat of its project is open. Else of the one its focused page or
    /// view was opened from. Else the strip's own project, on the computer an open chat of it is on,
    /// else on this one; and only then any other open in it, such as a worktree's, which the user
    /// has not been in.
    ///
    /// CDXC:Islands 2026-12-25 WHY:
    /// A chat dragged here from another project's strip keeps working in its own project and does not count: Commit or Files beside it would be about another project than the strip's. The page the user approved for one strip per project (Q135) said of New chat, Files, VS Code and Commit "in this one". A worktree has its parent's strip, and a coordinator's threads in other projects have the coordinator's, so those chats do count (`gx_store_flow_works_for`).
    fn islands_lane_project(&self, lane: &Lane) -> Option<ProjectKey> {
        let contents = &self.islands.contents;
        let here = |id: &ContentId| lane.place(*id).is_some();
        let from = lane
            .focused()
            .and_then(|tile| contents.goes_with(tile.content().id));
        let last = self.islands.last_chats.get(&lane.id);
        let of_counted = |id: ContentId| {
            let session = contents.key(id)?;
            let counts = self.islands_counts_for(session, lane);
            counts.then(|| session.project_key())
        };
        let last_chat = last.map(|(chat, _)| *chat);
        let open = || lane.contents().map(|content| content.id).chain(from);
        last_chat
            .filter(here)
            .and_then(of_counted)
            .or_else(|| {
                let (_, project) = last?;
                open().filter_map(of_counted).find(|open| open == project)
            })
            .or_else(|| from.filter(here).and_then(of_counted))
            .or_else(|| {
                let own = self.gx_store_flow_projects_of(self.islands.lanes.flow(lane.id)?);
                open()
                    .filter_map(of_counted)
                    .find(|project| own.contains(project))
            })
            .or_else(|| self.islands_own_project(lane))
            .or_else(|| open().find_map(of_counted))
    }
}
