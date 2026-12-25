//! Ghostex Flow's lanes on this computer: the list with today's chats in it, and the way to change
//! it. gx-core's `flow_lanes` decides what the list holds; this reads the saved lanes from this
//! computer's gxserver, sends edits there and puts both together with the per-computer lists the
//! Unified sidebar keeps. The sidebar's rows are worked out in flow_sidebar.rs, and
//! flow_new_chats.rs has the chats made in a lane.
//!
//! Nothing here runs until this window shows Ghostex Flow, and it stops when it goes back to
//! Classic.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_core::flow_lanes::{
    FlowApplied, FlowChat, FlowDocument, FlowEdit, FlowEditContext, FlowEditor, FlowFiled,
    FlowHolds, FlowLane, FlowList, FlowNames, FlowSpaceRef, flow_list,
};
use ghostex_gx_core::{ChangeSummary, SessionKey};
use gpui::App;
use serde_json::{Value, json};

use super::flow_agent::FlowFindsHost;
use super::flow_new_chats::{FlowNewChatsHost, MainComputer};
use super::flow_sidebar::FlowSidebarHost;
use super::host::now_ms;
use super::lane_list::LaneListHost;
use super::rpc::gx_rpc;
use super::unified_sidebar::flow_machines;
use crate::GhostexGpuiApp;

/// What Flow files within this long is told in one notice.
const FILED_TOGETHER_MS: u64 = 60 * 1000;
/// A snooze can end later than a timer should wait at once.
const LONGEST_WAIT_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Default)]
pub(crate) struct FlowLanesHost {
    /// This window shows Ghostex Flow, so the list is kept up to date.
    running: bool,
    /// The saved lanes, with an edit on its way to gxserver already in them. `None` until the
    /// first read answers, so a merged lane never shows as the lanes it was made of.
    document: Option<FlowDocument>,
    pub(super) list: Option<Arc<FlowList>>,
    /// Where each open or listed session is in `list`.
    pub(super) places: HashMap<SessionKey, FlowPlace>,
    /// The newest read or edit sent; an older answer is dropped.
    request: u64,
    deadline_booked: Option<u64>,
    /// The lanes changed while the islands were sliding; the list waits for them to stop.
    pub(super) held: bool,
    /// So did something the rows show; it is in the store's changes until then.
    held_update: bool,
    /// Or only the web pages that have a row.
    pub(super) held_pages: bool,
    pub(super) sidebar: FlowSidebarHost,
    pub(super) drawn: LaneListHost,
    pub(super) new_chats: FlowNewChatsHost,
    pub(super) finds: FlowFindsHost,
    /// The chat with Flow this window opened last.
    pub(super) agent_chat: Option<SessionKey>,
}

/// A chat's id in the list and the lane it is in; `None` at Home.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FlowPlace {
    pub(crate) chat: String,
    pub(crate) lane: Option<String>,
}

impl GhostexGpuiApp {
    /// The lanes of every Space and the chats without one, or `None` until they are read.
    pub(crate) fn gx_store_flow_list(&self) -> Option<Arc<FlowList>> {
        self.gx_store.flow_lanes.list.clone()
    }

    /// The lane of every chat that is in one, and whether it leads it, by sidebar session id. Empty
    /// while this window shows Ghostex Classic, which has no lanes.
    pub(crate) fn gx_store_flow_lane_names(&self) -> HashMap<String, (String, bool)> {
        let Some(list) = &self.gx_store.flow_lanes.list else {
            return HashMap::new();
        };
        let named = |(lane, chat): (Option<&FlowLane>, &FlowChat)| {
            let lane = lane?;
            let key = chat.row.as_deref()?.key.as_ref()?;
            let leads = lane.coordinator.as_ref();
            let leads = leads.is_some_and(|lead| lead.id == chat.id);
            Some((key.to_sidebar_session_id(), (lane.name.clone(), leads)))
        };
        list.chats().into_iter().filter_map(named).collect()
    }

    /// Where a session is in the list; `None` when no list has it.
    pub(crate) fn gx_store_flow_place(&self, session: &SessionKey) -> Option<&FlowPlace> {
        self.gx_store.flow_lanes.places.get(session)
    }

    /// The lane that has the chats of `lane` now, which may have been merged into another; `None`
    /// when the list has none.
    pub(crate) fn gx_store_flow_lane_now(&self, lane: &str) -> Option<String> {
        let host = &self.gx_store.flow_lanes;
        let list = host.list.as_ref()?;
        let now = host.document.as_ref()?.resolve(lane);
        Some(list.lane(now)?.id.clone())
    }

    /// What the Space of `lane` holds; `None` for a lane outside every Space.
    pub(crate) fn gx_store_flow_holds_of(&self, lane: &str) -> Option<FlowHolds> {
        let space = self.gx_store_flow_space_of(lane)?;
        (!space.id.is_empty()).then(|| self.gx_store_flow_space_holds(&space))?
    }

    pub(crate) fn gx_store_flow_space_holds(&self, space: &FlowSpaceRef) -> Option<FlowHolds> {
        let host = &self.gx_store.flow_lanes;
        let spaces = known_spaces(host.list.as_ref()?);
        Some(host.document.as_ref()?.space_holds(space, &spaces))
    }

    /// Makes `edits` as one change. The list shows it at once; gxserver saves it, tells the other
    /// clients and syncs it to the user's other computers. A change that can't be made says why.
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
        // A lane that a chat opened is saved with the first change of it.
        let edits = self.gx_store_flow_opens_first(edits);
        let host = &self.gx_store.flow_lanes;
        let (Some(document), Some(list)) = (&host.document, &host.list) else {
            return;
        };
        let names = list.names(&edits);
        let token = uuid::Uuid::new_v4().simple().to_string();
        let spaces = known_spaces(list);
        let shown = document.apply(&edits, &names, &shown_only(&token, &spaces));
        let change = json!({ "edits": edits, "names": names });
        self.gx_store_show_flow_change(shown, change, undo_beside, cx);
    }

    /// The user's answer to Flow's merge suggestions, as one change. `later` is no answer: those
    /// come back another day.
    pub(super) fn gx_store_answer_flow_merges(
        &mut self,
        yes: Vec<String>,
        no: Vec<String>,
        later: Vec<String>,
        names: FlowNames,
        row: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(document) = &self.gx_store.flow_lanes.document else {
            return;
        };
        let token = uuid::Uuid::new_v4().simple().to_string();
        // A merge names no Space.
        let context = shown_only(&token, &[]);
        let mut shown = document.answer_flow_suggestions(&yes, &no, &names, &context);
        if let Ok(shown) = &mut shown {
            shown.document.put_off_flow_suggestions(&later, now_ms());
        }
        let answer = json!({ "yes": yes, "no": no, "later": later });
        let change = json!({ "suggestions": answer, "names": names });
        self.gx_store_show_flow_change(shown, change, Some(row), cx);
    }

    /// Shows what a change comes to, and sends it when it comes to anything.
    fn gx_store_show_flow_change(
        &mut self,
        shown: Result<FlowApplied, String>,
        change: Value,
        undo_beside: Option<Option<String>>,
        cx: &mut gpui::Context<Self>,
    ) {
        match shown {
            Ok(FlowApplied { document, .. }) => {
                if self.gx_store.flow_lanes.document.as_ref() == Some(&document) {
                    return;
                }
                self.gx_store.flow_lanes.document = Some(document);
                self.gx_store_build_flow_list(cx);
                self.gx_store_send_flow_change(change, undo_beside, cx);
            }
            Err(reason) => self.gx_store_flow_change_failed(&reason, cx),
        }
    }

    /// Takes back the change `id`, or the last one made on any computer.
    pub(crate) fn gx_store_undo_flow_change(
        &mut self,
        id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.gx_store.flow_lanes.running {
            if let Some(id) = id {
                self.gx_store_undo_chat_place(id, cx);
            }
            return;
        }
        let undo = id.map_or(json!(true), |id| json!(id));
        self.gx_store_send_flow_change(json!({ "undo": undo }), None, cx);
    }

    /// Takes back several changes, one after the other in this order. Those changed again since
    /// stay, and are only told about when nothing came back.
    pub(crate) fn gx_store_undo_flow_changes(
        &mut self,
        ids: Vec<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let request = self.gx_store.flow_lanes.next_request();
        cx.spawn(async move |this, cx| {
            let (mut undone, mut refused) = (None, None);
            for id in ids {
                match gx_rpc(None, "/api/updateFlowLanes", json!({ "undo": id })).await {
                    Ok(answer) => undone = Some(answer),
                    Err(error) => refused = Some(error.message),
                }
            }
            let _ = this.update(cx, |this, cx| match (undone, refused) {
                (Some(answer), _) => this.gx_store_flow_lanes_read(request, &answer, cx),
                (None, Some(reason)) => this.gx_store_flow_change_failed(&reason, cx),
                (None, None) => {}
            });
        })
        .detach();
    }

    fn gx_store_send_flow_change(
        &mut self,
        params: Value,
        undo_beside: Option<Option<String>>,
        cx: &mut gpui::Context<Self>,
    ) {
        let request = self.gx_store.flow_lanes.next_request();
        // Several merges at once name too many lanes for one line; the history has them all.
        let merges = params.pointer("/suggestions/yes").and_then(Value::as_array);
        let merges = merges.map(Vec::len).filter(|merges| *merges > 1);
        let several = merges.map(|merges| format!("Merged {merges} groups of lanes"));
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(None, "/api/updateFlowLanes", params).await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(answer) => {
                    this.gx_store_flow_lanes_read(request, &answer, cx);
                    let text = |key: &str| Some(answer.get(key)?.as_str()?.to_string());
                    if let (Some(row), Some(id), Some(said)) =
                        (undo_beside, text("edit"), several.or(text("text")))
                    {
                        this.lanes_undo_record(id, said, row, cx);
                    }
                }
                Err(error) => {
                    this.gx_store_flow_change_failed(&error.message, cx);
                    this.gx_store_refresh_flow_lanes(cx);
                }
            });
        })
        .detach();
    }

    fn gx_store_flow_change_failed(&mut self, reason: &str, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_workspace_action_toast("error", "Lanes not changed", reason, cx);
    }

    /// Reads the saved lanes: at the start, when this computer's gxserver is back, and when it says
    /// they changed (here, in the CLI, or on another computer).
    pub(super) fn gx_store_refresh_flow_lanes(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.gx_store.flow_lanes.running {
            self.gx_store_read_chat_places(cx);
            return;
        }
        let request = self.gx_store.flow_lanes.next_request();
        cx.spawn(async move |this, cx| {
            // While gxserver is away the list stays as it was; its return reads again.
            let params = json!({ "mainComputer": true });
            if let Ok(answer) = gx_rpc(None, "/api/readFlowLanes", params).await {
                let _ = this.update(cx, |this, cx| {
                    this.gx_store_flow_lanes_read(request, &answer, cx);
                });
            }
        })
        .detach();
    }

    fn gx_store_flow_lanes_read(
        &mut self,
        request: u64,
        answer: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = &mut self.gx_store.flow_lanes;
        let Some(wire) = answer.get("flowLanes").filter(|_| host.request == request) else {
            return;
        };
        let read = FlowDocument::from_wire(wire);
        // The answer to a change doesn't say it.
        if let Some(main) = answer.get("mainComputer") {
            host.new_chats.main_computer = MainComputer::from_wire(main);
        }
        let filed = host.document.as_ref().map(|was| newly_filed(was, &read));
        host.document = Some(read);
        self.gx_store_sign_ins_read(answer, cx);
        self.gx_store_build_flow_list(cx);
        self.flow_space_read_accounts(cx);
        match filed {
            // Which sign-ins a page opens with was not known until now.
            None => self.retry_island_pages(cx),
            Some(filed) if filed.is_empty() => {}
            Some(filed) => self.show_flow_filed(filed, cx),
        }
    }

    /// The store moved, or this window switched between Classic and Flow. Returns whether Flow's
    /// lanes are what the sidebar draws.
    pub(super) fn gx_store_flow_sidebar_changed(
        &mut self,
        changes: &ChangeSummary,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        self.gx_store_follow_sign_ins(changes, cx);
        if !self.islands_on() {
            if self.gx_store.flow_lanes.running {
                self.gx_store_stop_flow_sidebar(cx);
                let host = std::mem::take(&mut self.gx_store.flow_lanes);
                self.gx_store.flow_lanes = FlowLanesHost {
                    request: host.request + 1,
                    // The chats still empty are where they were when Flow comes back.
                    new_chats: host.new_chats,
                    ..FlowLanesHost::default()
                };
                self.gx_store.unified_sidebar.forget_lanes();
                // Classic's list has the chats where they were here from its first frame.
                self.gx_store_set_chat_places(host.document, cx);
            }
            return false;
        }
        let starts = !self.gx_store.flow_lanes.running;
        if starts {
            self.gx_store.flow_lanes.running = true;
            self.native_sidebar.unified = None;
            self.gx_store_start_flow_sidebar();
            self.gx_store_build_flow_rows(cx);
            self.gx_store_refresh_flow_lanes(cx);
            self.gx_store_set_chat_places(None, cx);
        }
        // Without the HUD no row can be drawn, and the lists would miss this change: they start
        // over once it is back, as the Unified sidebar's do.
        let Some(hud) = self.gx_store_sidebar_hud() else {
            self.gx_store.unified_sidebar.forget_lanes();
            return true;
        };
        let menu_host = self.gx_store_menu_host();
        let store = &mut self.gx_store;
        let (core, list_inputs) = (&store.core, &store.sidebar_list.last_inputs);
        let machines = flow_machines(core, list_inputs);
        let moved = store.unified_sidebar.update_lanes(
            core,
            list_inputs,
            &machines,
            changes,
            &menu_host,
            &hud,
            now_ms(),
        );
        // The chats with Flow are in none of those lists.
        let moved = moved || self.gx_store_flow_chat_changed(changes);
        if starts || moved || changes.side_state.any() {
            // A row may say something new that the list knows nothing of (its shortcut, the time).
            self.notify_native_sidebar(cx);
            self.gx_store_build_flow_list(cx);
        } else {
            self.gx_store_build_flow_rows(cx);
        }
        true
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
        if host.held || host.held_update || host.held_pages {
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
        let pages = std::mem::take(&mut host.held_pages);
        if std::mem::take(&mut host.held_update) {
            self.gx_store_update_sidebar_list(cx);
        }
        match list {
            true => self.gx_store_build_flow_list(cx),
            false if pages => self.gx_store_build_flow_rows(cx),
            false => {}
        }
        if pages {
            // The rows know nothing of the icons.
            self.notify_native_sidebar(cx);
        }
    }

    pub(crate) fn gx_store_build_flow_list(&mut self, cx: &mut gpui::Context<Self>) {
        if self.islands_sliding(cx) {
            self.gx_store.flow_lanes.held = true;
            return;
        }
        let store = &mut self.gx_store;
        let Some(document) = &store.flow_lanes.document else {
            return;
        };
        let (core, list_inputs) = (&store.core, &store.sidebar_list.last_inputs);
        // The computers in Classic's order, this one first: whose place in it a project takes.
        let views: HashMap<_, _> = store.unified_sidebar.lane_views().collect();
        let machines = flow_machines(core, list_inputs);
        let views = machines
            .iter()
            .filter_map(|(machine, _)| Some((machine, *views.get(machine)?)));
        let presentation = core.presentation();
        let new_chats = store.flow_lanes.new_chats.listed(|session| {
            let loaded = presentation.loaded(&session.machine)?;
            Some(loaded.server_id.clone())
        });
        let list = flow_list(
            presentation,
            list_inputs,
            views,
            document,
            &new_chats,
            now_ms(),
        );
        store.flow_lanes.places = places(&list);
        let was = store.flow_lanes.list.replace(Arc::new(list));
        self.gx_store_unfold_opened_lanes(was.as_deref(), cx);
        self.gx_store_build_flow_rows(cx);
        self.islands_follow_lanes(cx);
        self.gx_store_flow_keep_new_chats(cx);
    }

    /// Builds the list again at `deadline`: the next snoozed chat wakes, or one stops being recent.
    pub(super) fn gx_store_book_flow_deadline(
        &mut self,
        deadline: Option<u64>,
        cx: &mut gpui::Context<Self>,
    ) {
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

impl FlowLanesHost {
    pub(super) fn running(&self) -> bool {
        self.running
    }

    pub(super) fn document(&self) -> Option<&FlowDocument> {
        self.document.as_ref()
    }

    fn next_request(&mut self) -> u64 {
        self.request += 1;
        self.request
    }
}

/// The Spaces the list shows, as saved facts name them. Home has accounts and apps like the others.
fn known_spaces(list: &FlowList) -> Vec<FlowSpaceRef> {
    let spaces = list.spaces.iter().map(|at| at.space.clone());
    let spaces = spaces.filter(|space| !space.id.is_empty());
    std::iter::once(FlowSpaceRef::home())
        .chain(spaces)
        .collect()
}

/// What Flow filed by itself in the last minute, the last one first, when `read` has news of it.
fn newly_filed(was: &FlowDocument, read: &FlowDocument) -> Vec<FlowFiled> {
    let since = now_ms().saturating_sub(FILED_TOGETHER_MS);
    let filed = read.filed_by_flow(since);
    if filed.is_empty() {
        return filed;
    }
    let known = was.filed_by_flow(since);
    let is_known = |filed: &FlowFiled| known.iter().any(|known| known.edit == filed.edit);
    match filed.iter().all(is_known) {
        true => Vec::new(),
        false => filed,
    }
}

fn places(list: &FlowList) -> HashMap<SessionKey, FlowPlace> {
    let key = |chat: &FlowChat| chat.row.as_deref()?.key.clone();
    list.chats()
        .into_iter()
        .chain(list.flow_chats().map(|chat| (None, chat)))
        .filter_map(|(lane, chat)| {
            let place = FlowPlace {
                chat: chat.id.clone(),
                lane: lane.map(|lane| lane.id.clone()),
            };
            Some((key(chat)?, place))
        })
        .collect()
}
