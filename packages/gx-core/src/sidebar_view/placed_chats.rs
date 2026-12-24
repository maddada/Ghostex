//! Chats that stand somewhere else than with their project: with another project, or on their own
//! line. Only the list moves; the chat keeps working in its own project.
//!
//! CDXC:Sidebar 2026-12-24 DECISION:
//! User: "the idea is things should be fluid and i can drag sessions to other lanes. for example i would 100% drag ghostex flow session to be it's own lane since it's a bit far from what i'm doing with ghostex main coordinator". A drop changes only a chat's place, in Ghostex Classic as in Ghostex Flow (Q68, "only its place"), and a coordinator that was taken out stands on its own with its threads (Q67). Both layouts read the one saved place (`flow_lanes`), so a chat is in the same spot in either.
//!
//! What a chat started goes with it, also later. A thread that was put somewhere by hand stays
//! there instead of under its coordinator (`thread_fold.rs`).
//!
//! SEE-ALSO: packages/gx-core/src/flow_lanes/classic.rs (what is read),
//! packages/gx-core/src/sidebar_drag/session_place.rs (the drop).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::collections::CollectionsState;
use super::groups::{FocusKey, GroupKind, GroupPlan, ProjectContextInput};
use super::lanes::LanePlan;
use super::thread_fold::thread_project_label;
use super::view::{OrderItem, OrderKind};
use crate::flow_lanes::classic::{first_lane_of, ClassicOwnLane, ClassicPlace};
use crate::flow_lanes::own_lanes::place_own_lanes;
use crate::flow_lanes::{
    flow_lane_group_id, flow_project_key, flow_repo_keys, group_lane_id, FlowDocument,
    FlowProjectIdentity,
};
use crate::keys::{MachineId, SessionKey};
use crate::presentation_store::PresentationStore;

/// What [`place_chats`] did.
#[derive(Default)]
pub(crate) struct PlacedChats {
    /// The chats on a line of their own, whether that shows or not.
    pub(crate) own: Vec<OwnLine>,
    /// Each project's key by its group, while there are any of those.
    keys: HashMap<String, String>,
    /// The threads somebody put somewhere by hand.
    pub(super) apart: HashSet<SessionKey>,
}

/// A chat on its own line in the list.
pub(crate) struct OwnLine {
    pub(crate) group_id: String,
    lane: String,
    /// The group its chat came from, and that one's project.
    pub(crate) home: String,
    pub(super) project: Option<Arc<ProjectContextInput>>,
    pub(crate) is: ClassicOwnLane,
}

#[derive(Clone, Copy)]
enum Target {
    Plan(usize),
    Own(usize),
}

/// Moves the rows of the chats with a place of their own, and what they started with them.
pub(super) fn place_chats(
    plans: &mut Vec<GroupPlan>,
    focus: &mut FocusKey,
    store: &PresentationStore,
    document: &FlowDocument,
    expanded: &std::collections::BTreeSet<String>,
    collections: &dyn Fn() -> CollectionsState,
) -> PlacedChats {
    let mut placed = PlacedChats::default();
    let machines: HashMap<&str, &MachineId> = store
        .machines()
        .filter_map(|(machine, _)| Some((store.loaded(machine)?.server_id.as_str(), machine)))
        .collect();
    let places: HashMap<SessionKey, ClassicPlace<'_>> = document
        .classic_places()
        .filter_map(|(chat, place)| {
            let mut parts = chat.splitn(3, ':');
            let machine = machines.get(parts.next()?)?;
            let key = SessionKey {
                machine: (*machine).clone(),
                project_id: parts.next()?.to_string(),
                session_id: parts.next()?.to_string(),
            };
            Some((key, place))
        })
        .collect();
    if places.is_empty() {
        return placed;
    }
    let takes_part = |plan: &GroupPlan| {
        let project = plan.project.as_ref();
        plan.kind == GroupKind::Subgroup
            || plan.kind == GroupKind::Project
                && project.is_none_or(|project| {
                    project.bot_profile.is_none() && project.gbot.is_none() && !project.is_autopilot
                })
    };
    let found: Vec<(usize, usize)> = plans
        .iter()
        .enumerate()
        .filter(|(_, plan)| takes_part(plan))
        .flat_map(|(at, plan)| plan.rows.iter().enumerate().map(move |row| (at, row)))
        .filter(|(_, (_, row))| {
            let key = row.row.key.as_ref();
            key.is_some_and(|key| places.contains_key(key)) && !row.row.is_autopilot_supervisor
        })
        .map(|(plan, (row, _))| (plan, row))
        .collect();
    if found.is_empty() {
        return placed;
    }

    let owners: Vec<usize> = owners_of(plans);
    placed.keys = project_keys(&named_projects(plans), store, document);
    let mut grouped: Option<CollectionsState> = None;
    let mut goes: HashMap<SessionKey, Target> = HashMap::new();
    for (plan, row) in found {
        let row = plans[plan].rows[row].row.clone();
        let Some((key, place)) = row.key.as_ref().and_then(|key| places.get_key_value(key)) else {
            continue;
        };
        let target = match place {
            ClassicPlace::Own(lane) => {
                let of = document.chat_of_lane(lane).unwrap_or_default();
                let lead = places.iter().find(|(lead, own)| {
                    **own == ClassicPlace::Own(lane) && is_chat(store, lead, of)
                });
                let lead = lead.and_then(|(lead, _)| {
                    plans.iter().enumerate().find_map(|(at, plan)| {
                        let mut rows = plan.rows.iter().filter(|_| takes_part(plan));
                        let row = rows.find(|row| row.row.key.as_ref() == Some(lead))?;
                        Some((at, row.row.sidebar_session_id.clone()))
                    })
                });
                // A closed chat's lane is not there, and what was put in it is where it came from.
                let Some((from, lead)) = lead else { continue };
                let known = placed.own.iter().position(|own| own.lane == *lane);
                Target::Own(known.unwrap_or_else(|| {
                    let is = document.classic_own_lane(lane);
                    let from = &plans[owners[from]];
                    placed.own.push(OwnLine {
                        group_id: flow_lane_group_id(lane),
                        lane: lane.to_string(),
                        home: from.group_id.clone(),
                        project: from.project.clone(),
                        is,
                    });
                    let own = placed.own.last().expect("just added");
                    let plan = own_plan(own, lead, from, expanded);
                    plans.push(plan);
                    placed.own.len() - 1
                }))
            }
            ClassicPlace::Project(project) => {
                let is_it = |plan: &&(usize, &GroupPlan)| {
                    placed.keys.get(&plan.1.group_id).map(String::as_str) == Some(*project)
                };
                match nearest(plans, &key.machine, is_it) {
                    Some(at) => Target::Plan(at),
                    None => continue,
                }
            }
            ClassicPlace::Group(lane) => {
                let grouped = grouped.get_or_insert_with(collections);
                let projects = grouped
                    .collections
                    .iter()
                    .find(|group| group_lane_id(&group.collection_id) == **lane)
                    .map(|group| group.project_ids.as_slice())
                    .unwrap_or_default();
                let is_in = |plan: &GroupPlan| {
                    let project = plan.project.as_ref();
                    project.is_some_and(|project| {
                        let parent = project.worktree.as_ref();
                        let id = parent.map_or(&project.project_id, |of| &of.parent_project_id);
                        projects.contains(id)
                    })
                };
                if is_in(&plans[owners[plan]]) {
                    continue;
                }
                match nearest(plans, &key.machine, |plan| is_in(plan.1)) {
                    Some(at) => Target::Plan(at),
                    None => continue,
                }
            }
            ClassicPlace::Loose => {
                let is_it = |plan: &&(usize, &GroupPlan)| {
                    let project = plan.1.project.as_ref();
                    project.is_some_and(|project| project.is_no_project)
                };
                match nearest(plans, &key.machine, is_it) {
                    Some(at) if !row.is_chief => Target::Plan(at),
                    _ => continue,
                }
            }
        };
        if row.coordinator_parent.is_some() {
            placed.apart.insert(key.clone());
        }
        goes.insert(key.clone(), target);
    }
    if goes.is_empty() {
        return placed;
    }
    with_what_they_started(plans, &mut goes, &placed.apart);
    move_rows(plans, focus, &owners, &goes, &placed);
    placed
}

/// Whether `session` is the chat a document calls `chat`.
fn is_chat(store: &PresentationStore, session: &SessionKey, chat: &str) -> bool {
    store.loaded(&session.machine).is_some_and(|loaded| {
        let rest = chat.strip_prefix(loaded.server_id.as_str());
        let rest = rest.and_then(|rest| rest.strip_prefix(':')?.split_once(':'));
        rest == Some((session.project_id.as_str(), session.session_id.as_str()))
    })
}

/// The first of the projects `is_it` accepts, one of `machine` before one of another computer.
fn nearest<'a>(
    plans: &'a [GroupPlan],
    machine: &MachineId,
    is_it: impl Fn(&&(usize, &'a GroupPlan)) -> bool,
) -> Option<usize> {
    let all: Vec<(usize, &GroupPlan)> = plans
        .iter()
        .enumerate()
        .filter(|(_, plan)| plan.kind == GroupKind::Project)
        .collect();
    let mut fits = all.iter().filter(is_it);
    let first = fits.next()?;
    if machine_of(first.1) == *machine {
        return Some(first.0);
    }
    let own = fits.find(|(_, plan)| machine_of(plan) == *machine);
    Some(own.unwrap_or(first).0)
}

fn machine_of(plan: &GroupPlan) -> MachineId {
    plan.remote_machine
        .as_ref()
        .map_or(MachineId::Local, |remote| {
            MachineId::Remote(remote.machine_id.clone())
        })
}

/// The project each plan is of: itself, or for a session group the one it was made in.
fn owners_of(plans: &[GroupPlan]) -> Vec<usize> {
    let by_id: HashMap<&str, usize> = plans
        .iter()
        .enumerate()
        .map(|(at, plan)| (plan.group_id.as_str(), at))
        .collect();
    let owner = |plan: &GroupPlan| {
        let owner = super::assemble::owner_project_group_id(&plan.group_id)?;
        by_id.get(owner.as_str()).copied()
    };
    let owners = plans.iter().enumerate();
    owners.map(|(at, plan)| owner(plan).unwrap_or(at)).collect()
}

/// A project of the list, by its group, and the computer that is on.
pub(super) type NamedProject = (String, MachineId, Arc<ProjectContextInput>);

pub(super) fn named_projects(plans: &[GroupPlan]) -> Vec<NamedProject> {
    let projects = plans.iter().filter(|plan| plan.kind == GroupKind::Project);
    projects
        .filter_map(|plan| {
            let project = plan.project.clone()?;
            Some((plan.group_id.clone(), machine_of(plan), project))
        })
        .collect()
}

/// What each project is called in the document, by its group; a worktree is called as its parent.
pub(super) fn project_keys(
    projects: &[NamedProject],
    store: &PresentationStore,
    document: &FlowDocument,
) -> HashMap<String, String> {
    let identities: Vec<(&str, FlowProjectIdentity)> = projects
        .iter()
        .filter_map(|(group_id, machine, project)| {
            let is_homeless = project.is_home
                || project.is_help_home
                || project.is_no_project
                || project.is_autopilot
                || project.gbot.is_some()
                || project.bot_profile.is_some();
            let server_id = store.loaded(machine)?.server_id.clone();
            let (project_id, path, title) = match &project.worktree {
                Some(of) => (
                    &of.parent_project_id,
                    &of.parent_project_path,
                    &of.parent_project_name,
                ),
                None => (&project.project_id, &project.path, &project.title),
            };
            let identity = FlowProjectIdentity {
                server_id,
                project_id: project_id.clone(),
                path: path.clone(),
                title: title.clone(),
                origin_url: project.git_remote_origin_url.clone(),
                repository_root_path: project.git_repository_root_path.clone(),
            };
            (!is_homeless).then_some((group_id.as_str(), identity))
        })
        .collect();
    let repos = flow_repo_keys(identities.iter().map(|(_, identity)| identity), document);
    let named = identities.iter();
    named
        .map(|(group, identity)| (group.to_string(), flow_project_key(identity, &repos)))
        .collect()
}

fn own_plan(
    own: &OwnLine,
    lead: String,
    from: &GroupPlan,
    expanded: &std::collections::BTreeSet<String>,
) -> GroupPlan {
    // Folded like any coordinator until the user opens it.
    let open = expanded.contains(&lead);
    GroupPlan {
        group_id: own.group_id.clone(),
        storage_id: own.group_id.clone(),
        title: own.is.name.clone().unwrap_or_default(),
        kind: GroupKind::Lane,
        rows: Vec::new(),
        project: None,
        remote_machine: from.remote_machine.clone(),
        is_stale: from.is_stale,
        machine_names: Vec::new(),
        action_target: None,
        folded_worktrees: Vec::new(),
        lane: Some((
            LanePlan {
                lead: Some(lead),
                hidden: own.is.hidden,
                among_projects: true,
                ..LanePlan::default()
            },
            open,
        )),
    }
}

/// Adds the threads under the chats that move, down the tree. A chat that is only linked to a lead
/// goes along from the lead's own list; one that stands with another project stays there
/// (`thread_fold.rs`).
fn with_what_they_started(
    plans: &[GroupPlan],
    goes: &mut HashMap<SessionKey, Target>,
    apart: &HashSet<SessionKey>,
) {
    let mut threads: Vec<(&SessionKey, &SessionKey)> = Vec::new();
    for plan in plans {
        let here: HashSet<&SessionKey> = plan
            .rows
            .iter()
            .filter_map(|row| row.row.key.as_ref())
            .collect();
        for row in plan.rows.iter().map(|row| &row.row) {
            let (Some(key), Some(parent)) = (&row.key, &row.coordinator_parent) else {
                continue;
            };
            let only_linked = row.lead_linked && !row.is_subworker;
            if !apart.contains(key) && (!only_linked || here.contains(parent)) {
                threads.push((key, parent));
            }
        }
    }
    loop {
        let more: Vec<(SessionKey, Target)> = threads
            .iter()
            .filter(|(thread, _)| !goes.contains_key(thread))
            .filter_map(|(thread, parent)| Some(((*thread).clone(), *goes.get(parent)?)))
            .collect();
        if more.is_empty() {
            return;
        }
        goes.extend(more);
    }
}

fn move_rows(
    plans: &mut [GroupPlan],
    focus: &mut FocusKey,
    owners: &[usize],
    goes: &HashMap<SessionKey, Target>,
    placed: &PlacedChats,
) {
    let first_own = plans.len() - placed.own.len();
    let index = |target: &Target| match target {
        Target::Plan(at) => *at,
        Target::Own(at) => first_own + at,
    };
    let mut moves: Vec<(usize, usize, usize)> = Vec::new();
    for (from, plan) in plans.iter().enumerate().take(owners.len()) {
        for (at, row) in plan.rows.iter().enumerate() {
            let to = row.row.key.as_ref().and_then(|key| goes.get(key));
            // A session group is a part of its project.
            let to = to.map(index).filter(|to| *to != owners[from]);
            moves.extend(to.map(|to| (from, at, to)));
        }
    }
    // Taken out last row first, so the earlier positions stay valid, and added in their order.
    let mut taken = Vec::with_capacity(moves.len());
    for &(from, at, to) in moves.iter().rev() {
        taken.push((from, to, plans[from].rows.remove(at)));
    }
    let mut focus_goes = None;
    for (from, to, mut row) in taken.into_iter().rev() {
        let key = row.row.key.as_ref();
        if focus.focused_session_id.as_ref() == key.map(|key| &key.session_id)
            && focus.active_group_id.as_ref() == Some(&plans[from].group_id)
        {
            focus_goes = Some(plans[to].group_id.clone());
        }
        let mut rows = plans[to].rows.iter();
        if rows.any(|known| known.row.sidebar_session_id == row.row.sidebar_session_id) {
            continue;
        }
        let own_project = plans[owners[from]].project.clone();
        let there = match to.checked_sub(first_own) {
            Some(own) => placed.own[own].project.clone(),
            None => plans[to].project.clone(),
        };
        let project = thread_project_label(own_project.as_deref(), there.as_deref());
        if row.row.thread_project != project {
            Arc::make_mut(&mut row.row).thread_project = project;
        }
        let is_stale = plans[from].is_stale;
        let out_of_reach = (plans[to].is_stale != is_stale).then_some(is_stale);
        if row.row.is_out_of_reach != out_of_reach {
            Arc::make_mut(&mut row.row).is_out_of_reach = out_of_reach;
        }
        plans[to].rows.push(row);
    }
    for plan in &mut plans[first_own..] {
        // A lane without a name of its own is called as its chat.
        let lead = plan.lane.as_ref().and_then(|(lane, _)| lane.lead.as_ref());
        let mut rows = plan.rows.iter();
        let lead = rows.find(|row| Some(&row.row.sidebar_session_id) == lead);
        if let Some(lead) = lead.filter(|_| plan.title.is_empty()) {
            plan.title = lead.row.display_title.clone();
        }
    }
    if focus_goes.is_some() {
        focus.active_group_id = focus_goes;
    }
}

impl PlacedChats {
    pub(crate) fn own_line(&self, group_id: &str) -> Option<&OwnLine> {
        self.own.iter().find(|own| own.group_id == group_id)
    }

    /// The project whose name a row in `group_id` need not say.
    pub(super) fn project_of_line(&self, group_id: &str) -> Option<&ProjectContextInput> {
        self.own_line(group_id)?.project.as_deref()
    }

    /// Puts the chats' own lines among the projects and the Groups of them. `group_of` is the Group
    /// each project's group is drawn in.
    pub(crate) fn put_among(
        &self,
        items: Vec<OrderItem>,
        own: Vec<(OrderItem, &OwnLine)>,
        group_of: &BTreeMap<String, String>,
    ) -> Vec<OrderItem> {
        // The lane an item is; a project in a Group is found by that.
        let grouped: HashMap<String, String> = self
            .keys
            .iter()
            .filter_map(|(group, key)| {
                let of = group_of.get(group)?;
                Some((format!("p:{key}"), group_lane_id(of)))
            })
            .collect();
        let lane_of = |item: &OrderItem| match (item.kind, self.keys.get(&item.id)) {
            (OrderKind::Collection, _) => group_lane_id(&item.id),
            (OrderKind::Project, Some(key)) => format!("p:{key}"),
            (OrderKind::Project, None) => item.id.clone(),
        };
        let home_of = |own: &OwnLine| match self.keys.get(&own.home) {
            Some(key) => {
                let lane = format!("p:{key}");
                grouped.get(&lane).cloned().unwrap_or(lane)
            }
            None => own.home.clone(),
        };
        let named = |item: OrderItem| (lane_of(&item), item);
        let items = items.into_iter().map(named).collect();
        let own = own
            .into_iter()
            .map(|(item, own)| {
                let lane = (own.lane.clone(), item);
                (lane, own.is.beside.clone(), Some(home_of(own)))
            })
            .collect();
        let resolve = |lane: &str| {
            let lane = first_lane_of(lane);
            grouped.get(&lane).cloned().unwrap_or(lane)
        };
        let all = place_own_lanes(items, own, |item: &(String, OrderItem)| &item.0, resolve);
        all.into_iter().map(|(_, item)| item).collect()
    }
}
