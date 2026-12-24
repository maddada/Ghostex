//! Ghostex Flow's sidebar: which lanes it lists and how the user left them. gx-core's `flow_lanes`
//! works them out (flow_lanes.rs); this keeps their folds, brings a chat's row on screen and picks
//! the Space it is in. lane_list.rs hands them to the sidebar's list.

use std::sync::Arc;

use ghostex_gx_core::flow_lanes::{
    FLOW_GHOSTEX_AI_GROUP, FLOW_SIDEBAR_STATE_KEY, FLOW_UNGROUPED_GROUP, FlowChat, FlowFold,
    FlowLane, FlowList, FlowMark, FlowScope, FlowSidebarState, FlowSpaceRef, FlowSpaceTile,
    flow_groups, flow_lane_groups, flow_lane_of_group, flow_lane_tooltip, flow_scope,
    flow_space_to_show, flow_spaces, flow_tiles,
};
use ghostex_gx_core::{
    LOCAL_MACHINE_ID, LaneGroups, LanePage, MachineId, ProjectTooltip, SessionKey, SidebarMode,
    SidebarUiIntent, sidebar_mode_of_row,
};

use super::host::now_ms;
use super::sidebar_ui_storage::{read_preference_value, write_client_document_value};
use super::unified_sidebar::flow_machines;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::flow::{AgentRow, FlowView};
use crate::app::native_sidebar::model::NativeSidebarRevealRequest;

#[derive(Default)]
pub(crate) struct FlowSidebarHost {
    pub(super) state: FlowSidebarState,
    pub(super) scope: FlowScope,
    /// Where the user is while that is no chat, as the rows have it.
    pub(super) mark: Option<FlowMark>,
    /// A row to bring on screen once a list has it.
    pub(super) reveal: Option<String>,
    /// Where the user was when the list last went along with them.
    followed: Option<String>,
    /// Show Hidden as Classic had it when this window went over to Flow.
    classic_shows_hidden: bool,
    /// The list Classic had in the sidebar then: the projects, or one of the rail's.
    classic_mode: SidebarMode,
    /// Counts the changes that are not saved yet, so only the last of several is written.
    unsaved: u64,
}

/// What the picked computers are kept by.
pub(super) fn computer_id(machine: &MachineId) -> String {
    machine.remote_id().unwrap_or(LOCAL_MACHINE_ID).to_string()
}

impl GhostexGpuiApp {
    pub(super) fn gx_store_start_flow_sidebar(&mut self) {
        let saved = read_preference_value(FLOW_SIDEBAR_STATE_KEY).unwrap_or_default();
        let host = &mut self.gx_store.flow_lanes.sidebar;
        host.state = FlowSidebarState::parse(saved.as_deref());
        host.classic_shows_hidden = self.gx_store.sidebar_ui.state().show_hidden;
    }

    /// The window goes over to Flow, which opens on its lanes whichever list Classic had.
    pub(crate) fn gx_store_enter_flow_list(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store.flow_lanes.sidebar.classic_mode = self.gx_store_sidebar_mode();
        self.gx_store_list_flow_lanes(cx);
    }

    /// The window goes back to Classic: Show Hidden and the rail's list are as Classic had them. The
    /// two share that state, and nothing done in Flow changes what Classic shows.
    pub(crate) fn gx_store_leave_flow_list(&mut self, cx: &mut gpui::Context<Self>) {
        let host = &self.gx_store.flow_lanes;
        if !host.running() {
            return;
        }
        let mode = host.sidebar.classic_mode.clone();
        let shows = self.gx_store.sidebar_ui.state().show_hidden;
        if host.sidebar.classic_shows_hidden != shows {
            self.gx_store_apply_sidebar_ui_intent(SidebarUiIntent::ToggleShowHidden, cx);
        }
        self.gx_store_apply_sidebar_ui_intent(SidebarUiIntent::SetSidebarMode { mode }, cx);
    }

    /// Lists the lanes again when one of the rail's lists has their place.
    pub(crate) fn gx_store_list_flow_lanes(&mut self, cx: &mut gpui::Context<Self>) {
        let mode = SidebarMode::Projects;
        self.gx_store_apply_sidebar_ui_intent(SidebarUiIntent::SetSidebarMode { mode }, cx);
    }

    pub(super) fn gx_store_stop_flow_sidebar(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store_flush_flow_sidebar();
        self.native_sidebar.flow = Default::default();
        self.gx_store.flow_lanes.sidebar.followed = None;
        self.gx_store_unlist_lanes(cx);
    }

    /// The web pages that have a row changed: one opened, closed, went to a lane or got the focus,
    /// or says another title or icon.
    pub(crate) fn gx_store_flow_pages_changed(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.gx_store.flow_lanes.running() {
            return;
        }
        if self.islands_sliding(cx) {
            self.gx_store.flow_lanes.held_pages = true;
            return;
        }
        self.gx_store_build_flow_rows(cx);
        // The rows know nothing of the icons.
        self.notify_native_sidebar(cx);
    }

    /// Another island got the focus. A chat's row follows the store; a web page changes the rows.
    pub(crate) fn gx_store_flow_focus_moved(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.flow_lanes.sidebar.mark != self.islands_flow_mark(cx) {
            self.gx_store_flow_pages_changed(cx);
        }
    }

    /// What the sidebar lists now: the lanes, the folds, the web pages or the picked Space changed.
    pub(super) fn gx_store_build_flow_rows(&mut self, cx: &mut gpui::Context<Self>) {
        let mark = self.islands_flow_mark(cx);
        let pages = self.islands_lone_pages().iter();
        let pages: Vec<_> = pages
            .map(|page| LanePage {
                id: page.id.to_string(),
                title: page.title.to_string(),
                address: page.address.to_string(),
                focused: page.focused,
            })
            .collect();
        let store = &mut self.gx_store;
        let Some(list) = store.flow_lanes.list.clone() else {
            // Until the lanes are read the sidebar says that they load, not Classic's projects.
            if store.flow_lanes.running() {
                self.gx_store_list_lanes(LaneGroups::default(), cx);
            }
            return;
        };
        let host = &mut store.flow_lanes.sidebar;
        let started = host.state.start(&list);
        let scope = flow_scope(
            store.core.presentation(),
            &store.sidebar_list.last_inputs,
            &list,
        );
        let another_scope = host.scope != scope;
        host.scope = scope;
        let computers = flow_machines(&store.core, &store.sidebar_list.last_inputs);
        let computers: Vec<_> = computers.iter().map(|(id, _)| computer_id(id)).collect();
        let mut lanes = flow_groups(
            &list,
            pages,
            mark.as_ref(),
            &host.scope,
            &host.state,
            &computers,
            !store.sidebar_list.view().machines_with_home.is_empty(),
            now_ms(),
        );
        let spaces = host.scope.has_space_row().then(|| {
            let inputs = &store.sidebar_list.last_inputs;
            flow_tiles(store.core.presentation(), inputs, &list, mark.as_ref())
        });
        host.mark = mark;
        if store.sidebar_list.last_inputs.ui.show_hidden {
            // Show Hidden also lists the lanes of projects hidden in Classic, as faded as the rest.
            let hidden_in_classic = |id: &str| {
                let lane = list.lane(id);
                lane.is_some_and(|lane| self.gx_store_flow_lane_hidden_in_classic(lane))
            };
            for group in &mut lanes.groups {
                if let Some(lane) = flow_lane_of_group(&group.group_id) {
                    group.plan.hidden = group.plan.hidden || hidden_in_classic(lane);
                }
            }
        }
        if started {
            self.gx_store_save_flow_sidebar(cx);
        }
        let here = lanes.focused.clone().or_else(|| lanes.active_group.clone());
        self.gx_store_list_lanes(lanes, cx);
        self.gx_store_flow_follow_user(here, cx);
        let lanes_deadline = self.gx_store.sidebar_list.model().lanes_deadline_ms();
        let deadline = list.deadline_ms.into_iter().chain(lanes_deadline).min();
        self.gx_store_book_flow_deadline(deadline, cx);
        let view = FlowView {
            spaces,
            // Flow's row stands at Home, over what else is there.
            agent: AgentRow::of(&list).filter(|_| self.gx_store_flow_scope().has_home()),
            suggestions: self.gx_store_flow_suggestions(),
        };
        if self.native_sidebar.flow.view.as_deref() != Some(&view) {
            self.native_sidebar.flow.view = Some(Arc::new(view));
            self.notify_native_sidebar(cx);
        }
        if another_scope {
            match self.islands_sliding(cx) {
                true => self.gx_store.flow_lanes.held = true,
                false => self.islands_follow_lanes(cx),
            }
        }
        if let Some(row) = self.gx_store.flow_lanes.sidebar.reveal.take() {
            self.gx_store_flow_reveal(&row, cx);
        }
    }

    /// The user went `here`, to a chat (a sidebar session id) or into a lane (its group), and the
    /// list goes along when that is out of sight, like Classic's. A chat that is folded away stays
    /// folded: its lane's header is lit then, and that is what comes in sight.
    ///
    /// CDXC:Islands 2026-12-24 DECISION: User picked "Fix it" for a list that kept showing web-shop with a chat of marketing-site open (Q62): "The chat you are in is lit in the list, as here in Classic." It hangs off the rows rather than off the islands' focus, which moves in the middle of a slide while the rows wait for its end (`gx_store_flow_holds_update`).
    fn gx_store_flow_follow_user(&mut self, here: Option<String>, cx: &mut gpui::Context<Self>) {
        let followed = self.gx_store.flow_lanes.sidebar.followed.as_ref();
        let Some(here) = here.filter(|here| followed != Some(here)) else {
            return;
        };
        let model = self.gx_store.sidebar_list.model();
        let groups = model.lanes_view().into_iter().flat_map(|view| &view.groups);
        let row = groups.into_iter().find_map(|group| {
            let core = &group.core;
            let lead = core.lane.as_ref().and_then(|lane| lane.lead.as_ref());
            if core.group_id == here || lead.is_some_and(|it| it.row.sidebar_session_id == here) {
                return Some(here.clone());
            }
            let mut rows = core.sessions.iter();
            rows.find(|it| it.row.sidebar_session_id == here)?;
            let folded = core.collapsed || !model.lane_reveal_intents(&here, now_ms()).is_empty();
            Some(match folded {
                true => core.group_id.clone(),
                false => here.clone(),
            })
        });
        // In another Space, or left out by a filter: it is followed once the list has it.
        let Some(row) = row else {
            return;
        };
        self.gx_store.flow_lanes.sidebar.followed = Some(here);
        let sidebar = &mut self.native_sidebar;
        let waits = sidebar.pending_reveal.as_ref();
        if waits.is_some_and(|request| request.session_id == row) {
            return;
        }
        sidebar.pending_reveal = Some(NativeSidebarRevealRequest {
            session_id: row,
            // Only reveal requests of the sidebar snapshot are numbered.
            request_id: 0,
            follows: true,
        });
        self.notify_native_sidebar(cx);
    }

    /// The lanes the Space row has picked, and the Space a new lane goes in.
    pub(crate) fn gx_store_flow_scope(&self) -> &FlowScope {
        &self.gx_store.flow_lanes.sidebar.scope
    }

    /// The Spaces a lane can move to; empty while Spaces are off.
    pub(crate) fn gx_store_flow_spaces(&self) -> Vec<FlowSpaceTile> {
        let store = &self.gx_store;
        flow_spaces(store.core.presentation(), &store.sidebar_list.last_inputs)
    }

    /// Whether every project of `lane` is hidden in Classic, so only Show Hidden lists it.
    ///
    /// CDXC:Islands 2026-12-23 WHY:
    /// Flow's own Hide is a fact of the lane (gx-core `hidden/<lane>`) and never touches Classic's hidden projects: the user is promised that nothing done in Flow changes Classic. So a project hidden there can only be brought back there, and its lane's menu says so.
    pub(crate) fn gx_store_flow_lane_hidden_in_classic(&self, lane: &FlowLane) -> bool {
        let store = &self.gx_store;
        let views = store.unified_sidebar.lane_views();
        let groups = flow_lane_groups(store.core.presentation(), views, lane);
        !groups.is_empty() && groups.iter().all(|group| self.sidebar_group_hidden(group))
    }

    /// What resting the pointer on `lane` says, and the computers it is on.
    pub(crate) fn gx_store_flow_lane_tooltip(
        &self,
        lane: &str,
    ) -> Option<(ProjectTooltip, Vec<MachineId>)> {
        let store = &self.gx_store;
        let list = store.flow_lanes.list.as_ref()?;
        let views = store.unified_sidebar.lane_views();
        let presentation = store.core.presentation();
        Some(flow_lane_tooltip(
            presentation,
            views,
            list,
            list.lane(lane)?,
        ))
    }

    /// Whether `lane` is one chat's own.
    pub(crate) fn gx_store_flow_lane_is_own(&self, lane: &str) -> bool {
        let list = self.gx_store.flow_lanes.list.as_ref();
        let lane = list.and_then(|list| list.lane(lane));
        lane.is_some_and(|lane| lane.own)
    }

    /// The Space `lane` is in; an empty id for one outside them.
    pub(crate) fn gx_store_flow_space_of(&self, lane: &str) -> Option<FlowSpaceRef> {
        let list = self.gx_store.flow_lanes.list.as_ref()?;
        let space = list
            .spaces
            .iter()
            .find(|space| space.lanes.iter().any(|known| known.id == lane))?;
        Some(space.space.clone())
    }

    /// The computers the lanes hold chats of and whether those are picked; none while there is one.
    pub(crate) fn gx_store_flow_computers(&self) -> Vec<(String, String, bool)> {
        let store = &self.gx_store;
        let picked = &store.flow_lanes.sidebar.state.computers;
        let computers = flow_machines(&store.core, &store.sidebar_list.last_inputs);
        if computers.len() < 2 {
            return Vec::new();
        }
        let row = |(machine, name): (MachineId, String)| {
            let id = computer_id(&machine);
            let is_picked = picked.contains(&id);
            (id, name, is_picked)
        };
        computers.into_iter().map(row).collect()
    }

    pub(crate) fn gx_store_toggle_flow_computer(
        &mut self,
        computer: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = &mut self.gx_store.flow_lanes.sidebar;
        host.state.toggle_computer(computer);
        self.gx_store_save_flow_sidebar(cx);
        self.gx_store_build_flow_rows(cx);
    }

    pub(crate) fn gx_store_flow_fold_is_open(&self, fold: &FlowFold) -> bool {
        self.gx_store.flow_lanes.sidebar.state.is_open(fold)
    }

    /// Opens or folds something in the list, moving like the rest of the sidebar's folds.
    pub(crate) fn gx_store_set_flow_fold(
        &mut self,
        fold: FlowFold,
        open: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_set_flow_folds(vec![fold], open, cx);
    }

    /// Collapse All and Expand Previous, for the lanes the sidebar lists.
    pub(crate) fn gx_store_fold_all_flow_lanes(&mut self, cx: &mut gpui::Context<Self>) {
        let (lanes, open) = self.gx_store_flow_fold_all();
        if !open {
            let state = &mut self.gx_store.flow_lanes.sidebar.state;
            state.folded_together = lanes.iter().cloned().collect();
        }
        let folds = lanes.into_iter().map(FlowFold::Lane).collect();
        self.gx_store_set_flow_folds(folds, open, cx);
    }

    /// The lanes Collapse All folds now, or opens when all are folded, and which of the two.
    pub(crate) fn gx_store_flow_fold_all(&self) -> (Vec<String>, bool) {
        let Some(list) = self.gx_store.flow_lanes.list.as_ref() else {
            return Default::default();
        };
        let host = &self.gx_store.flow_lanes.sidebar;
        let lanes = list.lanes().map(|lane| lane.id.as_str());
        let lanes = lanes.filter(|lane| host.scope.has(list, lane));
        host.state.fold_all(lanes)
    }

    fn gx_store_set_flow_folds(
        &mut self,
        mut folds: Vec<FlowFold>,
        open: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = &mut self.gx_store.flow_lanes.sidebar;
        folds.retain(|fold| host.state.set_open(fold, open));
        if !folds.is_empty() {
            self.gx_store_save_flow_sidebar(cx);
            self.gx_store_build_flow_rows(cx);
        }
    }

    /// The fold of a lane, or of a group at Home, by its group in the list.
    pub(crate) fn gx_store_flow_fold_of(&self, group_id: &str) -> Option<FlowFold> {
        match group_id {
            FLOW_UNGROUPED_GROUP => Some(FlowFold::Ungrouped),
            FLOW_GHOSTEX_AI_GROUP => Some(FlowFold::GhostexAi),
            _ => flow_lane_of_group(group_id).map(|lane| FlowFold::Lane(lane.to_string())),
        }
    }

    /// Opens what hides a session's row and picks its lane's Space. Returns whether that was Flow's
    /// to do; the renderer scrolls to the row (`pending_reveal`).
    pub(super) fn gx_store_flow_reveal(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.gx_store.flow_lanes.running() {
            return false;
        }
        // The lanes make way for a bot's list, or Autopilot's, as Classic's projects do.
        let unified = self
            .gx_store
            .sidebar_list
            .last_inputs
            .settings
            .unified_sidebar;
        match sidebar_mode_of_row(&self.gx_store.core, sidebar_session_id) {
            SidebarMode::Projects => {}
            // Classic's rules look for these in the Unified sidebar, which this window doesn't show.
            mode @ SidebarMode::Gbots if unified => {
                self.gx_store_apply_sidebar_ui_intent(SidebarUiIntent::SetSidebarMode { mode }, cx);
                return true;
            }
            SidebarMode::Autopilot if unified => return true,
            _ => return false,
        }
        if self.gx_store_sidebar_mode().extension_id().is_none() {
            self.gx_store_list_flow_lanes(cx);
        }
        let list = self.gx_store.flow_lanes.list.clone();
        let is_it = |chat: &FlowChat| is_row(chat, sidebar_session_id);
        if let Some(list) = list.as_ref().filter(|list| list.flow_chats().any(is_it)) {
            // Its row is always there, above the list of Home.
            self.gx_store_show_flow_lane(list, None, cx);
            return true;
        }
        let Some((list, lane, chat)) = list.and_then(|list| {
            let (lane, chat) = row_of(&list, sidebar_session_id)?;
            Some((list, lane, chat))
        }) else {
            self.gx_store.flow_lanes.sidebar.reveal = Some(sidebar_session_id.to_string());
            return true;
        };
        let fold = match &lane {
            // A lane's own row is there while the lane is folded.
            Some(id) if leads(&list, id, &chat) => None,
            Some(id) => Some(FlowFold::Lane(id.clone())),
            None if list.ghostex_ai.iter().any(|known| known.id == chat) => {
                Some(FlowFold::GhostexAi)
            }
            None => Some(FlowFold::Ungrouped),
        };
        let state = &mut self.gx_store.flow_lanes.sidebar.state;
        let opened = fold.is_some_and(|fold| state.set_open(&fold, true));
        if opened {
            self.gx_store_save_flow_sidebar(cx);
        }
        // As for a hidden project in Classic (gx-core `SidebarRevealPlan::show_hidden`).
        let hidden = lane.as_deref().and_then(|lane| list.lane(lane));
        if hidden.is_some_and(|lane| lane.hidden) && !self.gx_store.sidebar_ui.state().show_hidden {
            self.gx_store_apply_sidebar_ui_intent(SidebarUiIntent::ToggleShowHidden, cx);
        }
        // Another Space brings the rows with it.
        if !self.gx_store_show_flow_lane(&list, lane.as_deref(), cx) && opened {
            self.gx_store_build_flow_rows(cx);
        }
        if self.islands_sliding(cx) {
            // The rows wait for the islands to rest, and the row's heading with them.
            self.gx_store.flow_lanes.sidebar.reveal = Some(sidebar_session_id.to_string());
            return true;
        }
        // Twice, because what folds a row that a filter left out is known once that is lifted.
        for _ in 0..2 {
            let list = self.gx_store.sidebar_list.model();
            let intents = list.lane_reveal_intents(sidebar_session_id, now_ms());
            if intents.is_empty() {
                break;
            }
            self.gx_store_apply_sidebar_ui_intents(intents, cx);
        }
        true
    }

    /// Picks the Space of `lane` when another one is picked, or Home for a chat without one.
    pub(crate) fn gx_store_show_flow_lane(
        &mut self,
        list: &FlowList,
        lane: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let store = &self.gx_store;
        let inputs = &store.sidebar_list.last_inputs;
        let Some((_, space_id)) = flow_space_to_show(store.core.presentation(), inputs, list, lane)
        else {
            return false;
        };
        let section_key = inputs.ui.section_key();
        self.gx_store_apply_sidebar_ui_intent(
            SidebarUiIntent::SetSectionSpace {
                section_key,
                space_id,
            },
            cx,
        )
    }

    /// The focus moved to `session`: its lane's Space follows when Settings asks for it. Returns
    /// whether Flow's list is the one shown. A chat without a lane is at Home.
    pub(super) fn gx_store_flow_follow_space(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.gx_store.flow_lanes.running() {
            return false;
        }
        let place = self.gx_store_flow_place(session).cloned();
        let follows = self
            .gx_store
            .sidebar_list
            .last_inputs
            .settings
            .sidebar_space_follow_active_session;
        if let (Some(list), Some(place)) = (self.gx_store_flow_list(), place.filter(|_| follows)) {
            self.gx_store_show_flow_lane(&list, place.lane.as_deref(), cx);
        }
        true
    }

    /// Unfolds a project's lane that a new lane has just become, so its chats and the threads
    /// started there are in sight.
    pub(super) fn gx_store_unfold_opened_lanes(
        &mut self,
        was: Option<&FlowList>,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = &mut self.gx_store.flow_lanes;
        let (Some(was), Some(now)) = (was, &host.list) else {
            return;
        };
        let mut changed = false;
        for lane in was.lanes_opened_in(now) {
            let fold = FlowFold::Lane(lane.to_string());
            changed |= host.sidebar.state.set_open(&fold, true);
        }
        if changed {
            self.gx_store_save_flow_sidebar(cx);
        }
    }

    fn gx_store_save_flow_sidebar(&mut self, cx: &mut gpui::Context<Self>) {
        let host = &mut self.gx_store.flow_lanes.sidebar;
        host.unsaved += 1;
        let change = host.unsaved;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(250))
                .await;
            let raw = this.update(cx, |this, _| {
                let host = &mut this.gx_store.flow_lanes.sidebar;
                (host.unsaved == change).then(|| {
                    host.unsaved = 0;
                    host.state.to_json()
                })
            });
            if let Ok(Some(raw)) = raw {
                cx.background_executor()
                    .spawn(async move { save(&raw) })
                    .await;
            }
        })
        .detach();
    }

    /// Before the app quits, or the window goes back to Classic.
    pub(crate) fn gx_store_flush_flow_sidebar(&mut self) {
        let host = &mut self.gx_store.flow_lanes.sidebar;
        if std::mem::take(&mut host.unsaved) > 0 {
            save(&host.state.to_json());
        }
    }
}

fn save(raw: &str) {
    let _ = write_client_document_value(FLOW_SIDEBAR_STATE_KEY, Some(raw));
}

/// The lane and the id of the chat a sidebar row stands for.
fn row_of(list: &FlowList, sidebar_session_id: &str) -> Option<(Option<String>, String)> {
    list.chats()
        .into_iter()
        .find(|(_, chat)| is_row(chat, sidebar_session_id))
        .map(|(lane, chat)| (lane.map(|lane| lane.id.clone()), chat.id.clone()))
}

/// Whether `chat` is the one the row of `lane` stands for.
fn leads(list: &FlowList, lane: &str, chat: &str) -> bool {
    let coordinator = list.lane(lane).and_then(|lane| lane.coordinator.as_ref());
    coordinator.is_some_and(|coordinator| coordinator.id == chat)
}

fn is_row(chat: &FlowChat, sidebar_session_id: &str) -> bool {
    let row = chat.row.as_deref();
    row.is_some_and(|row| row.sidebar_session_id == sidebar_session_id)
}
