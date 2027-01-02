//! The list's input from the per-machine lists the Unified sidebar reads, so Flow shows what
//! Ghostex Classic shows. What Classic hides is in it only for who asks ([`FlowView`]), and marked.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::presentation_store::PresentationStore;
use crate::settings_sync::gbot_key;
use crate::sidebar_view::close_successor::close_project_successor_group_order;
use crate::sidebar_view::ordering::session_is_snoozed;
use crate::sidebar_view::projects::build_project_meta;
use crate::sidebar_view::{
    owner_project_group_id, GroupView, SessionRow, SidebarInputs, SidebarView, SpacesState,
    TileStatus, HOME_SPACE_ID, OTHER_SPACE_ID,
};
use crate::unified_sidebar::{
    came_back_ms, unified_machine_spaces, unified_row_status, unified_shows_machine,
    UnifiedMachineInput, UnifiedStatus,
};

use super::build::build_flow_list;
use super::copies::{flow_project_keys, FlowCopies};
use super::document::{FlowDocument, FlowSpaceRef};
use super::keys::{flow_chat_ref, FlowProjectIdentity};
use super::list::{FlowChatInput, FlowInput, FlowLane, FlowList, FlowNewChats, FlowProjectInput};
use super::project_groups::group_lane_id;

/// One computer's list (`unified_lane_inputs`) and its server id, this computer first.
pub struct FlowMachineInput<'a> {
    pub list: UnifiedMachineInput<'a>,
    /// The projects the list leaves out (`SidebarViewModel::left_out`), for who wants the hidden
    /// ones too. `None` is without them, and without the ones of a hidden Group.
    pub left_out: Option<&'a [GroupView]>,
    pub server_id: String,
}

/// One computer's list for [`flow_list`], and [`FlowMachineInput::left_out`].
pub type FlowView<'a> = (&'a MachineId, &'a SidebarView, Option<&'a [GroupView]>);

impl<'a> FlowMachineInput<'a> {
    fn left_out(&self) -> &'a [GroupView] {
        self.left_out.unwrap_or_default()
    }

    /// The groups the user does not see in the list.
    fn hidden(&self) -> HashSet<&'a str> {
        let in_hidden_groups = self.list.view.hidden_collection_group_ids.iter();
        let left_out = self.left_out().iter().map(|group| &group.core.group_id);
        in_hidden_groups
            .chain(left_out)
            .map(String::as_str)
            .collect()
    }
}

/// The list from the store and each computer's list in it (built with `unified_lane_inputs`), this
/// computer first. `drawn` is the order of the one sidebar list of all computers
/// (`merged_projects_as_drawn`), and empty where there is none.
#[allow(clippy::too_many_arguments)]
pub fn flow_list<'a>(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
    drawn: &[String],
    views: impl IntoIterator<Item = FlowView<'a>>,
    document: &FlowDocument,
    new_chats: &FlowNewChats,
    copies: FlowCopies,
    now_ms: u64,
) -> FlowList {
    let machines: Vec<FlowMachineInput<'_>> = views
        .into_iter()
        .filter_map(|(machine, view, left_out)| {
            Some(FlowMachineInput {
                left_out,
                server_id: store.loaded(machine)?.server_id.clone(),
                list: UnifiedMachineInput {
                    machine: machine.clone(),
                    label: String::new(),
                    view,
                    spaces: unified_machine_spaces(store, list_inputs, machine),
                },
            })
        })
        .collect();
    let parking = list_inputs.settings.enable_session_parking;
    let mut input = flow_input(&machines, document, copies, parking, now_ms);
    order_as_drawn(&mut input.projects, &machines, drawn);
    if !new_chats.is_empty() {
        for chat in &mut input.chats {
            if let Some(new) = new_chats.get(&chat.id) {
                chat.made_in.clone_from(&new.lane);
                chat.coordinator |= new.leads;
                chat.empty = true;
            }
        }
    }
    let mut list = build_flow_list(document, &input);
    list.add_flow_chats(store, list_inputs, document);
    list
}

/// Every copy of a lane's projects: the project the lane started with first, and of each the copy
/// on this computer before the ones on other computers. Those out of reach come last.
pub fn flow_lane_projects(store: &PresentationStore, lane: &FlowLane) -> Vec<ProjectKey> {
    let on = |server_id: &str| {
        store
            .machines()
            .map(|(machine, _)| machine)
            .find(|machine| {
                store
                    .loaded(machine)
                    .is_some_and(|loaded| loaded.server_id == server_id)
            })
    };
    let mut projects: Vec<ProjectKey> = lane
        .projects
        .iter()
        .flat_map(|project| {
            let mut copies: Vec<ProjectKey> = project
                .copies
                .iter()
                .filter_map(|copy| {
                    Some(ProjectKey {
                        machine: on(&copy.server_id)?.clone(),
                        project_id: copy.project_id.clone(),
                    })
                })
                .collect();
            copies.sort_by_key(|copy| !copy.machine.is_local());
            copies
        })
        .collect();
    projects.sort_by_key(|copy| !unified_shows_machine(store, &copy.machine));
    projects
}

/// The project `project` is a worktree of, as the sidebar puts it under one. A lane's projects name
/// that one only ([`flow_lane_projects`]). `None` when it is no worktree.
pub fn flow_worktree_parent(store: &PresentationStore, project: &ProjectKey) -> Option<ProjectKey> {
    let machine = store.machine(&project.machine)?;
    let row = machine.loaded()?.project(&project.project_id)?;
    let domain = machine.domain_projects.get(&project.project_id);
    let known = row.worktree.is_some() || domain.is_some_and(|row| row.get("worktree").is_some());
    if !known {
        return None;
    }
    // Only the overlays are read, so the order and the parked set do not matter here.
    let meta = build_project_meta(machine, &[], &BTreeSet::new());
    let worktree = meta.overlay(&project.project_id)?.worktree.as_ref()?;
    Some(ProjectKey {
        machine: project.machine.clone(),
        project_id: worktree.parent_project_id.clone(),
    })
}

/// Today's projects and chats of every computer.
pub fn flow_input(
    machines: &[FlowMachineInput<'_>],
    document: &FlowDocument,
    copies: FlowCopies,
    parking: bool,
    now_ms: u64,
) -> FlowInput {
    let mut input = FlowInput::default();
    let identities: Vec<HashMap<&str, FlowProjectIdentity>> =
        machines.iter().map(identities_of).collect();
    let in_order = machines.iter().zip(&identities).flat_map(|(machine, of)| {
        let groups = machine.list.view.groups.iter().chain(machine.left_out());
        let owners = groups.filter_map(project_of_group);
        owners.filter_map(|owner| of.get(owner))
    });
    let keys = flow_project_keys(in_order, document, copies);
    // A thread on another computer: its coordinator's computer knows whose it is, its own computer
    // which project it is in (`SessionRow::is_borrowed_thread`).
    let borrowed: HashMap<&SessionKey, &std::sync::Arc<SessionRow>> = machines
        .iter()
        .flat_map(|machine| machine.list.view.groups.iter().chain(machine.left_out()))
        .flat_map(|group| &group.core.sessions)
        .filter(|session| session.row.is_borrowed_thread() && !session.row.is_browser)
        .filter_map(|session| Some((session.row.key.as_ref()?, &session.row)))
        .collect();
    let server_ids: HashMap<&MachineId, &str> = machines
        .iter()
        .map(|machine| (&machine.list.machine, machine.server_id.as_str()))
        .collect();
    let chat_ref = |key: &SessionKey| {
        let server_id = server_ids.get(&key.machine)?;
        Some(flow_chat_ref(server_id, &key.project_id, &key.session_id))
    };

    for (machine, identities) in machines.iter().zip(&identities) {
        let spaces = machine.list.spaces.as_ref();
        for space in spaces.map(SpacesState::ordered).unwrap_or_default() {
            let known = input.spaces.iter().any(|known| {
                known.id == space.space_id
                    || known.name.trim().eq_ignore_ascii_case(space.name.trim())
            });
            if !known {
                input.spaces.push(FlowSpaceRef {
                    id: space.space_id.clone(),
                    name: space.name.clone(),
                });
            }
        }
        let not_seen = machine.hidden();
        let groups = groups_as_drawn(machine.list.view).into_iter();
        for group in groups.chain(machine.left_out()) {
            let context = group.core.project_context.as_ref();
            // A session group goes with its project.
            let id = &group.core.group_id;
            let hidden = not_seen.contains(id.as_str())
                || owner_project_group_id(id).is_some_and(|of| not_seen.contains(of.as_str()));
            if (hidden && machine.left_out.is_none())
                || context.is_some_and(|context| context.bot_profile.is_some())
            {
                continue;
            }
            let project = input.projects.len();
            let owner = project_of_group(group);
            let identity = owner.and_then(|owner| identities.get(owner));
            let homeless = context.is_some_and(|context| context.is_home || context.is_no_project);
            // A GBot has a lane of its own by who it is, never by the folder it works in.
            let gbot = context.and_then(|context| context.gbot.as_ref());
            let keyed = || {
                let identity = identity.filter(|_| !homeless)?;
                let of = (identity.server_id.as_str(), identity.project_id.as_str());
                keys.get(&of).cloned()
            };
            input.projects.push(FlowProjectInput {
                key: gbot.map(|bot| gbot_key(&bot.id)).or_else(keyed),
                server_id: machine.server_id.clone(),
                project_id: owner.unwrap_or_default().to_string(),
                label: identity.map_or_else(
                    || group.core.title.clone(),
                    |identity| identity.title.clone(),
                ),
                space: spaces.and_then(|spaces| space_of(spaces, group)),
                group: group_of(group),
                order: project,
                hidden,
            });
            for session in &group.core.sessions {
                let Some(key) = session.row.key.as_ref() else {
                    continue;
                };
                if session.row.is_browser || session.row.is_borrowed_thread() {
                    continue;
                }
                let row = borrowed.get(key).copied().unwrap_or(&session.row);
                let Some(id) = chat_ref(key) else {
                    continue;
                };
                let snoozed = row.timing.snoozed_until_ms;
                let is_snoozed = session_is_snoozed(snoozed, now_ms);
                if let Some(wakes) = snoozed.filter(|_| is_snoozed) {
                    let wakes = wakes as u64;
                    input.deadline_ms =
                        Some(input.deadline_ms.map_or(wakes, |known| known.min(wakes)));
                }
                // The kept copy of a computer that is not connected.
                let is_stale = group.core.is_stale;
                let mut row = row.clone();
                if is_stale {
                    std::sync::Arc::make_mut(&mut row).is_out_of_reach = Some(true);
                }
                input.chats.push(FlowChatInput {
                    id,
                    project,
                    parent: row.coordinator_parent.as_ref().and_then(chat_ref),
                    linked: row.is_only_linked(),
                    title: row.display_title.clone(),
                    status: match row.elsewhere_dot(session.nesting.team_status) {
                        Some(TileStatus::Approval) => Some(UnifiedStatus::Approval),
                        Some(TileStatus::Failed) => Some(UnifiedStatus::Failed),
                        Some(TileStatus::Question) => Some(UnifiedStatus::Question),
                        Some(_) => Some(UnifiedStatus::Done),
                        None => unified_row_status(&row).filter(|_| !is_stale),
                    },
                    // Ghostex AI and Autopilot's supervisor lead the whole computer, not a lane.
                    coordinator: row.is_coordinator
                        && !row.is_chief
                        && !row.is_autopilot_supervisor,
                    main_coordinator: row.is_main_coordinator,
                    last_used_ms: came_back_ms(&row),
                    resting: is_snoozed || (parking && row.is_parked),
                    focused: session.is_focused,
                    empty: row.is_draft,
                    ghostex_ai: row.is_chief,
                    made_in: None,
                    row: Some(row),
                });
            }
        }
    }
    input
}

/// Gives the projects their places in the one list of all computers. One it does not name comes
/// right after the one before it.
///
/// CDXC:Islands 2027-01-01 FIX:
/// User, of the overview: "why is this one not showing in the right spot compared to the sidebar?" The strips were every project of this computer, then those of the next one, while the sidebar's one list has them in the order the user dragged them into and new GBots of any computer on top (sidebar_view/merged_order.rs).
fn order_as_drawn(
    projects: &mut [FlowProjectInput],
    machines: &[FlowMachineInput<'_>],
    drawn: &[String],
) {
    let places: HashMap<&str, usize> = drawn
        .iter()
        .enumerate()
        .map(|(place, id)| (id.as_str(), place))
        .collect();
    let mut last = None;
    let mut order: Vec<(Option<usize>, usize)> = Vec::with_capacity(projects.len());
    for (index, project) in projects.iter().enumerate() {
        let mut on = machines.iter();
        let machine = on.find(|machine| machine.server_id == project.server_id);
        let place = machine.and_then(|machine| {
            let key = ProjectKey {
                machine: machine.list.machine.clone(),
                project_id: project.project_id.clone(),
            };
            places.get(key.to_workspace_project_id().as_str()).copied()
        });
        last = place.or(last);
        order.push((last, index));
    }
    order.sort_unstable();
    for (place, (_, index)) in order.into_iter().enumerate() {
        projects[index].order = place;
    }
}

/// A computer's groups from top to bottom as Ghostex Classic draws them, folders of projects opened
/// up where they stand. `view.groups` itself is in the order they were added.
fn groups_as_drawn(view: &SidebarView) -> Vec<&GroupView> {
    let drawn = close_project_successor_group_order(view);
    let place: HashMap<&str, usize> = drawn
        .iter()
        .enumerate()
        .map(|(place, group)| (group.as_str(), place))
        .collect();
    let mut groups: Vec<&GroupView> = view.groups.iter().collect();
    groups.sort_by_key(|group| {
        let place = place.get(group.core.group_id.as_str());
        place.copied().unwrap_or(usize::MAX)
    });
    groups
}

/// The project whose lane a group is in: its own, the one a session group was made in, or a
/// worktree's parent.
fn project_of_group(group: &GroupView) -> Option<&str> {
    if let Some(project) = &group.space_project {
        return Some(
            project
                .parent_project_id
                .as_deref()
                .unwrap_or(&project.project_id),
        );
    }
    let context = group.core.project_context.as_ref()?;
    Some(
        context
            .worktree
            .as_ref()
            .map_or(&context.project_id, |worktree| &worktree.parent_project_id),
    )
}

/// What each project of a machine is known by. A worktree whose parent is not in the list stands
/// for it.
fn identities_of<'a>(machine: &FlowMachineInput<'a>) -> HashMap<&'a str, FlowProjectIdentity> {
    let mut identities = HashMap::new();
    let contexts = || {
        machine
            .list
            .view
            .groups
            .iter()
            .chain(machine.left_out())
            .filter_map(|group| Some((group, group.core.project_context.as_ref()?)))
    };
    for (group, context) in contexts().filter(|(_, context)| context.worktree.is_none()) {
        identities
            .entry(context.project_id.as_str())
            .or_insert_with(|| FlowProjectIdentity {
                server_id: machine.server_id.clone(),
                project_id: context.project_id.clone(),
                path: context.path.clone(),
                title: group.core.title.clone(),
                origin_url: context.git_remote_origin_url.clone(),
                repository_root_path: context.git_repository_root_path.clone(),
            });
    }
    for (_, context) in contexts() {
        let Some(worktree) = &context.worktree else {
            continue;
        };
        identities
            .entry(worktree.parent_project_id.as_str())
            .or_insert_with(|| FlowProjectIdentity {
                server_id: machine.server_id.clone(),
                project_id: worktree.parent_project_id.clone(),
                path: worktree.parent_project_path.clone(),
                title: worktree.parent_project_name.clone(),
                origin_url: context.git_remote_origin_url.clone(),
                // gxserver answers a worktree with its parent's root (project_git_remote.rs).
                repository_root_path: context.git_repository_root_path.clone(),
            });
    }
    identities
}

/// The Group of projects a project is in, a worktree with its parent.
fn group_of(group: &GroupView) -> Option<String> {
    let id = group
        .collection_id
        .as_ref()
        .or_else(|| group.space_project.as_ref()?.collection_id.as_ref())?;
    Some(group_lane_id(id))
}

fn space_of(spaces: &SpacesState, group: &GroupView) -> Option<FlowSpaceRef> {
    let id = crate::unified_sidebar::space_of_group(spaces, group);
    if id == HOME_SPACE_ID {
        return Some(FlowSpaceRef::home());
    }
    let space = spaces.spaces.get(&id).filter(|_| id != OTHER_SPACE_ID)?;
    Some(FlowSpaceRef {
        id: space.space_id.clone(),
        name: space.name.clone(),
    })
}
