//! Which strip of Ghostex Flow a chat is in, and New session there: a chat is in the strip of its
//! project, or where the user put it in the sidebar.

use std::time::{Duration, Instant};

use ghostex_gx_core::flow_lanes::{FlowChat, FlowLane, flow_lane_projects, flow_worktree_parent};
use ghostex_gx_core::{LOCAL_MACHINE_ID, MachineId, ProjectKey, SessionKey, is_pending_session_id};
use serde_json::json;

use super::draft_arrivals::presentation_draft_is_untouched;
use super::flow_lanes::{FlowPlace, GHOSTEX_AI_STRIP, NO_PROJECT_STRIP};
use super::host::now_ms;
use super::unified_new_session::no_project_row;
use crate::GhostexGpuiApp;

/// A chat that takes longer than this to be made is not coming.
const MAKING: Duration = Duration::from_secs(60);

impl GhostexGpuiApp {
    /// The strip `session` is in, or goes in when no list has it yet; `None` when nobody can say.
    pub(crate) fn gx_store_flow_lane_of(&self, session: &SessionKey) -> Option<String> {
        match self.gx_store_flow_place(session) {
            Some(place) => Some(place.lane.clone()),
            // No list has a side chat: it is where its main chat is.
            None => match self.gx_store_main_chat_of(session) {
                Some(main) => self.gx_store_flow_lane_of(&main),
                None => self.gx_store_flow_lane_of_project(&session.project_key()),
            },
        }
    }

    /// The main chat `session` is a side chat of.
    pub(crate) fn gx_store_main_chat_of(&self, session: &SessionKey) -> Option<SessionKey> {
        let row = self.gx_store.core.presentation().session(session)?;
        let main = row.side_chat_parent_session_id.clone()?;
        (main != session.session_id).then(|| SessionKey {
            session_id: main,
            ..session.clone()
        })
    }

    pub(crate) fn gx_store_flow_lane_of_project(&self, project: &ProjectKey) -> Option<String> {
        let presentation = self.gx_store.core.presentation();
        let list = self.gx_store.flow_lanes.list.as_ref()?;
        let row = presentation.project(project)?;
        if row.is_help_home {
            return Some(GHOSTEX_AI_STRIP.to_string());
        }
        if row.is_home || row.is_no_project {
            return Some(NO_PROJECT_STRIP.to_string());
        }
        let parent = flow_worktree_parent(presentation, project);
        let project = parent.as_ref().unwrap_or(project);
        // A chat's own line works in that chat's project, and is not the project's.
        let mut lanes = list.lanes().filter(|lane| !lane.own);
        let lane = lanes.find(|lane| flow_lane_projects(presentation, lane).contains(project))?;
        Some(lane.id.clone())
    }

    /// The chats of a strip that were used last, the last one first, and when. Not the ones that are
    /// put away, nothing was written in, or are only the threads of another there.
    pub(crate) fn gx_store_flow_last_used(
        &self,
        strip: &str,
        most: usize,
    ) -> Vec<(SessionKey, i64)> {
        let Some(list) = self.gx_store_flow_list() else {
            return Vec::new();
        };
        let presentation = self.gx_store.core.presentation();
        let chats: Vec<&FlowChat> = match strip {
            GHOSTEX_AI_STRIP => list.ghostex_ai.iter().collect(),
            NO_PROJECT_STRIP => list.recent.iter().chain(&list.more).collect(),
            strip => {
                let lane = list.lane(strip).into_iter();
                lane.flat_map(|lane| lane.coordinator.iter().chain(&lane.chats))
                    .collect()
            }
        };
        let used = |chat: &&FlowChat| {
            let shown = chat.row.as_deref()?;
            let key = shown.key.clone()?;
            let row = presentation.session(&key)?;
            // The time its row in the sidebar has: an imported chat is older than its row.
            let used = shown.timing.last_interaction_ms;
            let there = !chat.resting
                && !is_pending_session_id(&key.session_id)
                && !presentation_draft_is_untouched(row.as_ref());
            there.then_some((key, used.unwrap_or(chat.last_used_ms)))
        };
        let mut chats: Vec<_> = chats.iter().filter_map(used).collect();
        chats.sort_by_key(|(_, used)| std::cmp::Reverse(*used));
        chats.truncate(most);
        chats
    }

    /// It is snoozed, or nothing was written in it yet.
    pub(crate) fn gx_store_chat_is_set_aside(&self, session: &SessionKey) -> bool {
        let row = self.gx_store.core.presentation().session(session);
        let wakes = row.and_then(|row| {
            chrono::DateTime::parse_from_rfc3339(row.snoozed_until.as_deref()?).ok()
        });
        wakes.is_some_and(|at| at > chrono::Utc::now())
            || self.gx_store_chat_is_unused(session) == Some(true)
    }

    /// Nothing was written in it yet. `None` when it is not there (any more).
    pub(crate) fn gx_store_chat_is_unused(&self, session: &SessionKey) -> Option<bool> {
        let row = self.gx_store.core.presentation().session(session)?;
        Some(presentation_draft_is_untouched(row.as_ref()))
    }

    /// The project chats without one are in, on this computer.
    pub(crate) fn gx_store_no_project(&self) -> Option<ProjectKey> {
        let local = self
            .gx_store
            .core
            .presentation()
            .loaded(&MachineId::Local)?;
        let row = no_project_row(local.projects())?;
        Some(ProjectKey::local(row.project_id.clone()))
    }

    /// Whether `session` works for the strip it is in: it is in that strip's project (or a worktree
    /// of it), or a coordinator there started it. Not one the user brought from another project.
    pub(crate) fn gx_store_flow_works_for(&self, session: &SessionKey, strip: &str) -> bool {
        let of_project = self.gx_store_flow_lane_of_project(&session.project_key());
        let started_there = |place: &FlowPlace| place.lane == strip && !place.brought;
        of_project.as_deref() == Some(strip)
            || self.gx_store_flow_place(session).is_some_and(started_there)
    }

    /// Whether it is a project of the user's, not the home of chats without one or of Ghostex AI's.
    pub(crate) fn gx_store_is_project(&self, project: &ProjectKey) -> bool {
        let row = self.gx_store.core.presentation().project(project);
        row.is_some_and(|row| !row.is_help_home && !row.is_home && !row.is_no_project)
    }

    /// The strip's own projects, each on every computer that has it.
    pub(crate) fn gx_store_flow_projects_of(&self, strip: &str) -> Vec<ProjectKey> {
        let list = self.gx_store_flow_list();
        let lane = list.as_ref().and_then(|list| list.lane(strip));
        let presentation = self.gx_store.core.presentation();
        lane.map_or_else(Vec::new, |lane| flow_lane_projects(presentation, lane))
    }

    /// The project a strip works in.
    pub(crate) fn gx_store_flow_lane_project(&self, lane: &FlowLane) -> Option<ProjectKey> {
        let projects = flow_lane_projects(self.gx_store.core.presentation(), lane);
        // A chat's own line works where that chat does.
        let lead = || {
            Some(
                lane.coordinator
                    .as_ref()?
                    .row
                    .as_ref()?
                    .key
                    .as_ref()?
                    .project_key(),
            )
        };
        projects.into_iter().next().or_else(lead)
    }

    /// New session, from its button, its key or an empty window: in the project of the strip in view,
    /// on that computer, else where Classic starts one. When the picked Space has not got that, it is the
    /// project used last in this one, or no project at Home.
    pub(crate) fn gx_store_start_flow_chat(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store_start_flow_chat_for(true, cx);
    }

    /// The same, or without the user (`user`) the message box of an empty window, whose pane comes
    /// with it.
    pub(crate) fn gx_store_start_flow_chat_for(
        &mut self,
        user: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(project) = self.gx_store_flow_chat_project(cx) else {
            return;
        };
        let presentation = self.gx_store.core.presentation();
        let empty = self.islands_open_sessions().find(|session| {
            session.project_key() == project
                // Not one in a window of its own: that comes forward later than the next letters,
                // and on some desktops never, so they would be typed in the chat in view here.
                && self.popped_out_shell_session(session).is_none()
                && !self.gx_store_did_not_start(session)
                && presentation
                    .session(session)
                    .is_some_and(|row| presentation_draft_is_untouched(row.as_ref()))
                && self.gx_store_draft_chat_view_untouched(session, cx)
        });
        if let Some(empty) = empty.cloned() {
            self.gx_store_hand_over_coordinator_mode(&empty, cx);
            self.open_flow_chat(&empty.to_sidebar_session_id(), cx);
            self.islands_go_to_unused(&empty, cx);
            return;
        }
        self.gx_store.flow_lanes.asked = Some(Instant::now());
        let group = project.to_sidebar_group_id();
        if user {
            self.start_new_agent_session_in_group(group, cx);
        } else {
            self.start_new_agent_session_target(Some(group), cx);
        }
    }

    /// Where that is now.
    pub(crate) fn gx_store_flow_chat_project(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> Option<ProjectKey> {
        let here = self.islands_project_in_view(cx);
        let here = here.filter(|project| !self.gx_store_is_system_project(project));
        here.or_else(|| self.gx_store_flow_project_to_start_in())
    }

    /// New coordinator asked for a chat and this empty one is it. One that is not drawn yet takes
    /// the wish itself once it is (`ensure_island_chat`).
    fn gx_store_hand_over_coordinator_mode(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine_id = match &session.machine {
            MachineId::Local => LOCAL_MACHINE_ID,
            MachineId::Remote(id) => id.as_str(),
        };
        let its_view = self.island_chat_views().find(|view| {
            let config = &view.read(cx).config;
            config.machine_id == machine_id
                && config.project_id == session.project_id
                && config.session_id == session.session_id
        });
        let Some(view) = its_view.cloned() else {
            return;
        };
        if self
            .gx_store
            .unified_sidebar
            .carry_coordinator_draft
            .replace(false)
        {
            view.update(cx, |view, cx| {
                view.draft_coordinator_mode = true;
                view.draft_setup_changed = true;
                cx.notify();
            });
        }
    }

    pub(crate) fn gx_store_flow_project_to_start_in(&self) -> Option<ProjectKey> {
        let classics = self
            .gx_store_new_session_default_group_id()
            .and_then(|group| ProjectKey::parse_sidebar_group_id(&group));
        let Some(list) = self.gx_store_flow_list() else {
            return classics;
        };
        let scope = self.gx_store_flow_scope();
        let shows = |project: &ProjectKey| self.gx_store_flow_space_shows(project);
        // A GBot's own chats start from its row.
        let last = || {
            let lanes = scope.lanes(&list, now_ms()).filter(|lane| !lane.is_gbots());
            let lane = lanes.max_by_key(|lane| lane.last_used_ms)?;
            self.gx_store_flow_lane_project(lane)
        };
        // A chat in another workspace's project would take the window there.
        let here = |project: &ProjectKey| self.foreign_workspace_of_project(project).is_none();
        // Any other project would take the window out of Home.
        let no_project = || self.gx_store_no_project().filter(|_| scope.has_home());
        let no_project = || no_project().filter(here);
        let shown = classics.clone().filter(shows).filter(here);
        // The star has only what is in use, and none of it may be this workspace's.
        let unused = || {
            let holds = |lane: &&FlowLane| !lane.is_gbots() && scope.holds(&list, &lane.id);
            let lanes = list.lanes().filter(holds);
            self.gx_store_flow_lane_project(lanes.max_by_key(|lane| lane.last_used_ms)?)
        };
        shown
            .or_else(last)
            .or_else(no_project)
            .or_else(unused)
            .or(classics)
    }

    /// Whether the picked Space has the project's strip.
    pub(crate) fn gx_store_flow_space_shows(&self, project: &ProjectKey) -> bool {
        let Some(list) = self.gx_store_flow_list() else {
            return true;
        };
        let scope = self.gx_store_flow_scope();
        let lane = self.gx_store_flow_lane_of_project(project);
        lane.is_none_or(|lane| match lane.as_str() {
            GHOSTEX_AI_STRIP | NO_PROJECT_STRIP => scope.has_home(),
            // Also one the user hid, as in Classic.
            lane => scope.holds(&list, lane),
        })
    }

    /// Whether New session has what it needs: the strips, the agents and a project to start in,
    /// which arrive one after the other as the app starts.
    pub(crate) fn gx_store_flow_chat_can_start(&self) -> bool {
        self.gx_store_flow_list().is_some()
            && self.gx_store_launch_hud().is_some()
            && self.gx_store_new_session_default_group_id().is_some()
    }

    /// Whether a chat was just asked for that has no row yet.
    pub(crate) fn gx_store_flow_chat_asked(&self) -> bool {
        self.gx_store.flow_lanes.asked.is_some()
    }

    /// Whether a chat was asked for and is not there yet.
    pub(crate) fn gx_store_flow_chat_comes(&self) -> bool {
        let asked = self.gx_store.flow_lanes.asked;
        let presentation = self.gx_store.core.presentation();
        let being_made = |session: &SessionKey| {
            is_pending_session_id(&session.session_id)
                && presentation.session(session).is_some()
                && !self.gx_store_did_not_start(session)
        };
        asked.is_some_and(|asked| asked.elapsed() <= MAKING)
            || self.islands_open_sessions().any(being_made)
    }

    /// Whether the row stands for one that could not be made (create/failed_start.rs).
    #[cfg(not(ghostex_web))]
    fn gx_store_did_not_start(&self, session: &SessionKey) -> bool {
        self.failed_start(session)
            .is_some_and(|failed| !failed.trying)
    }

    #[cfg(ghostex_web)]
    fn gx_store_did_not_start(&self, _: &SessionKey) -> bool {
        false
    }

    /// This window made a chat: the row that stands for it until gxserver answers, or the session.
    pub(crate) fn gx_store_flow_chat_made(&mut self) {
        self.gx_store.flow_lanes.asked = None;
    }

    /// Opens a chat as a click on its row does.
    pub(crate) fn open_flow_chat(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let open = json!({
            "type": "selectSession",
            "sessionId": sidebar_session_id,
            "mode": "focus",
        });
        self.dispatch_native_sidebar_ui(open, cx);
        let _ = self.react_to_native_sidebar_session_click(sidebar_session_id, cx);
        self.reveal_floating_sessions(cx);
    }

    /// Whether `session` is a chat with the Flow agent of 14.2.0 and older, which the sidebar does
    /// not list.
    pub(crate) fn gx_store_is_flow_chat(&self, session: &SessionKey) -> bool {
        let loaded = self.gx_store.core.presentation().loaded(&session.machine);
        let row = loaded
            .and_then(|loaded| loaded.server_session(&session.project_id, &session.session_id));
        row.is_some_and(|row| row.is_flow_chat)
    }
}
