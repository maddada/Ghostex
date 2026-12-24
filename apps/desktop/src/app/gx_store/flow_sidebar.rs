//! Ghostex Flow's sidebar: which rows it lists and how the user left it. gx-core's `flow_lanes`
//! works the rows out of the lanes (flow_lanes.rs); this keeps the folds, brings a chat's row on
//! screen and picks the Space it is in. native_sidebar/flow/ draws them.

use std::sync::Arc;

use ghostex_gx_core::flow_lanes::{
    FLOW_SIDEBAR_STATE_KEY, FlowChat, FlowFold, FlowLane, FlowList, FlowMark, FlowPageRow, FlowRow,
    FlowScope, FlowSidebarState, FlowSpaceRef, FlowSpaceTile, flow_lane_groups, flow_lane_tooltip,
    flow_scope, flow_sidebar, flow_space_to_show, flow_spaces, flow_tiles,
};
use ghostex_gx_core::{
    MachineId, ProjectTooltip, SessionKey, SidebarMode, SidebarUiIntent, sidebar_mode_of_row,
};

use super::host::now_ms;
use super::sidebar_ui_storage::{read_preference_value, write_client_document_value};
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::flow::{AgentRow, FlowView};

#[derive(Default)]
pub(crate) struct FlowSidebarHost {
    state: FlowSidebarState,
    pub(super) scope: FlowScope,
    /// Folded, with their rows still there until they have closed.
    closing: Vec<FlowFold>,
    /// Where the user is while that is no chat, as the rows have it.
    pub(super) mark: Option<FlowMark>,
    /// A row to bring on screen once a list has it.
    pub(super) reveal: Option<String>,
    /// Show Hidden as Classic had it when this window went over to Flow.
    classic_shows_hidden: bool,
    /// The list Classic had in the sidebar then: the projects, or one of the rail's.
    classic_mode: SidebarMode,
    /// Counts the changes that are not saved yet, so only the last of several is written.
    unsaved: u64,
}

impl FlowSidebarHost {
    /// What the window keeps of it while it shows Classic: which threads are open. That is not
    /// saved, and only a start of the app folds them again.
    pub(super) fn while_in_classic(self) -> Self {
        let mut kept = Self::default();
        kept.state.open_coordinators = self.state.open_coordinators;
        kept
    }
}

impl GhostexGpuiApp {
    pub(super) fn gx_store_start_flow_sidebar(&mut self) {
        let saved = read_preference_value(FLOW_SIDEBAR_STATE_KEY).unwrap_or_default();
        let host = &mut self.gx_store.flow_lanes.sidebar;
        let open_coordinators = std::mem::take(&mut host.state.open_coordinators);
        host.state = FlowSidebarState::parse(saved.as_deref());
        host.state.open_coordinators = open_coordinators;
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
        // Classic's list starts higher. Its headers, as they were last drawn, would seem to have
        // been scrolled past, and one of them would stand still at the top (sticky.rs).
        self.native_sidebar.group_bounds.clear();
        self.native_sidebar.session_card_bounds.clear();
        cx.notify();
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
            .map(|page| FlowPageRow {
                id: page.id.to_string(),
                title: page.title.to_string(),
                address: page.address.to_string(),
                focused: page.focused,
            })
            .collect();
        let store = &mut self.gx_store;
        let Some(list) = store.flow_lanes.list.clone() else {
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
        let mut rows = flow_sidebar(
            &list,
            &pages,
            mark.as_ref(),
            &host.scope,
            &host.state,
            &host.closing,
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
            for row in &mut rows.rows {
                if let FlowRow::Lane(lane) = row {
                    lane.hidden = lane.hidden || hidden_in_classic(&lane.id);
                }
            }
        }
        let deadline = [list.deadline_ms, rows.deadline_ms];
        if started {
            self.gx_store_save_flow_sidebar(cx);
        }
        self.gx_store_book_flow_deadline(deadline.into_iter().flatten().min(), cx);
        let extra_lines = self.flow_rows_extra_lines(&rows.rows);
        let agent = AgentRow::of(&list);
        let suggestions = self.gx_store_flow_suggestions();
        let view = FlowView::new(
            rows.rows,
            rows.blocks,
            extra_lines,
            spaces,
            agent,
            suggestions,
        );
        let shown = self.native_sidebar.flow.view.as_deref();
        if shown.is_none_or(|shown| !shown.is_same(&view)) {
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

    /// The Space `lane` is in; an empty id for one outside them.
    pub(crate) fn gx_store_flow_space_of(&self, lane: &str) -> Option<FlowSpaceRef> {
        let list = self.gx_store.flow_lanes.list.as_ref()?;
        let space = list
            .spaces
            .iter()
            .find(|space| space.lanes.iter().any(|known| known.id == lane))?;
        Some(space.space.clone())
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
        if folds.is_empty() {
            return;
        }
        self.gx_store_save_flow_sidebar(cx);
        let duration = self.native_sidebar_fold_duration();
        for fold in &folds {
            self.native_sidebar
                .flow
                .fold_to(fold.clone(), !open, duration);
        }
        let closing = &mut self.gx_store.flow_lanes.sidebar.closing;
        closing.retain(|known| !folds.contains(known));
        if !duration.is_zero() {
            if !open {
                closing.extend(folds);
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(duration).await;
                let _ = this.update(cx, |this, cx| this.gx_store_flow_folds_rest(cx));
            })
            .detach();
        }
        self.gx_store_build_flow_rows(cx);
    }

    /// Lets go of the rows whose fold has closed.
    fn gx_store_flow_folds_rest(&mut self, cx: &mut gpui::Context<Self>) {
        let flow = &mut self.native_sidebar.flow;
        flow.forget_resting_folds();
        let closing = &mut self.gx_store.flow_lanes.sidebar.closing;
        let before = closing.len();
        closing.retain(|fold| flow.is_folding(fold));
        if closing.len() != before {
            self.gx_store_build_flow_rows(cx);
        }
    }

    /// A coordinator row's own fold: its threads, or its older ones. Returns whether Flow has it.
    pub(super) fn gx_store_toggle_flow_threads(
        &mut self,
        chat: &str,
        older: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.gx_store.flow_lanes.running() {
            return false;
        }
        let chat = chat.to_string();
        let fold = match older {
            true => FlowFold::ThreadsOlder(chat),
            false => FlowFold::Threads(chat),
        };
        let open = self.gx_store_flow_fold_is_open(&fold);
        self.gx_store_set_flow_fold(fold, !open, cx);
        true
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
        if list
            .iter()
            .any(|list| list.flow_chats().chain(&list.on_rail).any(is_it))
        {
            // Its row is always there above the list, or it has a button on the rail instead.
            return true;
        }
        let Some((list, lane, chat)) = list.and_then(|list| {
            let (lane, chat) = row_of(&list, sidebar_session_id)?;
            Some((list, lane, chat))
        }) else {
            self.gx_store.flow_lanes.sidebar.reveal = Some(sidebar_session_id.to_string());
            return true;
        };
        let opened = self.gx_store.flow_lanes.sidebar.state.reveal(&list, &chat);
        if opened {
            self.gx_store_save_flow_sidebar(cx);
        }
        // As for a hidden project in Classic (gx-core `SidebarRevealPlan::show_hidden`).
        let hidden = lane.as_deref().and_then(|lane| list.lane(lane));
        if hidden.is_some_and(|lane| lane.hidden) && !self.gx_store.sidebar_ui.state().show_hidden {
            self.gx_store_apply_sidebar_ui_intent(SidebarUiIntent::ToggleShowHidden, cx);
        }
        let shown = lane.is_none_or(|lane| !self.gx_store_show_flow_lane(&list, &lane, cx));
        // Another Space brings the rows with it.
        if opened && shown {
            self.gx_store_build_flow_rows(cx);
        }
        true
    }

    /// Picks the Space of `lane` when another one is picked.
    fn gx_store_show_flow_lane(
        &mut self,
        list: &FlowList,
        lane: &str,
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
    /// whether Flow's list is the one shown. A chat in Ungrouped shows in every Space.
    pub(super) fn gx_store_flow_follow_space(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.gx_store.flow_lanes.running() {
            return false;
        }
        let lane = self
            .gx_store_flow_place(session)
            .and_then(|place| place.lane.clone());
        let follows = self
            .gx_store
            .sidebar_list
            .last_inputs
            .settings
            .sidebar_space_follow_active_session;
        if let (Some(list), Some(lane)) = (self.gx_store_flow_list(), lane.filter(|_| follows)) {
            self.gx_store_show_flow_lane(&list, &lane, cx);
        }
        true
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

fn is_row(chat: &FlowChat, sidebar_session_id: &str) -> bool {
    let row = chat.row.as_deref();
    row.is_some_and(|row| row.sidebar_session_id == sidebar_session_id)
}
