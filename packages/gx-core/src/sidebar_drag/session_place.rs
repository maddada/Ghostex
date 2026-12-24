//! A chat dropped somewhere else in the list: with another project, or on a line of its own.
//!
//! CDXC:Sidebar 2026-12-24 DECISION:
//! User: "the idea is things should be fluid and i can drag sessions to other lanes", and (Q68) a drop changes only the chat's place: it keeps working in its own project, in Ghostex Classic as in Ghostex Flow. So coordinators, threads, terminals and drafts go too, a working agent is not asked about, and Undo or a drop on the chat's own project puts it back. This supersedes the decision of 2026-12-23, by which a chat dropped on another project moved into it; right-click Move to project still does that, as the same chat ("please i want switching between agents or handing over to be in the same chat").
//! The edge of a project, or of a Group of projects, counts as between two of them, and so does the empty space under the list: a chat dropped there stands on its own, with what it started. Kept from 2026-10-31 (Q865): dragging stays a Project sidebar feature.
//!
//! This check runs before `plan_session_move`, whose refusals (`pinnedAcrossGroups`,
//! `targetOfAnotherProject`) would otherwise answer first. A drop in the group a chat stands in
//! already is not this file's and keeps every rule it had.
//!
//! SEE-ALSO: packages/gx-core/src/sidebar_drag/session_drop.rs (the caller),
//! packages/gx-core/src/sidebar_view/placed_chats.rs (what draws the place),
//! packages/gx-core/src/flow_lanes/ (where it is saved),
//! apps/desktop/src/app/native_sidebar/drag.rs (the highlight and the line).

use std::collections::HashMap;

use serde_json::Value;

use crate::core::Core;
use crate::flow_lanes::{
    flow_chat_ref, flow_lane_of_group, group_lane_id, made_lane_id, project_lane_id, FlowChatMove,
    FlowDocument, FlowEdit, FlowEditContext, FlowNames, FlowSpaceRef, FLOW_UNGROUPED,
};
use crate::keys::ProjectKey;
use crate::sidebar_view::{
    owner_project_group_id, OrderItem, OrderKind, SessionRow, SidebarInputs, SidebarViewModel,
    SpaceView, ACTIVE_SPACE_ID, HOME_SPACE_ID, OTHER_SPACE_ID,
};

/// Set on a `moveSession` from the empty space under the last block.
pub const SESSION_DROP_ZONE_LIST_END: &str = "listEnd";
/// Set on a `moveSession` from the edge of a header: the place above or below it.
pub const SESSION_DROP_ZONE_ABOVE: &str = "above";
pub const SESSION_DROP_ZONE_BELOW: &str = "below";

/// A drop that gives a chat another place.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionPlace {
    /// For `/api/updateFlowLanes`.
    pub edits: Vec<FlowEdit>,
    pub names: FlowNames,
    pub lands: SessionPlaceLands,
    /// The row Undo sits beside.
    pub row: String,
}

/// What shows where the chat goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionPlaceLands {
    /// The header of this group lights up.
    On(String),
    /// On its own line above (or below) this row of the list.
    Beside { item: OrderItem, below: bool },
    /// On its own line in a list without projects.
    Alone,
}

/// What the check says about a drop.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionPlaceCheck {
    /// Where the chat stands already: the ordinary move rules answer it.
    Stays,
    /// This row can't go there, so nothing lights up and nothing happens.
    Refused(&'static str),
    Move(SessionPlace),
}

/// Answers a `moveSession` drop before any move rule does.
pub fn check_session_place(
    core: &Core,
    inputs: &SidebarInputs,
    model: &SidebarViewModel,
    command: &Value,
) -> SessionPlaceCheck {
    match plan_place(core, inputs, model, command) {
        Ok(Some(place)) => SessionPlaceCheck::Move(place),
        Ok(None) => SessionPlaceCheck::Stays,
        Err(reason) => SessionPlaceCheck::Refused(reason),
    }
}

fn plan_place(
    core: &Core,
    inputs: &SidebarInputs,
    model: &SidebarViewModel,
    command: &Value,
) -> Result<Option<SessionPlace>, &'static str> {
    let text = |key: &str| command.get(key).and_then(Value::as_str);
    if text("type") != Some("moveSession") {
        return Ok(None);
    }
    let (Some(session_id), Some(target)) = (text("sessionId"), text("groupId")) else {
        return Ok(None);
    };
    let list = List {
        core,
        model,
        document: inputs.host.chat_places.as_deref(),
        keys: model.project_lane_keys(core.presentation(), inputs),
    };
    let Some((from, row)) = model.group_of_row(session_id) else {
        // A web page's row has no session.
        return Err("notASession");
    };
    let view = model.view();
    let space = view.spaces.iter().find(|space| space.selected);
    let at_home = space.is_some_and(|space| space.id == HOME_SPACE_ID);
    let zone = text("zone");
    let is_list_end = zone == Some(SESSION_DROP_ZONE_LIST_END);
    let beside = match zone {
        // There are no lines of their own at Home.
        _ if at_home => None,
        Some(SESSION_DROP_ZONE_LIST_END) => view
            .order
            .iter()
            .rev()
            .find(|item| list.lane_of(item).is_some())
            .map(|item| (item.clone(), true)),
        Some(zone @ (SESSION_DROP_ZONE_ABOVE | SESSION_DROP_ZONE_BELOW)) => {
            let mut items = view.order.iter().filter(|item| item.id == target);
            let item = items.find(|item| list.lane_of(item).is_some());
            item.map(|item| (item.clone(), zone == SESSION_DROP_ZONE_BELOW))
        }
        _ => None,
    };
    let owner = |group: &str| owner_project_group_id(group).unwrap_or_else(|| group.to_string());
    let is_collection = view
        .collections
        .iter()
        .any(|known| known.collection_id == target);
    let is_between = beside.is_some() || is_list_end && !at_home;
    if !is_between && (is_collection || owner(target) == owner(from)) {
        return Ok(None);
    }
    let Some(document) = list.document.filter(|_| !inputs.settings.unified_sidebar) else {
        return Err("noPlaces");
    };
    let Some(chat) = list.chat_ref(row) else {
        return Err("otherComputer");
    };
    if row.is_chief || row.is_autopilot_supervisor || list.lane_of_group(&owner(from)).is_none() {
        return Err("staysWhereItIs");
    }
    // Active projects puts its rows in an order of its own.
    if is_between && space.is_some_and(|space| space.id == ACTIVE_SPACE_ID) {
        return Err("noPlacesHere");
    }
    let mut names = FlowNames::from([(chat.clone(), row.display_title.clone())]);
    let (edits, lands) = if is_between {
        let here = list.draws(&owner(from)).then_some(None);
        let space = here.unwrap_or_else(|| space.map(space_ref));
        let (edits, lands) = list.own_line(document, &chat, beside, space)?;
        for item in &view.order {
            names.extend(list.lane_of(item).zip(list.title_of(item)));
        }
        (edits, lands)
    } else {
        let target = match at_home && is_list_end {
            true => list.loose_group().ok_or("targetTakesNoChats")?,
            false => owner(target),
        };
        let lane = list.lane_of_group(&target).ok_or("targetTakesNoChats")?;
        names.extend(
            model
                .built_core(&target)
                .map(|core| (lane.clone(), core.title.clone())),
        );
        let edit = FlowEdit::PutChats {
            lane: Some(lane),
            chats: vec![FlowChatMove {
                chat: chat.clone(),
                home: list
                    .home_group_of(row)
                    .and_then(|home| list.lane_of_group(&home)),
            }],
        };
        (vec![edit], SessionPlaceLands::On(target))
    };
    if !changes(document, &edits, &names) {
        return Err("standsThere");
    }
    Ok(Some(SessionPlace {
        edits,
        names,
        lands,
        row: session_id.to_string(),
    }))
}

/// Where the menu of a chat can put it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionPlaceTo<'a> {
    /// Where it is when nobody puts it anywhere.
    Home,
    /// A line of its own under where it is.
    OwnLine,
    /// With the project of this group.
    Under(&'a str),
}

/// A project the menu can put a chat with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionPlaceProject {
    pub group_id: String,
    pub title: String,
    /// The computer it is on, for one of two with the same name.
    pub computer: Option<String>,
}

/// What the menu of a chat offers of the same.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionPlaceMenu {
    /// Show under project: the projects of every Space and computer that are not hidden, without
    /// the one it stands with, and No project last.
    pub projects: Vec<SessionPlaceProject>,
    /// The project (or whatever else) it goes back to, when it was put where it is.
    pub back_to: Option<String>,
    pub can_have_own_line: bool,
}

pub fn session_place_menu(
    core: &Core,
    inputs: &SidebarInputs,
    model: &SidebarViewModel,
    session_id: &str,
) -> SessionPlaceMenu {
    let to = |to| plan_session_place(core, inputs, model, session_id, to);
    SessionPlaceMenu {
        projects: projects_for(core, inputs, model, session_id).unwrap_or_default(),
        back_to: to(SessionPlaceTo::Home).and_then(|place| match place.lands {
            SessionPlaceLands::On(group) => Some(model.built_core(&group)?.title.clone()),
            _ => None,
        }),
        can_have_own_line: to(SessionPlaceTo::OwnLine).is_some(),
    }
}

fn projects_for(
    core: &Core,
    inputs: &SidebarInputs,
    model: &SidebarViewModel,
    session_id: &str,
) -> Option<Vec<SessionPlaceProject>> {
    let (list, from, row) = placed_row(core, inputs, model, session_id)?;
    let own = &row.key.as_ref()?.machine;
    let here = list.lane_of_group(&from)?;
    let hidden = &inputs.ui.hidden_items.group_ids;
    // The same repository on two computers is one place, so it is offered once.
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut found: Vec<(SessionPlaceProject, bool)> = Vec::new();
    for (group_id, machine, project) in model.placeable() {
        if project.worktree.is_some() || hidden.contains(group_id) {
            continue;
        }
        let Some(lane) = list.lane_of_group(group_id).filter(|lane| *lane != here) else {
            continue;
        };
        let Some(built) = model.built_core(group_id) else {
            continue;
        };
        let known = seen.get(&lane).copied();
        if known.is_some() && machine != own {
            continue;
        }
        let project = SessionPlaceProject {
            group_id: group_id.clone(),
            title: built.title.clone(),
            computer: built
                .remote_machine
                .as_ref()
                .map(|at| at.machine_name.clone()),
        };
        let entry = (project, lane == FLOW_UNGROUPED);
        match known {
            Some(at) => found[at] = entry,
            None => {
                seen.insert(lane, found.len());
                found.push(entry);
            }
        }
    }
    found.sort_by_key(|(_, is_loose)| *is_loose);
    let mut projects: Vec<SessionPlaceProject> =
        found.into_iter().map(|(project, _)| project).collect();
    // The one it stands with counts too, although it is not offered.
    let mut named: HashMap<String, usize> = HashMap::new();
    if let Some(built) = model.built_core(&from) {
        named.insert(built.title.clone(), 1);
    }
    for project in &projects {
        *named.entry(project.title.clone()).or_default() += 1;
    }
    for project in &mut projects {
        if named[&project.title] == 1 {
            project.computer = None;
        }
    }
    Some(projects)
}

/// The list, and the group and row of a chat that can be put elsewhere in it.
fn placed_row<'a>(
    core: &'a Core,
    inputs: &'a SidebarInputs,
    model: &'a SidebarViewModel,
    session_id: &str,
) -> Option<(List<'a>, String, &'a SessionRow)> {
    let document = inputs.host.chat_places.as_deref();
    let document = document.filter(|_| !inputs.settings.unified_sidebar)?;
    let (from, row) = model.group_of_row(session_id)?;
    if row.is_chief || row.is_autopilot_supervisor {
        return None;
    }
    let list = List {
        core,
        model,
        document: Some(document),
        keys: model.project_lane_keys(core.presentation(), inputs),
    };
    let from = owner_project_group_id(from).unwrap_or_else(|| from.to_string());
    list.lane_of_group(&from)?;
    Some((list, from, row))
}

/// Puts a chat where its menu says. `None` when it is there already or can't go.
pub fn plan_session_place(
    core: &Core,
    inputs: &SidebarInputs,
    model: &SidebarViewModel,
    session_id: &str,
    to: SessionPlaceTo,
) -> Option<SessionPlace> {
    let (list, _, row) = placed_row(core, inputs, model, session_id)?;
    let document = list.document?;
    let chat = list.chat_ref(row)?;
    let mut names = FlowNames::from([(chat.clone(), row.display_title.clone())]);
    let home = list.home_group_of(row);
    let group = match to {
        SessionPlaceTo::OwnLine => None,
        SessionPlaceTo::Home => Some(home.clone()?),
        SessionPlaceTo::Under(group) => Some(group.to_string()),
    };
    let (edits, lands) = if let Some(group) = group {
        let lane = list.lane_of_group(&group)?;
        names.insert(lane.clone(), model.built_core(&group)?.title.clone());
        let edit = FlowEdit::PutChats {
            lane: Some(lane),
            chats: vec![FlowChatMove {
                chat,
                home: home.and_then(|home| list.lane_of_group(&home)),
            }],
        };
        (vec![edit], SessionPlaceLands::On(group))
    } else {
        if document.own_lane_of(&chat).is_some() {
            return None;
        }
        list.own_line(document, &chat, None, None).ok()?
    };
    changes(document, &edits, &names).then(|| SessionPlace {
        edits,
        names,
        lands,
        row: session_id.to_string(),
    })
}

/// Whether anything comes of `edits`: a thread follows its coordinator and a chat its project, so
/// some drops change nothing.
fn changes(document: &FlowDocument, edits: &[FlowEdit], names: &FlowNames) -> bool {
    let context = FlowEditContext {
        token: "drop",
        ..FlowEditContext::default()
    };
    let applied = document.apply(edits, names, &context);
    applied.is_ok_and(|applied| applied.document != *document)
}

/// The Space as a saved place names it; Other is outside them.
fn space_ref(space: &SpaceView) -> FlowSpaceRef {
    if space.id == OTHER_SPACE_ID {
        return FlowSpaceRef::default();
    }
    FlowSpaceRef {
        id: space.id.clone(),
        name: space.name.clone(),
    }
}

struct List<'a> {
    core: &'a Core,
    model: &'a SidebarViewModel,
    document: Option<&'a FlowDocument>,
    /// What each project is called in the document, by its group.
    keys: HashMap<String, String>,
}

impl List<'_> {
    fn chat_ref(&self, row: &SessionRow) -> Option<String> {
        let key = row.key.as_ref()?;
        let loaded = self.core.presentation().loaded(&key.machine)?;
        Some(flow_chat_ref(
            &loaded.server_id,
            &key.project_id,
            &key.session_id,
        ))
    }

    /// The lane a project or a chat's own line is; `ungrouped` for the chats without a project.
    /// `None` takes no chats: Ghostex AI, bots and what else has a list of its own.
    fn lane_of_group(&self, group: &str) -> Option<String> {
        if let Some(lane) = flow_lane_of_group(group) {
            return Some(lane.to_string());
        }
        if let Some(key) = self.keys.get(group) {
            return Some(project_lane_id(key));
        }
        let project = self.model.built_core(group)?.project_context.as_ref()?;
        project.is_no_project.then(|| FLOW_UNGROUPED.to_string())
    }

    /// The lane a row of the list is, among which a chat can have its own line.
    fn lane_of(&self, item: &OrderItem) -> Option<String> {
        if item.kind == OrderKind::Collection {
            return Some(group_lane_id(&item.id));
        }
        self.lane_of_group(&item.id)
            .filter(|lane| lane != FLOW_UNGROUPED)
    }

    fn title_of(&self, item: &OrderItem) -> Option<String> {
        if item.kind == OrderKind::Project {
            return Some(self.model.built_core(&item.id)?.title.clone());
        }
        let mut collections = self.model.view().collections.iter();
        let collection = collections.find(|known| known.collection_id == item.id)?;
        Some(collection.title.clone())
    }

    /// Whether the picked Space has this group.
    fn draws(&self, group: &str) -> bool {
        self.model.view().group(group).is_some()
    }

    fn loose_group(&self) -> Option<String> {
        let mut groups = self.model.view().groups.iter();
        let loose = groups.find(|group| {
            let project = group.core.project_context.as_ref();
            project.is_some_and(|project| project.is_no_project)
        })?;
        Some(loose.core.group_id.clone())
    }

    /// Where the chat is when nobody puts it anywhere: with what started it, or else its project.
    fn home_group_of(&self, row: &SessionRow) -> Option<String> {
        let parent = row.coordinator_parent.as_ref();
        let parent = parent.filter(|_| !row.is_only_linked());
        let parent = parent.and_then(|parent| {
            let (group, _) = self.model.group_of_row(&parent.to_sidebar_session_id())?;
            Some(owner_project_group_id(group).unwrap_or_else(|| group.to_string()))
        });
        parent.or_else(|| {
            let own = row.key.as_ref()?.project_key();
            let entry =
                |project: &ProjectKey| self.model.entry_of_project(&project.to_sidebar_group_id());
            entry(&own).or_else(|| {
                // Its parent project lists a worktree's chats.
                let loaded = self.core.presentation().loaded(&own.machine)?;
                let worktree = loaded.project(&own.project_id)?.worktree.as_ref()?;
                let parent = worktree
                    .get("parentProjectId")?
                    .as_str()?
                    .trim()
                    .to_string();
                entry(&ProjectKey {
                    machine: own.machine.clone(),
                    project_id: parent,
                })
            })
        })
    }

    /// The edits that give `chat` its own line above (or below) `beside`, in `space` when that is
    /// not the one it is in.
    fn own_line(
        &self,
        document: &FlowDocument,
        chat: &str,
        beside: Option<(OrderItem, bool)>,
        space: Option<FlowSpaceRef>,
    ) -> Result<(Vec<FlowEdit>, SessionPlaceLands), &'static str> {
        let own = document.own_lane_of(chat);
        let lane = own.map_or_else(|| own_lane_id(chat), str::to_string);
        let moves = space.is_some();
        let mut edits = vec![FlowEdit::Own {
            chat: chat.to_string(),
            lane: Some(lane.clone()),
            space,
            first: false,
        }];
        let Some((item, below)) = beside else {
            return Ok((edits, SessionPlaceLands::Alone));
        };
        let target = self.lane_of(&item).ok_or("noPlacesHere")?;
        if target == lane {
            return Err("standsThere");
        }
        let now: Vec<String> = self
            .model
            .view()
            .order
            .iter()
            .filter_map(|item| self.lane_of(item))
            .collect();
        let mut order: Vec<String> = now
            .iter()
            .filter(|known| **known != lane)
            .cloned()
            .collect();
        let at = order.iter().position(|known| *known == target);
        order.insert(at.ok_or("noPlacesHere")? + usize::from(below), lane.clone());
        if order == now && !moves {
            return Err("standsThere");
        }
        edits.push(FlowEdit::Place { lane, order });
        Ok((edits, SessionPlaceLands::Beside { item, below }))
    }
}

/// The id of the lane a chat gets here, the same each time it is dragged out.
fn own_lane_id(chat: &str) -> String {
    let hash = group_lane_id(chat);
    let hash = hash.rsplit('-').next().unwrap_or_default();
    made_lane_id(&format!("own-{hash}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::change::ChangeSummary;
    use crate::keys::{MachineId, SessionKey};
    use crate::sidebar_drag::{plan_session_drop, plan_session_move};

    fn project(id: &str, extra: Value) -> Value {
        let mut project = json!({
            "projectId": id,
            "title": format!("Title {id}"),
            "path": format!("/Users/me/{id}"),
            "pathState": "available",
            "groupIds": [],
            "sortKey": format!("1:{id}"),
            "createdAt": "2026-10-27T01:00:00.000Z",
            "updatedAt": "2026-10-27T01:00:00.000Z",
        });
        project
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        project
    }

    fn session(project: &str, id: &str, extra: Value) -> Value {
        let mut session = json!({
            "sessionId": id,
            "projectId": project,
            "groupId": format!("{project}:active"),
            "kind": "agent",
            "surface": "workspace",
            "zmxName": format!("S90-{project}-{id}"),
            "title": id,
            "activity": "idle",
            "lifecycleState": "running",
            "agentId": "claude",
            "agentSessionId": format!("conversation-{id}"),
            "sortKey": format!("1:{id}"),
            "visibleInSidebarByDefault": true,
            "createdAt": "2026-10-27T01:00:00.000Z",
            "updatedAt": "2026-10-27T01:00:00.000Z",
        });
        session
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        session
    }

    /// Two projects: Scratch holds one session of each kind, and acme is new and empty.
    fn seeded() -> Core {
        let snapshot = json!({
            "type": "presentationSnapshot",
            "protocolVersion": crate::protocol::GXSERVER_PROTOCOL_VERSION,
            "serverId": "local",
            "revision": 1,
            "snapshot": {
                "revision": 1,
                "generatedAt": "2026-10-27T01:00:00.000Z",
                "projects": [
                    project("scratch", json!({})),
                    project("acme", json!({})),
                    project("bot", json!({"botProfile": "helper"})),
                ],
                "groups": [],
                "workspaceGroups": {
                    "projects": {
                        ProjectKey::local("acme".to_string()).to_workspace_project_id(): {
                            "groups": [{"groupId": "g1", "title": "Marketing", "sessionIds": []}],
                        },
                    },
                },
                "sessions": [
                    session("scratch", "plain", json!({})),
                    session("scratch", "pinned", json!({"isPinned": true})),
                    session("scratch", "draft", json!({"isDraft": true})),
                    session("scratch", "terminal", json!({"kind": "terminal", "agentId": null})),
                    session("scratch", "lead", json!({"coordinatorRole": "coordinator"})),
                    session("scratch", "thread", json!({
                        "coordinatorProjectId": "scratch",
                        "coordinatorSessionId": "lead",
                    })),
                ],
            }
        });
        let mut core = Core::new();
        core.handle_raw_frame(MachineId::Local, &snapshot.to_string(), 0)
            .expect("the frame parses");
        core
    }

    fn sidebar_id(project: &str, session: &str) -> String {
        SessionKey {
            machine: MachineId::Local,
            project_id: project.to_string(),
            session_id: session.to_string(),
        }
        .to_sidebar_session_id()
    }

    fn group(project: &str) -> String {
        ProjectKey::local(project.to_string()).to_sidebar_group_id()
    }

    fn drop_on(session_id: &str, group_id: &str) -> Value {
        json!({
            "type": "moveSession",
            "sessionId": sidebar_id("scratch", session_id),
            "groupId": group_id,
            "position": "before",
        })
    }

    fn listed(core: &Core) -> (SidebarInputs, SidebarViewModel) {
        let mut inputs = SidebarInputs::default();
        inputs.host.chat_places = Some(Default::default());
        let model = listed_with(core, &inputs);
        (inputs, model)
    }

    fn listed_with(core: &Core, inputs: &SidebarInputs) -> SidebarViewModel {
        let mut model = SidebarViewModel::new();
        model.update(core, inputs, &ChangeSummary::default(), 0);
        model
    }

    fn check(core: &Core, command: &Value) -> SessionPlaceCheck {
        let (inputs, model) = listed(core);
        check_session_place(core, &inputs, &model, command)
    }

    fn placed(core: &Core, command: &Value) -> SessionPlace {
        match check(core, command) {
            SessionPlaceCheck::Move(place) => place,
            other => panic!("a move, not {other:?}"),
        }
    }

    /// The list once `place` was saved.
    fn after(core: &Core, place: &SessionPlace) -> (SidebarInputs, SidebarViewModel) {
        let (mut inputs, _) = listed(core);
        let document = inputs.host.chat_places.take().expect("places");
        let context = FlowEditContext {
            token: "test",
            ..FlowEditContext::default()
        };
        let applied = document.apply(&place.edits, &place.names, &context);
        inputs.host.chat_places = Some(applied.expect("applies").document.into());
        let model = listed_with(core, &inputs);
        (inputs, model)
    }

    fn group_of(model: &SidebarViewModel, session: &str) -> String {
        let row = sidebar_id("scratch", session);
        model.group_of_row(&row).expect("listed").0.to_string()
    }

    #[test]
    fn a_session_dropped_on_another_project_stands_there_even_in_an_empty_one() {
        let core = seeded();
        let place = placed(&core, &drop_on("plain", &group("acme")));
        assert_eq!(place.lands, SessionPlaceLands::On(group("acme")));
        let (inputs, model) = after(&core, &place);
        assert_eq!(group_of(&model, "plain"), group("acme"));
        // It is still its own project's, and a drop there puts it back.
        let back = drop_on("plain", &group("scratch"));
        let SessionPlaceCheck::Move(back) = check_session_place(&core, &inputs, &model, &back)
        else {
            panic!("a move");
        };
        let document = inputs.host.chat_places.clone().expect("places");
        let context = FlowEditContext {
            token: "test",
            ..FlowEditContext::default()
        };
        let applied = document.apply(&back.edits, &back.names, &context);
        assert_eq!(
            applied.expect("applies").document.classic_places().count(),
            0
        );
    }

    #[test]
    fn the_check_answers_before_the_move_rules_refuse() {
        let core = seeded();
        let (inputs, model) = listed(&core);
        // The move rules alone refuse both of these drops.
        for (session, reason) in [
            ("plain", "targetOfAnotherProject"),
            ("pinned", "pinnedAcrossGroups"),
        ] {
            let command = drop_on(session, &group("acme"));
            let plan = plan_session_move(&core, &inputs, &command).expect("answered");
            assert_eq!(plan.refusal, Some(reason));
            assert!(plan.messages.is_empty());
            // The drop itself takes the chat there, with no order message and no drop line.
            let drop = plan_session_drop(&core, &inputs, &model, &command, 0)
                .expect("a move, not a refusal");
            assert!(drop.place.is_some(), "{session}");
            assert!(drop.messages.is_empty());
            assert_eq!(drop.landing, None);
        }
    }

    #[test]
    fn a_drop_on_a_session_group_is_one_on_its_project() {
        let core = seeded();
        let subgroup = format!(
            "gpui-wsg:{}:g1",
            ProjectKey::local("acme".to_string()).to_workspace_project_id()
        );
        let place = placed(&core, &drop_on("plain", &subgroup));
        assert_eq!(place.lands, SessionPlaceLands::On(group("acme")));
    }

    #[test]
    fn every_row_goes_and_a_coordinator_takes_its_threads() {
        let core = seeded();
        for session in ["draft", "terminal", "lead", "thread"] {
            let place = placed(&core, &drop_on(session, &group("acme")));
            let (_, model) = after(&core, &place);
            assert_eq!(group_of(&model, session), group("acme"), "{session}");
            let thread = match session {
                "lead" | "thread" => group("acme"),
                _ => group("scratch"),
            };
            assert_eq!(group_of(&model, "thread"), thread, "{session}");
        }
    }

    #[test]
    fn a_browser_row_is_refused() {
        let core = seeded();
        let command = json!({
            "type": "moveSession",
            "sessionId": "gpui-browser:scratch:tab",
            "groupId": group("acme"),
            "position": "before",
        });
        assert_eq!(
            check(&core, &command),
            SessionPlaceCheck::Refused("notASession")
        );
    }

    #[test]
    fn a_bot_project_takes_no_chats() {
        let core = seeded();
        assert_eq!(
            check(&core, &drop_on("plain", &group("bot"))),
            SessionPlaceCheck::Refused("targetTakesNoChats")
        );
    }

    #[test]
    fn a_drop_where_it_stands_is_left_to_the_move_rules() {
        let core = seeded();
        assert_eq!(
            check(&core, &drop_on("plain", &group("scratch"))),
            SessionPlaceCheck::Stays
        );
        let section = json!({
            "type": "moveSessionToSection",
            "sessionId": sidebar_id("scratch", "plain"),
            "groupId": group("acme"),
            "from": "sessions",
            "section": "pinned",
        });
        assert_eq!(check(&core, &section), SessionPlaceCheck::Stays);
    }

    #[test]
    fn the_edge_of_a_project_and_the_space_under_the_list_give_a_chat_its_own_line() {
        let core = seeded();
        let (_, before) = listed(&core);
        let ids = |model: &SidebarViewModel| -> Vec<String> {
            let order = model.view().order.iter();
            order.map(|item| item.id.clone()).collect()
        };
        let projects = ids(&before);
        let last = projects.len();
        for (zone, target, at) in [
            (SESSION_DROP_ZONE_ABOVE, 0, 0),
            (SESSION_DROP_ZONE_BELOW, 0, 1),
            (SESSION_DROP_ZONE_LIST_END, 0, last),
        ] {
            let mut command = drop_on("lead", &projects[target]);
            command["zone"] = json!(zone);
            let place = placed(&core, &command);
            assert!(matches!(place.lands, SessionPlaceLands::Beside { .. }));
            let (inputs, model) = after(&core, &place);
            let line = group_of(&model, "lead");
            assert_eq!(group_of(&model, "thread"), line, "{zone}");
            let mut expected = projects.clone();
            expected.insert(at, line);
            assert_eq!(ids(&model), expected, "{zone}");
            // Dropped there again it stays.
            assert_eq!(
                check_session_place(&core, &inputs, &model, &command),
                SessionPlaceCheck::Refused("standsThere"),
                "{zone}"
            );
        }
    }

    #[test]
    fn a_section_heading_of_its_own_project_starts_nothing() {
        let core = seeded();
        let (inputs, model) = listed(&core);
        let mut command = drop_on("plain", &group("scratch"));
        command["overHeading"] = json!(true);
        assert_eq!(plan_session_drop(&core, &inputs, &model, &command, 0), None);
    }
}
