//! Chats made in a lane of Ghostex Flow. gxserver makes a chat in a project, which may be in
//! another lane (or the lane has none), so this remembers where it was asked for and shows it
//! there. That is saved once something is typed in it: a chat left empty is removed again
//! (draft_arrivals.rs) and leaves nothing behind. Until then its computer's gxserver is told the
//! lane, since the chat starts on the accounts of that lane's Space.
//!
//! New lane is such a chat too: it opens a lane of its own, which is saved with its first message,
//! and it runs on the main computer (the decision is in gx-core `flow_lanes/open_project.rs`).

use std::collections::HashMap;

use ghostex_gx_core::flow_lanes::{
    FLOW_UNGROUPED, FlowEdit, FlowLane, FlowNewChat, FlowNewChats, flow_chat_ref,
    flow_lane_projects, made_lane_id,
};
use ghostex_gx_core::unified_sidebar::{UnifiedChoiceMachine, UnifiedProjectChoice};
use ghostex_gx_core::{LOCAL_MACHINE_ID, MachineId, ProjectKey, SessionKey, is_pending_session_id};
use serde_json::{Value, json};
use web_time::{Duration, Instant};

use super::draft_arrivals::presentation_draft_is_untouched;
use super::host::now_ms;
use super::rpc::gx_rpc;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::model::NativeSidebarRevealRequest;

/// A chat that takes longer than this to be made was not made for what was asked here.
const MAKING: Duration = Duration::from_secs(60);
/// gxserver knows a coordinator by its first message; until then this client does.
const TAKES_OVER: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(crate) struct FlowNewChatsHost {
    /// Asked for, and not made yet.
    making: Option<Making>,
    made: HashMap<SessionKey, Made>,
    /// The one picked in Settings > Sync, another than this.
    pub(super) main_computer: Option<MainComputer>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct MainComputer {
    server_id: String,
    name: String,
}

impl MainComputer {
    pub(super) fn from_wire(wire: &Value) -> Option<Self> {
        let text = |key: &str| Some(wire.get(key)?.as_str()?.to_string());
        Some(Self {
            server_id: text("serverId")?,
            name: text("name")?,
        })
    }
}

struct Making {
    project: ProjectKey,
    chat: FlowNewChat,
    since: Instant,
}

struct Made {
    chat: FlowNewChat,
    /// The lane its gxserver knows of.
    told: Option<String>,
    since: Instant,
    /// Its place is saved.
    placed: bool,
    /// It was in the window when the app closed, so what it is now may have been decided since.
    restored: bool,
    sent: Option<Instant>,
}

/// `None` for no lane, wherever its project is.
fn in_lane(lane: Option<String>) -> FlowNewChat {
    FlowNewChat {
        lane: Some(lane.unwrap_or_else(|| FLOW_UNGROUPED.to_string())),
        ..FlowNewChat::default()
    }
}

/// Says in `params`, which make a chat, what lane it is made in.
fn say_made_in(chat: &FlowNewChat, instead_of: Option<&str>, params: &mut Value) {
    if let Some(lane) = &chat.lane {
        params["runtimeSettings"]["flowLane"] = json!(lane);
    }
    if let Some(space) = &chat.opens {
        params["runtimeSettings"]["newLane"] = json!({
            "id": chat.lane,
            "space": space,
            "insteadOf": instead_of,
        });
    }
}

impl FlowNewChatsHost {
    /// The chats as the list takes them, by what it knows each one by.
    pub(super) fn listed(&self, server_id: impl Fn(&SessionKey) -> Option<String>) -> FlowNewChats {
        self.made
            .iter()
            .filter_map(|(session, made)| {
                let id = flow_chat_ref(
                    &server_id(session)?,
                    &session.project_id,
                    &session.session_id,
                );
                Some((id, made.chat.clone()))
            })
            .collect()
    }
}

impl GhostexGpuiApp {
    /// An empty chat in `lane`, in its main project; `leads` makes its first message start the
    /// lane's coordinator. One that is there already and still empty opens again.
    pub(crate) fn gx_store_start_flow_chat(
        &mut self,
        lane: &str,
        leads: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(list) = self.gx_store_flow_list() else {
            return;
        };
        let Some(lane) = list.lane(lane) else {
            return;
        };
        if !lane.can_start_chat() {
            return;
        }
        let project = self.gx_store_flow_lane_project(lane);
        let project = project.or_else(|| self.gx_store_no_project());
        let chat = FlowNewChat {
            lane: Some(lane.id.clone()),
            leads,
            opens: None,
        };
        if let Some(project) = project {
            self.gx_store_make_flow_chat(project, chat, cx);
        }
    }

    /// The project a lane works in.
    pub(crate) fn gx_store_flow_lane_project(&self, lane: &FlowLane) -> Option<ProjectKey> {
        let projects = flow_lane_projects(self.gx_store.core.presentation(), lane);
        // A lane without a project of its own goes on where its last chat was.
        let last_chat = || {
            let chats = lane.coordinator.iter().chain(&lane.chats);
            let chats = chats.filter(|chat| !chat.is_out_of_reach());
            let last = chats.max_by_key(|chat| chat.last_used_ms)?;
            Some(last.row.as_ref()?.key.as_ref()?.project_key())
        };
        // A chat's own lane works where that chat does.
        let lead = || {
            let lead = lane.coordinator.as_ref().filter(|_| lane.own)?;
            Some(lead.row.as_ref()?.key.as_ref()?.project_key())
        };
        let project = projects.into_iter().next();
        project.or_else(lead).or_else(last_chat)
    }

    /// New lane: the empty chat of a coordinator in a lane of its own, first in the picked Space, on
    /// the main computer. While that one can't be reached it is on this one, and says so. A new
    /// lane that is there already and still empty opens again.
    pub(crate) fn gx_store_start_new_lane(&mut self, cx: &mut gpui::Context<Self>) {
        let empty = self.gx_store.flow_lanes.new_chats.made.iter();
        let mut empty = empty.filter(|(session, made)| {
            made.chat.opens.is_some()
                && self.gx_store_flow_place(session).is_some()
                && self.gx_store_draft_chat_view_untouched(session, cx)
        });
        let shown = |session: &SessionKey| {
            let lane = self.gx_store_flow_lane_of(session).flatten()?;
            let list = self.gx_store_flow_list()?;
            Some(self.gx_store_flow_scope().has(&list, &lane))
        };
        let empty = empty.find(|(session, _)| shown(session) == Some(true));
        if let Some(session) = empty.map(|(session, _)| session.to_sidebar_session_id()) {
            self.open_flow_chat(&session, cx);
            let _ = self.gx_store_flow_reveal(&session, cx);
            return;
        }
        let choice = self.gx_store_no_project_choice(LOCAL_MACHINE_ID);
        let Some(choice) = choice else {
            return;
        };
        let main = self.gx_store_other_main_computer();
        let on_main = main.and_then(|main| self.gx_store_reached_main_computer(main, &choice));
        let project = match on_main {
            Some(machine) => ProjectKey {
                machine: MachineId::Remote(machine.machine_id.clone()),
                project_id: machine.project_id.clone(),
            },
            None => match self.gx_store_no_project() {
                Some(project) => project,
                None => return,
            },
        };
        let space = self.gx_store_flow_scope().space.clone();
        let making = Making {
            project: project.clone(),
            chat: FlowNewChat {
                lane: Some(made_lane_id(&uuid::Uuid::new_v4().simple().to_string())),
                leads: true,
                opens: Some(space.unwrap_or_default()),
            },
            since: Instant::now(),
        };
        self.gx_store.flow_lanes.new_chats.making = Some(making);
        self.start_new_agent_session_in_group(project.to_sidebar_group_id(), cx);
    }

    /// The one picked in Settings > Sync, when that is not this one.
    fn gx_store_other_main_computer(&self) -> Option<&MainComputer> {
        let main = self.gx_store.flow_lanes.new_chats.main_computer.as_ref()?;
        let local = self.gx_store.core.presentation().loaded(&MachineId::Local);
        local
            .is_none_or(|local| local.server_id != main.server_id)
            .then_some(main)
    }

    fn gx_store_reached_main_computer<'a>(
        &self,
        main: &MainComputer,
        choice: &'a UnifiedProjectChoice,
    ) -> Option<&'a UnifiedChoiceMachine> {
        choice.machines.iter().find(|machine| {
            let id = MachineId::Remote(machine.machine_id.clone());
            let there = self.gx_store.core.presentation().loaded_live(&id);
            machine.connected
                && there.is_some_and(|there| there.server_id == main.server_id)
                // Its agents are read when it connects; without them nothing could start there.
                && self.gx_store_remote_sidebar_hud(&machine.machine_id).is_some()
        })
    }

    /// The main computer, which can't be reached, when `session` is a new lane's empty chat on this
    /// one. It may have come back, or gone, since the chat was made.
    pub(crate) fn gx_store_flow_started_instead_of(&self, session: &SessionKey) -> Option<&str> {
        let made = self.gx_store.flow_lanes.new_chats.made.get(session)?;
        if made.chat.opens.is_none() || session.machine != MachineId::Local {
            return None;
        }
        let main = self.gx_store_other_main_computer()?;
        let choice = self.gx_store_no_project_choice(LOCAL_MACHINE_ID)?;
        let reached = self.gx_store_reached_main_computer(main, &choice).is_some();
        (!reached).then_some(main.name.as_str())
    }

    /// `edits`, after those that make the lanes of theirs that are not saved yet.
    pub(super) fn gx_store_flow_opens_first(&mut self, edits: Vec<FlowEdit>) -> Vec<FlowEdit> {
        let host = &mut self.gx_store.flow_lanes;
        let mut all = Vec::new();
        for (session, made) in &mut host.new_chats.made {
            let named = made.chat.lane.as_deref().is_some_and(|lane| {
                let mut lanes = edits.iter().flat_map(FlowEdit::lanes);
                lanes.any(|named| named == lane)
            });
            // One still being made has an id nobody else knows.
            let unsaved = !made.placed && !is_pending_session_id(&session.session_id);
            let place = host.places.get(session).filter(|_| named && unsaved);
            let Some(opening) = place.and_then(|place| made.chat.opening(&place.chat)) else {
                continue;
            };
            made.placed = true;
            made.chat.opens = None;
            if !edits.contains(&opening) {
                all.push(opening);
            }
        }
        all.extend(edits);
        all
    }

    /// New chat, from its button or its key: in the project of the open chat, and beside it in its
    /// lane, or in no lane as it is. When that is in another Space, it goes in the lane used last in
    /// this one, or to Home when this one has no lanes.
    pub(crate) fn gx_store_start_flow_chat_beside_open(&mut self, cx: &mut gpui::Context<Self>) {
        let project = self
            .gx_store_new_session_default_group_id()
            .and_then(|group| ProjectKey::parse_sidebar_group_id(&group))
            .or_else(|| self.gx_store_no_project());
        let Some(project) = project else {
            return;
        };
        let open = self.gx_store.core.focus().focused_session.as_ref();
        let lane = open
            .filter(|session| session.project_key() == project)
            .and_then(|session| self.gx_store_flow_lane_of(session));
        if let Some(list) = self.gx_store_flow_list() {
            let presentation = self.gx_store.core.presentation();
            let scope = self.gx_store_flow_scope();
            let home = || {
                let has =
                    |lane: &&FlowLane| flow_lane_projects(presentation, lane).contains(&project);
                Some(list.lanes().find(has)?.id.clone())
            };
            let shows = match lane.clone().unwrap_or_else(home) {
                Some(lane) => scope.has(&list, &lane),
                None => scope.has_home(),
            };
            if !shows {
                let lanes = scope.lanes(&list, now_ms()).into_iter();
                let last = lanes.max_by_key(|lane| lane.last_used_ms);
                if let Some(last) = last.map(|lane| lane.id.clone()) {
                    self.gx_store_start_flow_chat(&last, false, cx);
                } else {
                    self.gx_store_start_loose_flow_chat(cx);
                }
                return;
            }
        }
        let chat = lane.map_or_else(FlowNewChat::default, in_lane);
        self.gx_store_make_flow_chat(project, chat, cx);
    }

    /// Whether New chat has what it needs: the lanes, the agents and a project to start in, which
    /// arrive one after the other as the app starts.
    pub(crate) fn gx_store_flow_chat_can_start(&self) -> bool {
        self.gx_store_flow_list().is_some()
            && self.gx_store_launch_hud().is_some()
            && self.gx_store_new_session_default_group_id().is_some()
    }

    /// Whether a chat was asked for and is not there yet.
    pub(crate) fn gx_store_flow_chat_comes(&self) -> bool {
        let host = &self.gx_store.flow_lanes.new_chats;
        let asked = host.making.as_ref();
        let presentation = self.gx_store.core.presentation();
        // The row that stands for it goes when it could not be made.
        let being_made = |session: &SessionKey| {
            is_pending_session_id(&session.session_id) && presentation.session(session).is_some()
        };
        asked.is_some_and(|making| making.since.elapsed() <= MAKING)
            || host.made.keys().any(being_made)
    }

    /// An empty chat that is in no lane.
    pub(crate) fn gx_store_start_loose_flow_chat(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(project) = self.gx_store_no_project() {
            self.gx_store_make_flow_chat(project, in_lane(None), cx);
        }
    }

    /// The user took a chat to `lane`, or out of its lane. Returns whether it is one whose place is
    /// not saved yet, so that is all there is to do.
    pub(crate) fn gx_store_flow_new_chat_goes(
        &mut self,
        session: &SessionKey,
        lane: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let made = &mut self.gx_store.flow_lanes.new_chats.made;
        let Some(made) = made.get_mut(session).filter(|made| !made.placed) else {
            return false;
        };
        made.chat.lane = in_lane(lane.map(str::to_string)).lane;
        made.chat.opens = None;
        self.gx_store_flow_tell_lane(session, cx);
        true
    }

    /// Says in `params`, which make the chat `pending` stands for, what lane it is made in.
    pub(crate) fn gx_store_flow_made_in(
        &mut self,
        pending: Option<&SessionKey>,
        params: &mut Value,
    ) {
        let instead_of = pending.and_then(|pending| self.gx_store_flow_started_instead_of(pending));
        let instead_of = instead_of.map(str::to_string);
        let made = &mut self.gx_store.flow_lanes.new_chats.made;
        if let Some(made) = pending.and_then(|pending| made.get_mut(pending)) {
            say_made_in(&made.chat, instead_of.as_deref(), params);
            made.told.clone_from(&made.chat.lane);
        }
    }

    /// The empty chat `was` starts again on another computer, which `params` ask for. Returns what
    /// it goes on with there, for [`Self::gx_store_flow_chat_went_on`].
    pub(crate) fn gx_store_flow_chat_goes_on(
        &mut self,
        was: &SessionKey,
        params: &mut Value,
    ) -> Option<FlowNewChat> {
        let made = self.gx_store.flow_lanes.new_chats.made.get(was)?;
        let mut chat = made.chat.clone();
        // Its own lane was saved when the user began to type, and goes with the chat it was: there
        // it opens another one.
        if made.placed {
            let list = self.gx_store_flow_list()?;
            let lane = self.gx_store_flow_lane_of(was)??;
            let own = list.lane(&lane).is_some_and(|lane| lane.own);
            chat.opens = own.then(|| self.gx_store_flow_space_of(&lane).unwrap_or_default());
            chat.lane = Some(match own {
                true => made_lane_id(&uuid::Uuid::new_v4().simple().to_string()),
                false => lane,
            });
        }
        // The user picked that computer.
        say_made_in(&chat, None, params);
        Some(chat)
    }

    /// It is `session` now.
    pub(crate) fn gx_store_flow_chat_went_on(
        &mut self,
        was: &SessionKey,
        session: SessionKey,
        chat: Option<FlowNewChat>,
    ) {
        self.gx_store.flow_lanes.new_chats.made.remove(was);
        if let Some(chat) = chat {
            self.gx_store_flow_keep_made(&session, chat);
        }
    }

    /// Tells the computer of `session`, still empty, the lane it was taken to.
    fn gx_store_flow_tell_lane(&mut self, session: &SessionKey, cx: &mut gpui::Context<Self>) {
        let loaded = self.gx_store.core.presentation().loaded(&session.machine);
        let Some(server) = loaded.map(|loaded| loaded.server_id.clone()) else {
            return;
        };
        let made = &mut self.gx_store.flow_lanes.new_chats.made;
        let Some(made) = made.get_mut(session) else {
            return;
        };
        if is_pending_session_id(&session.session_id)
            || made.chat.lane.is_none()
            || made.told == made.chat.lane
        {
            return;
        }
        made.told.clone_from(&made.chat.lane);
        let chat = flow_chat_ref(&server, &session.project_id, &session.session_id);
        let params = json!({ "madeIn": { chat: made.told } });
        let target = match session.machine.remote_id() {
            Some(machine) => match self.gpui_remote_gxserver_request_target(machine) {
                Some(target) => Some(target),
                None => return,
            },
            None => None,
        };
        // One that can't be told learns it with the chat's saved place.
        cx.spawn(async move |_, _| gx_rpc(target, "/api/updateFlowLanes", params).await)
            .detach();
    }

    fn gx_store_make_flow_chat(
        &mut self,
        project: ProjectKey,
        chat: FlowNewChat,
        cx: &mut gpui::Context<Self>,
    ) {
        let goes_in = |made: &Made| {
            let lane = made.chat.lane.as_ref()?;
            Some(self.gx_store_flow_lane_now(lane).unwrap_or(lane.clone()))
        };
        let host = &self.gx_store.flow_lanes.new_chats;
        let empty = host
            .made
            .iter()
            .find(|(session, made)| {
                goes_in(made) == chat.lane
                    && made.chat.leads == chat.leads
                    && session.project_key() == project
                    && self.gx_store_flow_place(session).is_some()
                    && self.gx_store_draft_chat_view_untouched(session, cx)
            })
            .map(|(session, _)| session.to_sidebar_session_id());
        if let Some(session) = empty {
            self.open_flow_chat(&session, cx);
            let _ = self.gx_store_flow_reveal(&session, cx);
            return;
        }
        let group = project.to_sidebar_group_id();
        self.gx_store.flow_lanes.new_chats.making = Some(Making {
            project,
            chat,
            since: Instant::now(),
        });
        self.start_new_agent_session_in_group(group, cx);
    }

    /// What is started next in the project of `group` goes in `lane`.
    pub(crate) fn gx_store_flow_starts_in(&mut self, group: &str, lane: String) {
        self.gx_store.flow_lanes.new_chats.making =
            ProjectKey::parse_sidebar_group_id(group).map(|project| Making {
                project,
                chat: in_lane(Some(lane)),
                since: Instant::now(),
            });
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

    /// This client made a chat: first the row that stands for it until gxserver answers, then the
    /// session `was` became.
    pub(crate) fn gx_store_flow_chat_made(
        &mut self,
        was: Option<&SessionKey>,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.gx_store.flow_lanes.running() {
            return;
        }
        self.gx_store_flow_reveal_new_chat(was, session);
        let host = &mut self.gx_store.flow_lanes.new_chats;
        if let Some(made) = was.and_then(|was| host.made.remove(was)) {
            host.made.insert(session.clone(), made);
            self.gx_store_flow_tell_lane(session, cx);
            return;
        }
        let asked = host.making.take_if(|making| {
            making.project == session.project_key() || making.since.elapsed() > MAKING
        });
        let asked = asked.filter(|making| making.since.elapsed() <= MAKING);
        let chat = match asked {
            Some(making) => Some(making.chat),
            None if was.is_none() => self.gx_store_flow_place_beside(session),
            None => None,
        };
        if let Some(chat) = chat {
            self.gx_store_flow_keep_made(session, chat);
        }
    }

    /// A chat forked from `source` is in the lane that one is in.
    pub(super) fn gx_store_flow_chat_forked(&mut self, source: &SessionKey, session: &SessionKey) {
        if !self.gx_store.flow_lanes.running() {
            return;
        }
        if let Some(lane) = self.gx_store_flow_lane_of(source) {
            self.gx_store_flow_keep_made(session, in_lane(lane));
        }
    }

    /// A terminal, a split or a chat made while an island has the focus goes beside it, in its lane.
    /// One asked for in another project goes where that project is.
    fn gx_store_flow_place_beside(&self, session: &SessionKey) -> Option<FlowNewChat> {
        let focused = self.islands_focused_session()?;
        let same = focused.project_key() == session.project_key();
        same.then(|| self.gx_store_flow_lane_of(focused).map(in_lane))?
    }

    fn gx_store_flow_keep_made(&mut self, session: &SessionKey, chat: FlowNewChat) {
        let made = Made {
            chat,
            told: None,
            since: Instant::now(),
            placed: false,
            restored: false,
            sent: None,
        };
        let host = &mut self.gx_store.flow_lanes.new_chats;
        host.made.insert(session.clone(), made);
    }

    /// Where a chat goes that has nothing in it yet, and whether the message in it starts a
    /// coordinator, for the window's saved layout.
    pub(crate) fn gx_store_flow_empty_chat(&self, session: &SessionKey) -> Option<FlowNewChat> {
        let made = self.gx_store.flow_lanes.new_chats.made.get(session)?;
        (!made.placed || made.chat.leads).then(|| made.chat.clone())
    }

    /// The same from the saved layout, after the app opened again.
    pub(crate) fn gx_store_flow_empty_chat_again(
        &mut self,
        session: SessionKey,
        chat: FlowNewChat,
    ) {
        self.gx_store_flow_keep_made(&session, chat);
        let made = &mut self.gx_store.flow_lanes.new_chats.made;
        if let Some(made) = made.get_mut(&session) {
            made.restored = true;
        }
    }

    /// Its row comes on screen once the list has it, unless it was replaced before it was drawn.
    fn gx_store_flow_reveal_new_chat(&mut self, was: Option<&SessionKey>, session: &SessionKey) {
        let row = session.to_sidebar_session_id();
        let waiting = &mut self.native_sidebar.pending_reveal;
        if let Some(was) = was {
            let was = was.to_sidebar_session_id();
            if let Some(waiting) = waiting.as_mut().filter(|waiting| waiting.session_id == was) {
                waiting.session_id = row;
            }
            return;
        }
        *waiting = Some(NativeSidebarRevealRequest {
            session_id: row.clone(),
            // Only reveal requests of the sidebar snapshot are numbered.
            request_id: 0,
            follows: false,
        });
        self.native_sidebar.scroll_animation = None;
        self.gx_store.flow_lanes.sidebar.reveal = Some(row);
    }

    /// Whether the first message of `session` starts a lane's coordinator.
    pub(crate) fn gx_store_flow_chat_leads(&self, session: &SessionKey) -> bool {
        let made = &self.gx_store.flow_lanes.new_chats.made;
        made.get(session).is_some_and(|made| made.chat.leads)
    }

    /// The lane `session` goes in: `Some(None)` for none, `None` when nobody can say yet.
    pub(crate) fn gx_store_flow_lane_of(&self, session: &SessionKey) -> Option<Option<String>> {
        let made = &self.gx_store.flow_lanes.new_chats.made;
        let asked = made.get(session).and_then(|made| made.chat.lane.as_deref());
        if asked == Some(FLOW_UNGROUPED) {
            return Some(None);
        }
        // The lane it was made in may be in another one by now, or gone.
        let now = asked.and_then(|lane| self.gx_store_flow_lane_now(lane));
        if now.is_some() {
            return Some(now);
        }
        match self.gx_store_flow_place(session) {
            Some(place) => Some(place.lane.clone()),
            None => asked.map(|lane| Some(lane.to_string())),
        }
    }

    /// Saves where the new chats are that are not empty any more, and lets go of what gxserver
    /// knows by now. Runs after every change of the list.
    pub(super) fn gx_store_flow_keep_new_chats(&mut self, cx: &mut gpui::Context<Self>) {
        let store = &mut self.gx_store;
        if store.flow_lanes.new_chats.made.is_empty() {
            return;
        }
        let Some(list) = store.flow_lanes.list.clone() else {
            return;
        };
        let presentation = store.core.presentation();
        let places = &store.flow_lanes.places;
        let mut place = Vec::new();
        store.flow_lanes.new_chats.made.retain(|session, made| {
            let Some(row) = presentation.session(session) else {
                return made.since.elapsed() < MAKING;
            };
            // The row that stands for a session still being made has an id nobody else knows.
            if is_pending_session_id(&session.session_id)
                || presentation_draft_is_untouched(row.as_ref())
            {
                made.restored = false;
                return true;
            }
            if made.restored {
                // Its lane is saved, or was decided since. What it starts is only known here.
                if !made.chat.leads || !row.is_draft {
                    return false;
                }
                made.restored = false;
                made.placed = true;
                made.chat.lane = None;
            }
            if let Some(lane) = made.chat.lane.as_ref().filter(|_| !made.placed) {
                let Some(known) = places.get(session) else {
                    return true;
                };
                let opening = made.chat.opening(&known.chat);
                place.push(opening.unwrap_or_else(|| {
                    list.put_chats(std::slice::from_ref(&known.chat), Some(lane))
                }));
                made.placed = true;
                made.chat.opens = None;
            }
            if !made.chat.leads || row.coordinator_role.is_some() {
                return false;
            }
            if row.is_draft {
                return true;
            }
            made.sent.get_or_insert_with(Instant::now).elapsed() < TAKES_OVER
        });
        for edit in place {
            self.gx_store_edit_flow_lanes(vec![edit], cx);
        }
    }

    fn gx_store_no_project(&self) -> Option<ProjectKey> {
        let local = self
            .gx_store
            .core
            .presentation()
            .loaded(&ghostex_gx_core::MachineId::Local)?;
        let row = super::unified_new_session::no_project_row(local.projects())?;
        Some(ProjectKey::local(row.project_id.clone()))
    }
}
