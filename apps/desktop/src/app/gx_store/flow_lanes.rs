//! What the strip of Ghostex Flow is worked out from: one lane for each project of Ghostex Classic's
//! sidebar, with today's chats in it. gx-core's `flow_lanes` decides what the list holds; this puts
//! the saved places (chat_places.rs) together with the lists of every computer that the Unified
//! sidebar keeps. flow_new_chats.rs says where a chat goes, flow_scope.rs what the picked Space has.
//!
//! Nothing here runs until this window shows Ghostex Flow, and it stops when it goes back to
//! Classic.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_gx_core::flow_lanes::{
    FLOW_UNGROUPED, FlowChat, FlowCopies, FlowEdit, FlowEditContext, FlowEditor, FlowHolds,
    FlowList, FlowNewChats, FlowScope, FlowSpaceRef, flow_list, flow_scope,
};
use ghostex_gx_core::unified_sidebar::unified_space_scope;
use ghostex_gx_core::{
    ChangeSummary, MergedProjectRow, PresentationStore, SessionKey, SidebarInputs, SidebarView,
    merged_projects_as_drawn,
};
use gpui::App;
use serde_json::json;

use super::host::now_ms;
use super::unified_sidebar::flow_machines;
use crate::GhostexGpuiApp;

/// The strip of the chats with Ghostex AI, which has a line of its own in the sidebar.
pub(crate) const GHOSTEX_AI_STRIP: &str = "ghostex-ai";
/// The strip of the chats without a project.
pub(crate) const NO_PROJECT_STRIP: &str = FLOW_UNGROUPED;

/// A snooze can end later than a timer should wait at once.
const LONGEST_WAIT_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Default)]
pub(crate) struct FlowLanesHost {
    /// This window shows Ghostex Flow, so the list is kept up to date.
    running: bool,
    /// `None` until the saved places are read, so no chat shows in a strip it is not in.
    pub(super) list: Option<Arc<FlowList>>,
    /// Where each open or listed session is in `list`.
    pub(super) places: HashMap<SessionKey, FlowPlace>,
    /// The strips of terminals that were opened there though their project has another one, until
    /// `places` says the same. A row that waits for its session has no other place.
    pub(super) put: HashMap<SessionKey, String>,
    deadline_booked: Option<u64>,
    /// The list changed while the islands were sliding; it waits for them to stop.
    pub(super) held: bool,
    /// So did something the rows show; it is in the store's changes until then.
    held_update: bool,
    /// The sidebar's rows `list` has its order from, and whether they stood without folders.
    ordered_by: (Vec<MergedProjectRow>, bool),
    /// What the Space row has picked of them.
    pub(super) scope: FlowScope,
    /// Which of the strips of Home the sidebar lists, while its Active projects are picked.
    pub(super) home_listed: HomeListed,
    /// When a new chat was asked for that is not there yet.
    pub(super) asked: Option<Instant>,
}

/// Whether the sidebar lists Ghostex AI and the chats without a project.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HomeListed {
    pub(crate) ghostex_ai: bool,
    pub(crate) no_project: bool,
}

/// A chat's id in the list and the strip it is in.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FlowPlace {
    pub(crate) chat: String,
    pub(crate) lane: String,
    /// The user put it there, or the coordinator it goes with, and it is no strip of its own.
    pub(crate) brought: bool,
}

impl GhostexGpuiApp {
    /// The strips of every Space and the chats without a project, or `None` until they are read.
    pub(crate) fn gx_store_flow_list(&self) -> Option<Arc<FlowList>> {
        self.gx_store.flow_lanes.list.clone()
    }

    /// Where a session is in the list; `None` when no list has it.
    pub(crate) fn gx_store_flow_place(&self, session: &SessionKey) -> Option<&FlowPlace> {
        self.gx_store.flow_lanes.places.get(session)
    }

    /// What the Space of `lane` holds; `None` for a lane outside every Space, and for a GBot's.
    pub(crate) fn gx_store_flow_holds_of(&self, lane: &str) -> Option<FlowHolds> {
        if self.gx_store_flow_list()?.lane(lane)?.is_gbots() {
            return None;
        }
        let space = self.gx_store_flow_space_of(lane)?;
        (!space.id.is_empty()).then(|| self.gx_store_flow_space_holds(&space))?
    }

    pub(crate) fn gx_store_flow_space_holds(&self, space: &FlowSpaceRef) -> Option<FlowHolds> {
        let spaces = known_spaces(self.gx_store.flow_lanes.list.as_ref()?);
        Some(self.gx_store_chat_places()?.space_holds(space, &spaces))
    }

    /// Makes `edits` as one change. It shows at once; gxserver saves it, tells the other clients and
    /// syncs it to the user's other computers. A change that can't be made says why.
    pub(crate) fn gx_store_edit_flow_lanes(
        &mut self,
        edits: Vec<FlowEdit>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_change_flow_lanes(edits, None, cx);
    }

    /// The same with a notice that offers to undo it, beside the sidebar row `row`.
    pub(crate) fn gx_store_edit_flow_lanes_with_undo(
        &mut self,
        edits: Vec<FlowEdit>,
        row: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_change_flow_lanes(edits, Some(row), cx);
    }

    fn gx_store_change_flow_lanes(
        &mut self,
        edits: Vec<FlowEdit>,
        undo_beside: Option<Option<String>>,
        cx: &mut gpui::Context<Self>,
    ) {
        let places = self.gx_store_chat_places();
        let (Some(places), Some(list)) = (places, &self.gx_store.flow_lanes.list) else {
            return;
        };
        let names = list.names(&edits);
        let token = uuid::Uuid::new_v4().simple().to_string();
        let spaces = known_spaces(list);
        match places.apply(&edits, &names, &shown_only(&token, &spaces)) {
            Ok(applied) if applied.document == *places => {}
            Ok(applied) => {
                self.gx_store_set_chat_places(Some(applied.document), cx);
                let change = json!({ "edits": edits, "names": names });
                let beside = undo_beside.map(|row| super::chat_places::ChatPlaceNotice {
                    row,
                    ..Default::default()
                });
                self.gx_store_send_chat_place(change, beside, cx);
            }
            Err(reason) => self.gx_store_chat_not_moved(&reason, cx),
        }
    }

    /// The saved places were read or changed.
    pub(super) fn gx_store_flow_places_changed(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.flow_lanes.running {
            self.gx_store_build_flow_list(cx);
        }
    }

    /// The store moved, or this window switched between Classic and Flow: the strips follow. The
    /// sidebar itself is Ghostex Classic's in both, and `moved` says that the lists of the computers
    /// that it draws from did.
    pub(super) fn gx_store_flow_strips_changed(
        &mut self,
        moved: bool,
        changes: &ChangeSummary,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_follow_sign_ins(changes, cx);
        if !self.islands_on() {
            if self.gx_store.flow_lanes.running {
                self.gx_store.flow_lanes = FlowLanesHost::default();
            }
            return;
        }
        let starts = !std::mem::replace(&mut self.gx_store.flow_lanes.running, true);
        if starts {
            self.gx_store_read_chat_places(cx);
        }
        if starts
            || moved
            || self.gx_store_flow_order_changed()
            || self.gx_store_flow_chat_changed(changes)
        {
            self.gx_store_build_flow_list(cx);
        } else {
            self.gx_store_follow_flow_scope(cx);
        }
    }

    /// Whether the sidebar has its projects in another order than the strips. A drag there changes no
    /// computer's own list when it moves a project of another computer.
    fn gx_store_flow_order_changed(&self) -> bool {
        let store = &self.gx_store;
        let (rows, flat) = &store.flow_lanes.ordered_by;
        *rows != store.sidebar_list.view().merged_project_rows
            || *flat
                != active_projects_picked(
                    store.core.presentation(),
                    &store.sidebar_list.last_inputs,
                )
    }

    fn gx_store_flow_chat_changed(&self, changes: &ChangeSummary) -> bool {
        let list = self.gx_store.flow_lanes.list.as_deref();
        let listed = |key: &SessionKey| {
            let rows = list.into_iter().flat_map(FlowList::flow_chats);
            let mut rows = rows.filter_map(|chat| chat.row.as_deref());
            rows.any(|row| row.key.as_ref() == Some(key))
        };
        let mut changed = changes
            .sessions_changed
            .iter()
            .chain(&changes.sessions_removed);
        changed.any(|key| listed(key) || self.gx_store_is_flow_chat(key))
    }

    /// Whether the sidebar's update waits because islands slide.
    ///
    /// CDXC:Islands 2026-12-23 WHY: A swipe that ends on another island moves the focus halfway through, and with many projects the rows and menus built for that took longer than several frames, so the slide stuttered.
    pub(super) fn gx_store_flow_holds_update(&mut self, cx: &App) -> bool {
        let holds = self.gx_store.flow_lanes.list.is_some() && self.islands_sliding(cx);
        self.gx_store.flow_lanes.held_update |= holds;
        holds
    }

    /// The islands came to rest. The lists take their turn once that frame is on screen: with many
    /// projects they are longer than a frame, and built within it they held it back.
    pub(crate) fn gx_store_flow_slide_ended(&mut self, cx: &mut gpui::Context<Self>) {
        let host = &self.gx_store.flow_lanes;
        if host.held || host.held_update {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| this.gx_store_flow_after_slide(cx));
            })
            .detach();
        }
    }

    /// The islands stopped sliding, or the window left them: what changed meanwhile shows.
    pub(crate) fn gx_store_flow_after_slide(&mut self, cx: &mut gpui::Context<Self>) {
        let host = &mut self.gx_store.flow_lanes;
        let list = std::mem::take(&mut host.held);
        if std::mem::take(&mut host.held_update) {
            self.gx_store_update_sidebar_list(cx);
        }
        if list {
            self.gx_store_build_flow_list(cx);
        }
    }

    pub(crate) fn gx_store_build_flow_list(&mut self, cx: &mut gpui::Context<Self>) {
        if self.islands_sliding(cx) {
            self.gx_store.flow_lanes.held = true;
            return;
        }
        let store = &mut self.gx_store;
        let Some(places_saved) = store.sidebar_list.last_inputs.host.chat_places.clone() else {
            return;
        };
        let (core, list_inputs) = (&store.core, &store.sidebar_list.last_inputs);
        // The computers in Classic's order, this one first: whose place in it a project takes.
        let views = store.unified_sidebar.lane_views();
        let views: HashMap<_, _> = views.map(|view| (view.0, view)).collect();
        let machines = flow_machines(core, list_inputs);
        let views = machines
            .iter()
            .filter_map(|(machine, _)| views.get(machine).copied());
        let presentation = core.presentation();
        let strips = places_saved.for_strips();
        let rows = store.sidebar_list.view().merged_project_rows.clone();
        let flat = active_projects_picked(presentation, list_inputs);
        let drawn = merged_projects_as_drawn(presentation, list_inputs, &rows, flat);
        let list = flow_list(
            presentation,
            list_inputs,
            &drawn,
            views,
            &strips,
            &FlowNewChats::default(),
            FlowCopies::listed_by(&list_inputs.settings),
            now_ms(),
        );
        let deadline = list.deadline_ms;
        store.flow_lanes.ordered_by = (rows, flat);
        store.flow_lanes.places = places(&list);
        let listed = &store.flow_lanes.places;
        let there = |session: &SessionKey, lane: &String| {
            listed.get(session).is_some_and(|place| place.lane == *lane)
        };
        store
            .flow_lanes
            .put
            .retain(|session, lane| !there(session, lane));
        store.flow_lanes.scope = flow_scope(presentation, list_inputs, &list);
        store.flow_lanes.home_listed = home_listed(store.sidebar_list.view());
        let first = store.flow_lanes.list.replace(Arc::new(list)).is_none();
        self.gx_store_book_flow_deadline(deadline, cx);
        self.islands_follow_lanes(cx);
        if first {
            // Whose strip it is, and which sign-ins a page opens with, was not known until now.
            self.islands_follow_project(cx);
            self.retry_island_pages(cx);
        }
    }

    /// Builds the list again at `deadline`: the next snoozed chat wakes, or one stops being recent.
    fn gx_store_book_flow_deadline(&mut self, deadline: Option<u64>, cx: &mut gpui::Context<Self>) {
        let host = &mut self.gx_store.flow_lanes;
        if host.deadline_booked == deadline {
            return;
        }
        host.deadline_booked = deadline;
        let Some(deadline) = deadline else {
            return;
        };
        let wait = deadline
            .saturating_sub(now_ms())
            .clamp(250, LONGEST_WAIT_MS);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(wait))
                .await;
            let _ = this.update(cx, |this, cx| {
                let host = &mut this.gx_store.flow_lanes;
                if host.deadline_booked == Some(deadline) {
                    host.deadline_booked = None;
                    this.gx_store_build_flow_list(cx);
                }
            });
        })
        .detach();
    }
}

pub(super) fn home_listed(view: &SidebarView) -> HomeListed {
    let is_listed = |id: &str| view.order.iter().any(|item| item.id == id);
    let no_project = view.groups.iter().any(|group| {
        let project = group.core.project_context.as_ref();
        project.is_some_and(|project| project.is_no_project) && is_listed(&group.core.group_id)
    });
    HomeListed {
        // A computer without a home project has its own row for it, under every Space.
        ghostex_ai: !view.home_headers.is_empty()
            || (view.chiefs.iter())
                .any(|chief| !view.machines_with_home.contains(&chief.machine_id)),
        no_project,
    }
}

/// Whether the sidebar lists the Active projects, which have no folders.
fn active_projects_picked(store: &PresentationStore, list_inputs: &SidebarInputs) -> bool {
    unified_space_scope(store, list_inputs).is_some_and(|scope| scope.is_active_projects())
}

/// The context of a change shown before gxserver answers; the answer brings the saved one.
fn shown_only<'a>(token: &'a str, spaces: &'a [FlowSpaceRef]) -> FlowEditContext<'a> {
    FlowEditContext {
        server_id: "",
        by: FlowEditor::default(),
        at_ms: now_ms(),
        token,
        spaces,
    }
}

/// The Spaces the list shows, as saved facts name them. Home has accounts and apps like the others.
fn known_spaces(list: &FlowList) -> Vec<FlowSpaceRef> {
    let spaces = list.spaces.iter().map(|at| at.space.clone());
    let spaces = spaces.filter(|space| !space.id.is_empty() && !space.is_home());
    std::iter::once(FlowSpaceRef::home())
        .chain(spaces)
        .collect()
}

fn places(list: &FlowList) -> HashMap<SessionKey, FlowPlace> {
    let mut places = HashMap::new();
    for lane in list.lanes() {
        // A strip that is one chat's own is where that chat belongs.
        let lead = lane.coordinator.iter();
        lead.for_each(|chat| place(&mut places, &lane.id, chat, chat.by_hand && !lane.own));
        for chat in &lane.chats {
            place(&mut places, &lane.id, chat, chat.by_hand);
        }
    }
    // One with Flow itself, from before the sidebar was Classic's, has no row there.
    for chat in list.ghostex_ai.iter().chain(list.flow_chats()) {
        place(&mut places, GHOSTEX_AI_STRIP, chat, chat.by_hand);
    }
    for chat in list.recent.iter().chain(&list.more) {
        place(&mut places, NO_PROJECT_STRIP, chat, chat.by_hand);
    }
    places
}

fn place(places: &mut HashMap<SessionKey, FlowPlace>, lane: &str, chat: &FlowChat, brought: bool) {
    if let Some(key) = chat.row.as_deref().and_then(|row| row.key.clone()) {
        let place = FlowPlace {
            chat: chat.id.clone(),
            lane: lane.to_string(),
            brought,
        };
        places.insert(key, place);
    }
    for thread in &chat.threads {
        place(places, lane, thread, brought || thread.by_hand);
    }
}
