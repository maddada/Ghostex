//! The Project sidebar as one list for every machine: a project that is on several machines (or
//! cloned twice on one) is one entry, with the sessions of every copy in it.
//!
//! CDXC:RemoteMachines 2027-01-02 DECISION:
//! User, asked about the old way of one tab per computer (Settings › Sidebar › Computers, "A tab each", `sidebarSeparateByMachine`): "separating the list by the computer we need to take it out", then "Take it out everywhere" (Q4283: computer and phone together). The one list is the only list. The setting, its row, the computer tabs and icons beside the Spaces and the session each of them remembered are gone; a saved value is left alone and read by nothing, so someone who had it on gets the one list with every computer's Spaces. This supersedes every note that calls it "Separate by machine". A computer's own list is still built for what is about one computer (the status indicators, the Unified sidebar's lanes, Quick Access). Narrowing to one computer stays in the Unified sidebar's filter and in the project list's Computers menus (see computers.rs).
//! SEE-ALSO: apps/mobile/app/src/contract/grouping.ts (the phone's twin).
//!
//! CDXC:RemoteMachines 2026-11-05 DECISION:
//! User: "i wanna switch to showing the projects from all my machines without a machine picker basically as much as possible ... if same project is on both machines then should just have 1 entry in my sidebar for that project". This computer's list takes every connected machine's projects: a project matches another by git remote, then by folder name, with the Unified sidebar's rule (`unified_sidebar::repo`, Q1351); two clones of one repository on the same machine are one entry too (Q1352); the sessions of every copy are mixed in one list, each one from another machine carrying that machine's name (Q1350); and the header's creating actions (New Terminal, Create Agent, the ⋯ menu's Add Worktree, History and the rest) go to the copy a session of the project last started in (Q1353). A worktree project and a bot are never merged: a worktree is its own entry under its parent, and bots stay in Bots. While Worktree sessions show in their project is on, a worktree's sessions are listed in its parent's entry instead, on every machine (CDXC:Worktrees 2026-11-06 in worktree_fold.rs).
//!
//! CDXC:RemoteMachines 2026-11-07 DECISION:
//! Issue #461 (one computer, 15 projects that are subfolders of one monorepo, in 6 Spaces): a project's key is its repository AND its folder inside that repository (the path below `gitRepositoryRootPath`), not the repository alone. Different folders of one repository (`monorepo/`, `monorepo/trading`, `monorepo/product-x`) are always separate entries, on one computer and across computers, each with its own Space and sessions. Copies at the same folder of the repository still merge: on another computer, and, per Q1352, a second clone on the same computer (both at the root, or both at `trading`). Keying by the remote alone put every subfolder's sessions in the first subfolder's entry, so the Trading Space drew the Product Space's sessions and its Space switch restored one of them.
//!
//! CDXC:RemoteMachines 2026-11-09 DECISION:
//! Issue #518 (a folder copied to a new name, both clones of one GitHub repository, drawn as one entry named after one of them with both folders' sessions mixed in); user: "we need toggle for this. and we need phone and pc to match pls." Settings › Sidebar's Merge copies of the same repository (`sidebarMergeRepositoryCopies`, on by default, so Q1352 stays the default) decides whether two copies on ONE computer are one entry. Off, every folder on a computer is its own entry, titled and acting as its own project, and copies on different computers still merge (Q1350's one entry per project across computers is what the one list is for, and the report is about one computer only): another computer's copy joins the entry whose folder has its folder's name, else the first copy's, and an entry takes at most one copy from each computer, so that computer's second copy is its own entry too. The phone's Project list follows the same switch (apps/mobile/app/src/contract/grouping.ts `mergeRepositoryCopies`): it merges one computer's copies only while this is on, as this list does.
//!
//! CDXC:RemoteMachines 2026-11-15 DECISION:
//! User: "for projects that only have 1 machine still show the icon of that machine in case we are connected to multiple machines". While another computer is in the one list, every project header names its computers with their icons, a project only this computer has too; with this computer alone (or every other one left out by the setting below) none does, as before.
//!
//! CDXC:RemoteMachines 2027-01-01 SEE-ALSO: computers.rs supersedes the header icons above. The computer filter moved to Sort & Filter and the project menu. `machine_names` still lists every computer of a project, for its menu and its tooltip, while another computer is in the one list.
//!
//! CDXC:RemoteMachines 2026-11-15 DECISION:
//! User: "add a setting in settings sidebar advanced to hide sessions and projects from machines that aren't connected (show on desktop and phone this setting pls)". Settings › Sidebar › Advanced's Hide sessions and projects from computers that aren't connected (`sidebarHideDisconnectedMachines`, off by default): on, a computer whose stream is not live is left out of the one list entirely, so its sessions leave every project (a coordinator's threads there included) and a project only it has is not drawn; all of it comes back when it reconnects. Off, such a computer keeps drawing its last rows, faded, as before. The phone's Projects list honours the same key (apps/mobile/app/src/contract/grouping.ts).
//!
//! CDXC:RemoteMachines 2026-11-05 WHY:
//! A copy merged into another entry gives it its sessions only: its user-made session groups are listed with the entry's own sessions rather than as groups, because a session group is drawn inside the project that owns its id (`owner_project_group_id`), and that project is not drawn. A project only another machine has keeps its session groups, exactly as that machine's tab drew them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::change::ChangeSummary;
use crate::core::Core;
use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::presentation_store::PresentationStore;
use crate::unified_sidebar::repo::{
    folder_in_repository, merge_repo_identities, project_repo_key, repo_identity, RepoIdentity,
};

use super::computers::{
    left_out_machines, machine_id_of, row_machine_id, urgency, LeftOutComputers,
};
use super::groups::{
    FoldedWorktreePlan, GroupKind, GroupPlan, PlanActionTarget, ProjectContextInput, RowRef,
};
use super::inputs::{SidebarInputs, LOCAL_MACHINE_ID};
use super::membership::{project_members, ProjectMembers};
use super::model::SidebarUpdateWork;
use super::projects::{build_project_meta, ProjectMeta};
use super::rows::{session_row, side_chat_needs, RowContext};
use super::view::{MachineChip, ProjectCopy, RemoteMachineView};
use super::worktree_fold::{mark_row, row_worktree, MarkedRows};
use super::{CollectionsState, SpacesState};

/// What the merge keeps between updates.
#[derive(Default)]
pub(super) struct MergeCache {
    machines: BTreeMap<MachineId, GuestMachine>,
    /// Replaced guest caches waiting to be dropped off the UI main thread.
    retired_guests: Vec<GuestMachine>,
    /// Every other machine's row in this list, kept until the store says that session moved.
    rows: BTreeMap<SessionKey, RowRef>,
    /// Those rows marked with their worktree, for a worktree folded into its parent's entry
    /// (`worktree_fold.rs`).
    worktree_rows: MarkedRows,
    /// The rows of other machines' coordinators' threads, borrowed from the computer each thread
    /// runs on (`nest_guest_threads`), kept like `rows`.
    thread_rows: BTreeMap<SessionKey, RowRef>,
}

impl MergeCache {
    pub(super) fn is_empty(&self) -> bool {
        self.machines.is_empty()
            && self.retired_guests.is_empty()
            && self.rows.is_empty()
            && self.worktree_rows.is_empty()
            && self.thread_rows.is_empty()
    }
}

/// One other machine's projects as this list reads them.
struct GuestMachine {
    meta: Arc<ProjectMeta>,
    parked: BTreeSet<String>,
    membership: BTreeMap<String, Arc<ProjectMembers>>,
    contexts: BTreeMap<String, Arc<ProjectContextInput>>,
}

pub(super) struct MergeInput<'a> {
    pub(super) core: &'a Core,
    pub(super) inputs: &'a SidebarInputs,
    pub(super) changes: &'a ChangeSummary,
    pub(super) rows_all_dirty: bool,
    pub(super) context: &'a RowContext<'a>,
}

/// What the list needs from the merge besides the plans it rewrote.
#[derive(Default)]
pub(super) struct MergeOutcome {
    /// The group ids no longer drawn (another machine's copy, a second clone, and their session
    /// groups), each with the entry that now lists its sessions: the focus follows them there.
    pub(super) merged_into: BTreeMap<String, String>,
    /// Every copy of each entry that holds more than one, keyed by each copy's group id
    /// (`SidebarView::project_copies`).
    pub(super) copies: BTreeMap<String, Arc<Vec<ProjectCopy>>>,
    /// Every group of the list in its order, for the drag (`merged_order.rs`).
    pub(super) rows: Vec<super::merged_order::MergedProjectRow>,
    /// The threads moved under another machine's coordinator: the group that listed each one,
    /// its session id and the group that draws it now, so the focus follows it there.
    pub(super) thread_moves: Vec<(String, String, String)>,
    /// What the computers the user left out of the sidebar held (`computers.rs`).
    pub(super) left_out: LeftOutComputers,
}

/// One copy of a project an entry lists.
struct Copy {
    machine: MachineId,
    project_id: String,
    group_id: String,
    project: Arc<ProjectContextInput>,
    remote_machine: Option<RemoteMachineView>,
    /// Its machine's name as the sidebar's chips spell it.
    machine_label: String,
    /// Its machine's stream is live (always, for this computer).
    connected: bool,
}

/// One machine besides this computer whose projects join the list.
struct Guest {
    machine: MachineId,
    label: String,
    /// Its pill (`machine_short_names.rs`).
    chip: MachineChip,
    is_stale: bool,
}

/// Rewrites this computer's `plans` into the one list: merges the copies of one repository into
/// one entry and adds the projects only other machines have, after this computer's own.
pub(super) fn merge_machines(
    previous: Option<MergeCache>,
    input: &MergeInput<'_>,
    plans: &mut Vec<GroupPlan>,
    next_row_id: &mut u64,
    work: &mut SidebarUpdateWork,
) -> (MergeCache, Option<MergeCache>, MergeOutcome) {
    let store = input.core.presentation();
    let changes = input.changes;
    let mut previous = previous.unwrap_or_default();
    let mut cache = MergeCache {
        machines: BTreeMap::new(),
        retired_guests: Vec::new(),
        rows: if input.rows_all_dirty {
            BTreeMap::new()
        } else {
            std::mem::take(&mut previous.rows)
        },
        worktree_rows: MarkedRows::new(),
        thread_rows: if input.rows_all_dirty {
            BTreeMap::new()
        } else {
            std::mem::take(&mut previous.thread_rows)
        },
    };
    let mut previous_marked = std::mem::take(&mut previous.worktree_rows);
    let fold_worktrees = input.inputs.settings.worktree_sessions_in_project
        && !input.inputs.settings.unified_sidebar;
    let merge_copies = input.inputs.settings.merge_repository_copies;
    for key in changes
        .sessions_changed
        .iter()
        .chain(&changes.sessions_removed)
    {
        cache.rows.remove(key);
        cache.thread_rows.remove(key);
        // A side chat's questions and approvals show on its main session's row.
        if let Some(parent) = store
            .machine(&key.machine)
            .and_then(|entry| entry.effective_session(&key.project_id, &key.session_id))
            .and_then(|session| session.side_chat_parent_session_id.clone())
        {
            cache.rows.remove(&SessionKey {
                machine: key.machine.clone(),
                project_id: key.project_id.clone(),
                session_id: parent,
            });
        }
    }
    cache
        .rows
        .retain(|key, _| !changes.machines_reloaded.contains(&key.machine));
    cache
        .thread_rows
        .retain(|key, _| !changes.machines_reloaded.contains(&key.machine));

    let mut guests = guests(store, input.inputs);
    let mut offline: HashSet<MachineId> = HashSet::new();
    if input.inputs.settings.hide_disconnected_machines {
        offline = guests
            .iter()
            .filter(|guest| guest.is_stale)
            .map(|guest| guest.machine.clone())
            .collect();
        guests.retain(|guest| !guest.is_stale);
        // A thread this computer's coordinator started there, already in this computer's rows.
        if !offline.is_empty() {
            for plan in plans.iter_mut() {
                plan.rows.retain(|row| {
                    row.row
                        .key
                        .as_ref()
                        .is_none_or(|key| !offline.contains(&key.machine))
                });
            }
        }
    }
    for guest in &guests {
        let (machine, replaced) = refresh_guest(
            previous.machines.remove(&guest.machine),
            store,
            input.inputs,
            changes,
            &guest.machine,
        );
        if let Some(replaced) = replaced {
            previous.retired_guests.push(replaced);
        }
        cache.machines.insert(guest.machine.clone(), machine);
    }

    // Every repository the list holds, so one spelled two ways (an SSH alias) is still
    // one entry (`merge_repo_identities`).
    let mut identities: Vec<RepoIdentity> = Vec::new();
    for plan in plans.iter() {
        if let Some(project) = mergeable(plan.kind, plan.project.as_deref()) {
            identities.push(identity_of(project));
        }
    }
    for guest in &guests {
        let machine = &cache.machines[&guest.machine];
        for project in machine.contexts.values() {
            if let Some(project) = mergeable(GroupKind::Project, Some(project)) {
                identities.push(identity_of(project));
            }
        }
    }
    identities.retain(|identity| identity.key != HOME_KEY && identity.key != NO_PROJECT_KEY);
    let canonical = merge_repo_identities(identities.iter());
    // CDXC:RemoteMachines 2026-11-16 DECISION:
    // User: "/Users/madda/dev/shortpoint this project on my windows and mac is the same name but one is actually git project and 1 isn't. why are we grouping them in the sidebar of ghostex?" A project with no git origin (a plain folder, or a repository with no `origin` remote) is only itself in this list: its key names its computer and project id, so it never joins another computer's project, a repository whose name is its folder's name, or another folder of that name on this computer. Only an origin proves two copies are one project; projects with origins still merge by `owner/repo` whatever the host (`merge_repo_identities`), so Ghostex on this Mac, Windows and m7-arch stays one entry. Before this, the Mac's plain `shortpoint` folder (`dir:shortpoint`) joined Windows' `C:\dev\sp` clone of ShortPoint/shortpoint by name.
    let key_of = |machine: &MachineId, project: &ProjectContextInput| -> String {
        if project.is_home {
            return HOME_KEY.to_string();
        }
        if project.is_no_project {
            return NO_PROJECT_KEY.to_string();
        }
        let identity = identity_of(project);
        let from_origin = !identity.key.starts_with("dir:");
        if !from_origin {
            let computer = machine.remote_id().unwrap_or(LOCAL_MACHINE_ID);
            return format!("{}@{computer}#{}", identity.key, project.project_id);
        }
        let key = canonical
            .get(&identity.key)
            .map_or(identity.key, |merged| merged.key.clone());
        // Each folder of a repository is its own project (#461). A folder with no origin is
        // keyed by its own folder name already.
        let folder =
            folder_in_repository(&project.path, project.git_repository_root_path.as_deref())
                .filter(|_| from_origin);
        project_repo_key(&key, folder.as_deref())
    };

    let mut outcome = MergeOutcome::default();
    outcome.left_out.machines = left_out_machines(input.inputs);
    // With this computer left out, its coordinators are too, so a thread of theirs on a computer
    // that shows is drawn where that computer lists it.
    if outcome.left_out.machines.contains(LOCAL_MACHINE_ID) {
        for plan in plans.iter_mut().filter(|plan| !is_home_entry(plan)) {
            plan.rows
                .retain(|row| row_machine_id(&row.row) == LOCAL_MACHINE_ID);
        }
    }
    let mut drawn_keys: HashSet<SessionKey> = plans
        .iter()
        .flat_map(|plan| plan.rows.iter())
        .filter_map(|row| row.row.key.clone())
        .collect();
    // The entries each repository is drawn as, by their index in `plans`: one, unless Merge copies
    // of the same repository is off and a computer has it twice.
    let mut entry_of_key: HashMap<String, Vec<usize>> = HashMap::new();
    let mut copies: BTreeMap<usize, Vec<Copy>> = BTreeMap::new();
    let mut names: BTreeMap<usize, Vec<MachineChip>> = BTreeMap::new();
    let mut dropped: BTreeSet<usize> = BTreeSet::new();
    let local_chip = machine_chip(input.inputs, LOCAL_MACHINE_ID);

    // This computer's projects first, in its own order: a second clone (at the same folder of the
    // repository) joins the first.
    let mut index = 0;
    while index < plans.len() {
        let Some(project) = plans[index]
            .project
            .as_ref()
            .filter(|project| mergeable(plans[index].kind, Some(project.as_ref())).is_some())
            .cloned()
        else {
            index += 1;
            continue;
        };
        let key = key_of(&MachineId::Local, &project);
        let subgroups = subgroups_after(plans, index);
        let copy = Copy {
            machine: MachineId::Local,
            project_id: project.project_id.clone(),
            group_id: plans[index].group_id.clone(),
            project,
            remote_machine: None,
            machine_label: local_chip.name.clone(),
            connected: true,
        };
        let joined = entry_of_key
            .get(&key)
            .and_then(|entries| entries.first().copied())
            .filter(|_| merge_copies);
        match joined {
            None => {
                entry_of_key.entry(key).or_default().push(index);
                copies.insert(index, vec![copy]);
                names.insert(index, vec![local_chip.clone()]);
            }
            Some(entry) => {
                let entry_id = plans[entry].group_id.clone();
                for merged in std::iter::once(index).chain(subgroups.clone()) {
                    let rows = std::mem::take(&mut plans[merged].rows);
                    plans[entry].rows.extend(rows);
                    let folded = std::mem::take(&mut plans[merged].folded_worktrees);
                    plans[entry].folded_worktrees.extend(folded);
                    outcome
                        .merged_into
                        .insert(plans[merged].group_id.clone(), entry_id.clone());
                    dropped.insert(merged);
                }
                copies.entry(entry).or_default().push(copy);
            }
        }
        index = subgroups.end;
    }

    // Then every other machine's, in the machine tabs' order, leaving out the projects filed in a
    // Space this computer keeps in another workspace (`OtherWorkspaceSpaces`).
    let elsewhere = local_spaces_in_other_workspaces(store, input.inputs);
    for guest in &guests {
        let machine = &cache.machines[&guest.machine];
        let filed_elsewhere = elsewhere.guest_projects(store, &guest.machine);
        let needs = side_chat_needs(store, &guest.machine);
        let context = RowContext {
            side_chat_needs: &needs,
            ..*input.context
        };
        // The entry each of this machine's projects went to, so its worktrees follow it there.
        let mut entry_of_copy: HashMap<String, usize> = HashMap::new();
        // Merge copies of the same repository off: an entry takes at most one copy from a
        // machine, and the one whose folder has this copy's name first (CDXC:RemoteMachines
        // 2026-11-09).
        let entry_for = |entry_of_key: &HashMap<String, Vec<usize>>,
                         copies: &BTreeMap<usize, Vec<Copy>>,
                         key: &str,
                         machine: &MachineId,
                         project: &ProjectContextInput|
         -> Option<usize> {
            let entries = entry_of_key.get(key)?;
            if merge_copies {
                return entries.first().copied();
            }
            let open: Vec<usize> = entries
                .iter()
                .copied()
                .filter(|entry| {
                    !copies
                        .get(entry)
                        .is_some_and(|copies| copies.iter().any(|copy| copy.machine == *machine))
                })
                .collect();
            let name = folder_name(&project.path);
            open.iter()
                .copied()
                .find(|entry| {
                    copies.get(entry).is_some_and(|copies| {
                        copies
                            .iter()
                            .any(|copy| folder_name(&copy.project.path) == name)
                    })
                })
                .or_else(|| open.first().copied())
        };
        for project_id in machine.meta.order_with_gbots.iter() {
            let (Some(project), Some(members)) = (
                machine.contexts.get(project_id),
                machine.membership.get(project_id),
            ) else {
                continue;
            };
            if project.bot_profile.is_some() || project.is_autopilot {
                continue;
            }
            let owner = project
                .worktree
                .as_ref()
                .map_or(project_id, |worktree| &worktree.parent_project_id);
            if filed_elsewhere.contains(owner) {
                continue;
            }
            let project_key = ProjectKey {
                machine: guest.machine.clone(),
                project_id: project_id.clone(),
            };
            let group_id = project_key.to_sidebar_group_id();
            let remote_machine = RemoteMachineView {
                machine_id: guest
                    .machine
                    .remote_id()
                    .unwrap_or(LOCAL_MACHINE_ID)
                    .to_string(),
                machine_name: guest.label.clone(),
                project_id: Some(project_id.clone()),
            };
            let mut row_of = |session_id: &str, drawn_keys: &mut HashSet<SessionKey>| {
                let key = SessionKey {
                    machine: guest.machine.clone(),
                    project_id: project_id.clone(),
                    session_id: session_id.to_string(),
                };
                // A coordinator's thread is already drawn under its coordinator.
                if !drawn_keys.insert(key.clone()) {
                    return None;
                }
                guest_row(
                    &mut cache.rows,
                    store,
                    key,
                    &guest.chip,
                    input.inputs,
                    &context,
                    guest.is_stale,
                    next_row_id,
                    work,
                )
            };
            // A worktree whose parent has an entry is listed in it (`worktree_fold.rs`).
            let parent_entry = project
                .worktree
                .as_ref()
                .filter(|_| fold_worktrees)
                .and_then(|worktree| machine.contexts.get(&worktree.parent_project_id))
                .and_then(|parent| mergeable(GroupKind::Project, Some(parent)))
                .and_then(|parent| {
                    entry_of_copy.get(&parent.project_id).copied().or_else(|| {
                        entry_for(
                            &entry_of_key,
                            &copies,
                            &key_of(&guest.machine, parent),
                            &guest.machine,
                            parent,
                        )
                    })
                });
            if let Some(entry) = parent_entry {
                let entry_id = plans[entry].group_id.clone();
                let worktree = row_worktree(&group_id, project);
                let session_ids = members.session_ids.iter().chain(
                    members
                        .subgroups
                        .iter()
                        .flat_map(|subgroup| subgroup.session_ids.iter()),
                );
                for session_id in session_ids {
                    if let Some(row) = row_of(session_id, &mut drawn_keys) {
                        let row = mark_row(
                            row,
                            &worktree,
                            &mut previous_marked,
                            &mut cache.worktree_rows,
                        );
                        plans[entry].rows.push(row);
                    }
                }
                outcome
                    .merged_into
                    .insert(group_id.clone(), entry_id.clone());
                for subgroup in &members.subgroups {
                    outcome
                        .merged_into
                        .insert(subgroup.sidebar_group_id.clone(), entry_id.clone());
                }
                plans[entry].folded_worktrees.push(FoldedWorktreePlan {
                    group_id,
                    project: project.clone(),
                    remote_machine: Some(remote_machine),
                });
                continue;
            }
            let entry = mergeable(GroupKind::Project, Some(project)).and_then(|project| {
                entry_for(
                    &entry_of_key,
                    &copies,
                    &key_of(&guest.machine, project),
                    &guest.machine,
                    project,
                )
            });
            let copy = Copy {
                machine: guest.machine.clone(),
                project_id: project_id.clone(),
                group_id: group_id.clone(),
                project: project.clone(),
                remote_machine: Some(remote_machine.clone()),
                machine_label: guest.label.clone(),
                connected: !guest.is_stale,
            };
            if let Some(entry) = entry {
                let entry_id = plans[entry].group_id.clone();
                let session_ids = members.session_ids.iter().chain(
                    members
                        .subgroups
                        .iter()
                        .flat_map(|subgroup| subgroup.session_ids.iter()),
                );
                for session_id in session_ids {
                    if let Some(row) = row_of(session_id, &mut drawn_keys) {
                        plans[entry].rows.push(row);
                    }
                }
                // That computer's Chief of Staff is a row of the one home list, pinned right under
                // this computer's (ordering.rs `sort_pinned`).
                if let Some(key) = project
                    .is_home
                    .then(|| chief_row_key(store, &guest.machine))
                    .flatten()
                    .filter(|key| drawn_keys.insert(key.clone()))
                {
                    if let Some(row) = guest_row(
                        &mut cache.rows,
                        store,
                        key,
                        &guest.chip,
                        input.inputs,
                        &context,
                        guest.is_stale,
                        next_row_id,
                        work,
                    ) {
                        plans[entry].rows.push(row);
                    }
                }
                outcome.merged_into.insert(group_id, entry_id.clone());
                for subgroup in &members.subgroups {
                    outcome
                        .merged_into
                        .insert(subgroup.sidebar_group_id.clone(), entry_id.clone());
                }
                copies.entry(entry).or_default().push(copy);
                entry_of_copy.insert(project_id.clone(), entry);
                let entry_names = names.entry(entry).or_default();
                if !entry_names.contains(&guest.chip) {
                    entry_names.push(guest.chip.clone());
                }
                continue;
            }
            // A project only this machine has (so far): its own entry, as its tab draws it.
            let rows: Vec<RowRef> = members
                .session_ids
                .iter()
                .filter_map(|session_id| row_of(session_id, &mut drawn_keys))
                .collect();
            let entry = plans.len();
            plans.push(GroupPlan {
                group_id,
                storage_id: super::model::storage_id(
                    &guest.machine,
                    &project_key.to_workspace_project_id(),
                ),
                title: project.title.clone(),
                kind: GroupKind::Project,
                rows,
                project: Some(project.clone()),
                remote_machine: Some(remote_machine.clone()),
                is_stale: guest.is_stale,
                machine_names: Vec::new(),
                action_target: None,
                folded_worktrees: Vec::new(),
                lane: None,
            });
            for subgroup in &members.subgroups {
                let rows: Vec<RowRef> = subgroup
                    .session_ids
                    .iter()
                    .filter_map(|session_id| row_of(session_id, &mut drawn_keys))
                    .collect();
                plans.push(GroupPlan {
                    group_id: subgroup.sidebar_group_id.clone(),
                    storage_id: super::model::storage_id(
                        &guest.machine,
                        &subgroup.sidebar_group_id,
                    ),
                    title: subgroup.title.clone(),
                    kind: GroupKind::Subgroup,
                    rows,
                    project: None,
                    remote_machine: Some(remote_machine.clone()),
                    is_stale: guest.is_stale,
                    machine_names: Vec::new(),
                    action_target: None,
                    folded_worktrees: Vec::new(),
                    lane: None,
                });
            }
            if let Some(project) = mergeable(GroupKind::Project, Some(project)) {
                entry_of_key
                    .entry(key_of(&guest.machine, project))
                    .or_default()
                    .push(entry);
            }
            entry_of_copy.insert(project_id.clone(), entry);
            copies.insert(entry, vec![copy]);
            names.insert(entry, vec![guest.chip.clone()]);
        }
        // Autopilot's supervisor sessions on another computer join the real Main Hub entry under
        // Autopilot (without adding the Autopilot folder as a Main Hub project copy). While Main
        // Hub is off they stay out of the sidebar.
        let home_entry = entry_of_key
            .get(HOME_KEY)
            .and_then(|entries| entries.first().copied())
            .filter(|entry| {
                plans[*entry]
                    .project
                    .as_ref()
                    .is_some_and(|project| project.is_home && !project.is_help_home)
            });
        if let Some(entry) = home_entry {
            let entry_id = plans[entry].group_id.clone();
            for project_id in machine.meta.project_order.iter() {
                let (Some(project), Some(members)) = (
                    machine.contexts.get(project_id),
                    machine.membership.get(project_id),
                ) else {
                    continue;
                };
                if !project.is_autopilot {
                    continue;
                }
                let group_id = ProjectKey {
                    machine: guest.machine.clone(),
                    project_id: project_id.clone(),
                }
                .to_sidebar_group_id();
                let session_ids = members.session_ids.iter().chain(
                    members
                        .subgroups
                        .iter()
                        .flat_map(|subgroup| subgroup.session_ids.iter()),
                );
                let mut lifted_any = false;
                for session_id in session_ids {
                    let key = SessionKey {
                        machine: guest.machine.clone(),
                        project_id: project_id.clone(),
                        session_id: session_id.to_string(),
                    };
                    if !drawn_keys.insert(key.clone()) {
                        continue;
                    }
                    if let Some(row) = guest_row(
                        &mut cache.rows,
                        store,
                        key,
                        &guest.chip,
                        input.inputs,
                        &context,
                        guest.is_stale,
                        next_row_id,
                        work,
                    ) {
                        plans[entry].rows.push(row);
                        lifted_any = true;
                    }
                }
                outcome.merged_into.insert(group_id, entry_id.clone());
                for subgroup in &members.subgroups {
                    outcome
                        .merged_into
                        .insert(subgroup.sidebar_group_id.clone(), entry_id.clone());
                }
                if lifted_any {
                    let entry_names = names.entry(entry).or_default();
                    if !entry_names.contains(&guest.chip) {
                        entry_names.push(guest.chip.clone());
                    }
                }
            }
        }
    }

    outcome.thread_moves = nest_guest_threads(
        plans,
        &mut cache.thread_rows,
        &offline,
        &outcome.left_out.machines,
        input,
        next_row_id,
        work,
    );

    let left_out = &mut outcome.left_out;
    if !left_out.machines.is_empty() {
        for (index, plan) in plans.iter_mut().enumerate() {
            // Ghostex AI is one row for every computer (chief.rs `one_ghostex_ai_row`).
            if dropped.contains(&index) || is_home_entry(plan) {
                continue;
            }
            left_out.take_rows(plan);
            let own = (plan.remote_machine.as_ref())
                .map_or(LOCAL_MACHINE_ID, |remote| remote.machine_id.as_str());
            let shown = match names.get(&index) {
                Some(chips) => {
                    (chips.iter()).any(|chip| !left_out.machines.contains(&chip.machine_id))
                }
                None => !left_out.machines.contains(own),
            };
            if !shown {
                left_out.groups.insert(plan.group_id.clone());
            }
        }
    }
    for (entry, mut entry_names) in names {
        for chip in &mut entry_names {
            chip.left_out = outcome.left_out.machines.contains(&chip.machine_id);
        }
        // While another computer is in the list every project names its computers, one only this
        // computer has too; with this computer alone none does. The one No project group names
        // none: its rows carry their computers.
        if is_one_no_project_entry(&plans[entry]) {
            continue;
        }
        if !guests.is_empty() || entry_names.len() > 1 || plans[entry].remote_machine.is_some() {
            // Of the computers the sidebar shows: with one left there is nothing to choose in this
            // project, so what it hides doesn't apply.
            let several = entry_names.iter().filter(|chip| !chip.left_out).count() > 1;
            plans[entry].machine_names = entry_names;
            // CDXC:RemoteMachines 2026-11-18 DECISION:
            // User: "don't allow me to click on the apple machine logo here to toggle it since it's just 1 machine for this project". A project on one computer has nothing to switch between, so its menu only says which one it is on and a hiding saved while it had other copies no longer applies.
            // Ghostex AI's one row has no icon to show a hidden computer again (chief.rs `one_ghostex_ai_row`).
            let one_row = !input.inputs.settings.unified_sidebar && is_home_entry(&plans[entry]);
            if several && !one_row {
                hide_machines(
                    &mut plans[entry],
                    &input.inputs.ui.collapse.hidden_project_machines,
                );
            }
        }
    }
    for (entry, entry_copies) in &copies {
        if entry_copies.len() > 1 {
            // CDXC:RemoteMachines 2026-12-28 FIX:
            // User: "on mac 16 why is this project in the sidebar dimmed?". Two other computers had it and the first of them was off. The entry took its state from the first computer in the list alone. It is faded only while none of its computers can be reached, whatever their order; each row says it of its own computer. The entry keeps its first copy's id, name and icon while computers come and go, so it stays the same entry.
            // The computers it shows, unless it shows none.
            let hides = |copy: &Copy| {
                let id = machine_id_of(&copy.machine);
                outcome.left_out.machines.contains(id)
                    || (plans[*entry].machine_names.iter())
                        .any(|chip| chip.machine_id == id && chip.hidden)
            };
            let any_shown = entry_copies.iter().any(|copy| !hides(copy));
            let shown: Vec<&Copy> = (entry_copies.iter())
                .filter(|copy| !any_shown || !hides(copy))
                .collect();
            plans[*entry].is_stale = shown.iter().all(|copy| !copy.connected);
            plans[*entry].action_target = action_target(&plans[*entry], &shown);
            let listed = Arc::new(project_copies(entry_copies));
            for copy in entry_copies {
                outcome.copies.insert(copy.group_id.clone(), listed.clone());
            }
            // The user's own copy keeps the entry in the list, whoever added the others
            // (`is_empty_worker_folder` in assemble.rs).
            if let Some(project) = plans[*entry].project.as_mut().filter(|project| {
                project.added_by_agent
                    && entry_copies.iter().any(|copy| !copy.project.added_by_agent)
            }) {
                Arc::make_mut(project).added_by_agent = false;
            }
        }
    }
    // The ids each entry is ordered by: every copy's, so the entry keeps its place whichever copy
    // it is drawn as (`merged_order.rs`).
    let mut order_ids: Vec<Vec<String>> = plans
        .iter()
        .enumerate()
        .map(|(index, plan)| {
            let copies = copies.get(&index).map(|copies| {
                copies
                    .iter()
                    .map(|copy| super::merged_order::workspace_id(&copy.machine, &copy.project_id))
                    .collect()
            });
            super::merged_order::plan_order_ids(plan, copies)
        })
        .collect();
    if !dropped.is_empty() {
        let mut index = 0;
        plans.retain(|_| {
            let keep = !dropped.contains(&index);
            index += 1;
            keep
        });
        let mut index = 0;
        order_ids.retain(|_| {
            let keep = !dropped.contains(&index);
            index += 1;
            keep
        });
    }
    let stored_order = store
        .machine(&MachineId::Local)
        .and_then(|entry| entry.side_state().workspace_groups.as_ref())
        .map(|groups| groups.project_order.as_slice())
        .unwrap_or_default();
    super::merged_order::sort_plans(plans, &mut order_ids, stored_order);
    super::merged_order::lead_with_new_gbots(plans, &mut order_ids, stored_order, |bot| {
        let groups = store
            .machine(&bot.machine)
            .and_then(|entry| entry.side_state().workspace_groups.as_ref());
        let name = super::gbots::place_name(true, &bot.project_id);
        groups.is_some_and(|groups| groups.project_order.contains(&name))
    });
    outcome.rows = super::merged_order::merged_rows(plans, &order_ids);
    previous.worktree_rows = previous_marked;
    let retired = (!previous.is_empty()).then_some(previous);
    (cache, retired, outcome)
}

/// Draws each thread another machine's coordinator runs on a third computer (this one included)
/// under that coordinator, in place of the row its own computer lists, and returns the moves
/// (`MergeOutcome::thread_moves`).
///
/// CDXC:Coordinators 2026-12-03 FIX:
/// User, of four "Security Review ..." sessions m7-arch's coordinator started on this Mac with `ghostex coordinator start-thread --computer`: "why do i see these threads not appearing under you as their coordinator and appearing in sessions instead? pls fix!!". The links were there (m7-arch's coordinator row named all four in `coordinatorRemoteThreads`), but with computers combined this list took another machine's coordinator as a plain row and never read that field: only this computer's coordinators got their borrowed rows (model.rs `remote_thread_rows`), and `fold_cross_project_threads` skips threads of another computer as already drawn. So the thread's own copy stayed under Sessions in its own project. The coordinator's computer is the only one that knows the link, so its row decides, as on the phone since 2026-11-16 (apps/mobile/app/src/contract/mergedComputers.ts `linkRemoteThreads`).
fn nest_guest_threads(
    plans: &mut [GroupPlan],
    thread_rows: &mut BTreeMap<SessionKey, RowRef>,
    offline: &HashSet<MachineId>,
    left_out: &BTreeSet<String>,
    input: &MergeInput<'_>,
    next_row_id: &mut u64,
    work: &mut SidebarUpdateWork,
) -> Vec<(String, String, String)> {
    let store = input.core.presentation();
    // Another machine's coordinators that name threads elsewhere, with the entry that draws each.
    let coordinators: Vec<(usize, SessionKey, Vec<_>)> = plans
        .iter()
        .enumerate()
        .flat_map(|(index, plan)| {
            plan.rows.iter().filter_map(move |row| {
                let key = row.row.key.clone()?;
                (row.row.folds_threads()
                    && !key.machine.is_local()
                    && !left_out.contains(machine_id_of(&key.machine))
                    && !row.row.coordinator_remote_threads.is_empty())
                .then(|| (index, key, row.row.coordinator_remote_threads.clone()))
            })
        })
        .collect();
    let mut moves = Vec::new();
    for (entry, coordinator, threads) in coordinators {
        for thread in &threads {
            let Some(row) = super::model::borrowed_session_row(
                thread_rows,
                next_row_id,
                work,
                store,
                &coordinator.machine,
                Some(&coordinator),
                thread,
                input.inputs,
                input.context,
            ) else {
                continue;
            };
            let Some(key) = row.row.key.clone() else {
                continue;
            };
            // A computer left out of the list leaves out its threads too.
            if offline.contains(&key.machine) || left_out.contains(machine_id_of(&key.machine)) {
                continue;
            }
            let to = plans[entry].group_id.clone();
            for plan in plans.iter_mut() {
                let before = plan.rows.len();
                plan.rows
                    .retain(|drawn| drawn.row.key.as_ref() != Some(&key));
                if plan.rows.len() != before && plan.group_id != to {
                    moves.push((plan.group_id.clone(), key.session_id.clone(), to.clone()));
                }
            }
            plans[entry].rows.push(row);
        }
    }
    moves
}

/// Leaves out the rows of the computers the user hid in this entry, and marks their chips.
///
/// CDXC:RemoteMachines 2026-11-15 DECISION:
/// User, of the computer icons after a project's name: "please allow clicking on machines here to toggle showing or hiding their sessions in that project". Since 2027-01-01 the icons are gone and the list is Computers in the project's ⋯ menu (`computers.rs`). Unticking a computer there hides its sessions in that project only (Pinned and every other section, since the rows never reach the group), and ticking it shows them again. The choice is per project row and per computer and is kept with the sidebar's other collapse state (`hiddenProjectMachinesByKey`), so it survives restarts. While a project hides some, its header says "2 of 3"; while one of the hidden rows waits on the user (an approval, a question, or an unseen finished turn), that carries the row's status dot, the most urgent one, so hiding never swallows a request. The project's own header counts leave hidden rows out. A row with no store key (a browser tab, which is host state) counts as this computer's.
fn hide_machines(plan: &mut GroupPlan, hidden: &BTreeSet<String>) {
    if hidden.is_empty() {
        return;
    }
    let group_id = plan.group_id.clone();
    let mut hidden_ids: Vec<(String, Option<super::view::NeedsYou>)> = Vec::new();
    for chip in plan.machine_names.iter_mut().filter(|chip| !chip.left_out) {
        chip.hidden = hidden.contains(&super::inputs::project_machine_key(
            &group_id,
            &chip.machine_id,
        ));
        if chip.hidden {
            hidden_ids.push((chip.machine_id.clone(), None));
        }
    }
    if hidden_ids.is_empty() {
        return;
    }
    plan.rows.retain(|row| {
        let machine_id = row_machine_id(&row.row);
        let Some((_, needs_you)) = hidden_ids.iter_mut().find(|(id, _)| id == machine_id) else {
            return true;
        };
        if let Some(wait) = row.row.counted_needs_you() {
            if needs_you.is_none_or(|held| urgency(wait) > urgency(held)) {
                *needs_you = Some(wait);
            }
        }
        false
    });
    for chip in &mut plan.machine_names {
        chip.hidden_needs_you = hidden_ids
            .iter()
            .find(|(id, _)| *id == chip.machine_id)
            .and_then(|(_, needs_you)| *needs_you);
    }
}

/// Whether an entry is Ghostex AI's group.
fn is_home_entry(plan: &GroupPlan) -> bool {
    (plan.project.as_ref()).is_some_and(|project| project.is_home)
}

/// The computers whose projects the one list has, this one first.
pub(super) fn machines_in_list(
    store: &PresentationStore,
    inputs: &SidebarInputs,
) -> Vec<MachineId> {
    let others = guests(store, inputs).into_iter().map(|guest| guest.machine);
    std::iter::once(MachineId::Local).chain(others).collect()
}

/// The machines besides this computer whose projects the list takes: every machine tab the host
/// feeds and has loaded, never one that is this computer under another name.
fn guests(store: &PresentationStore, inputs: &SidebarInputs) -> Vec<Guest> {
    inputs
        .host
        .machines
        .iter()
        .filter(|tab| !tab.is_local() && tab.fed && !tab.this_computer)
        .filter_map(|tab| {
            let machine = MachineId::Remote(tab.machine_id.clone());
            let entry = store.machine(&machine)?;
            entry.loaded()?;
            let label = machine_label(inputs, &tab.machine_id);
            Some(Guest {
                chip: machine_chip(inputs, &tab.machine_id),
                label,
                // Its last rows stay, faded.
                is_stale: super::machines::is_out_of_reach(store, &machine),
                machine,
            })
        })
        .collect()
}

/// A machine's pill: its short name as its tab carries it (the host makes it, gx-core
/// `machine_short_names`), and its name.
fn machine_chip(inputs: &SidebarInputs, machine_id: &str) -> MachineChip {
    let name = machine_label(inputs, machine_id);
    let short_name = inputs
        .host
        .machine(machine_id)
        .map(|tab| tab.short_name.trim().to_string())
        .filter(|short| !short.is_empty())
        .unwrap_or_else(|| {
            crate::machine_short_names::machine_short_names(&[
                crate::machine_short_names::MachineNameInput {
                    name: name.clone(),
                    ..Default::default()
                },
            ])
            .remove(0)
        });
    MachineChip {
        name,
        short_name,
        machine_id: machine_id.to_string(),
        ..MachineChip::default()
    }
}

/// A machine's name as its tab spells it.
fn machine_label(inputs: &SidebarInputs, machine_id: &str) -> String {
    inputs
        .host
        .machine(machine_id)
        .map(|tab| tab.label.trim())
        .filter(|label| !label.is_empty())
        .unwrap_or(if machine_id == LOCAL_MACHINE_ID {
            "Local"
        } else {
            machine_id
        })
        .to_string()
}

/// Brings one other machine's projects up to date, keeping what nothing touched.
fn refresh_guest(
    previous: Option<GuestMachine>,
    store: &PresentationStore,
    inputs: &SidebarInputs,
    changes: &ChangeSummary,
    machine: &MachineId,
) -> (GuestMachine, Option<GuestMachine>) {
    let parked = inputs.host.parked_project_ids(machine);
    let ours = |project: &ProjectKey| project.machine == *machine;
    let reloaded = previous
        .as_ref()
        .is_none_or(|previous| previous.parked != *parked)
        || changes.machines_reloaded.contains(machine);
    let meta_dirty = reloaded
        || changes.project_order_changed.contains(machine)
        || changes.projects_changed.iter().any(ours)
        || changes.projects_removed.iter().any(ours)
        || changes.side_state.workspace_groups;
    let dirty_context_projects: BTreeSet<&str> = if reloaded {
        BTreeSet::new()
    } else {
        changes
            .projects_changed
            .iter()
            .chain(&changes.projects_removed)
            .filter(|project| ours(project))
            .map(|project| project.project_id.as_str())
            .collect()
    };
    let Some(entry) = store.machine(machine) else {
        return (
            GuestMachine {
                meta: Arc::new(ProjectMeta::default()),
                parked: parked.clone(),
                membership: BTreeMap::new(),
                contexts: BTreeMap::new(),
            },
            previous,
        );
    };
    let meta = match &previous {
        Some(previous) if !meta_dirty => previous.meta.clone(),
        // The machine's own order document, as its tab reads it.
        _ => Arc::new(build_project_meta(
            entry,
            entry
                .side_state()
                .workspace_groups
                .as_ref()
                .map(|groups| groups.project_order.as_slice())
                .unwrap_or_default(),
            parked,
        )),
    };
    // CDXC:RemoteMachines 2026-12-26 WHY:
    // Previously any single guest project delta dropped the entire `GuestMachine` (rebuilding and
    // synchronously freeing 590+ `Arc<ProjectContextInput>`s with ~5.6 MB of icon strings on the
    // UI main thread, causing multi-second window freezes under memory pressure). When only a
    // subset of projects changed (and neither `machines_reloaded` nor `parked` changed), retain
    // untouched `Arc<ProjectContextInput>` and `Arc<ProjectMembers>` entries whose overlay and
    // worktree count stayed identical.
    let dirty_projects: BTreeSet<&str> = changes
        .session_order_changed
        .iter()
        .filter(|project| ours(project))
        .map(|project| project.project_id.as_str())
        .chain(
            changes
                .sessions_changed
                .iter()
                .chain(&changes.sessions_removed)
                .filter(|session| session.machine == *machine)
                .map(|session| session.project_id.as_str()),
        )
        .chain(dirty_context_projects.iter().copied())
        .collect();
    let mut membership = BTreeMap::new();
    let mut contexts = BTreeMap::new();
    // Its GBots too, so the GBots space lists every computer's GBots (they all live on the main
    // computer once moved there: CDXC:GBots 2026-12-10 in gxserver gbots/main_computer/mod.rs).
    for project_id in &meta.order_with_gbots {
        let members = previous
            .as_ref()
            .filter(|_| {
                !reloaded
                    && !changes.side_state.workspace_groups
                    && !dirty_projects.contains(project_id.as_str())
            })
            .and_then(|previous| previous.membership.get(project_id).cloned())
            .unwrap_or_else(|| Arc::new(project_members(store, entry, machine, project_id)));
        membership.insert(project_id.clone(), members);
        let context_reusable = !reloaded
            && !dirty_context_projects.contains(project_id.as_str())
            && (!meta_dirty
                || previous.as_ref().is_some_and(|prev| {
                    let owner_id = ProjectKey {
                        machine: machine.clone(),
                        project_id: project_id.clone(),
                    }
                    .to_workspace_project_id();
                    prev.meta.same_project_overlay(&meta, project_id)
                        && prev.meta.worktree_count(&owner_id) == meta.worktree_count(&owner_id)
                }));
        let context = previous
            .as_ref()
            .filter(|_| context_reusable)
            .and_then(|previous| previous.contexts.get(project_id).cloned())
            .or_else(|| {
                super::model::project_context(store, machine, &meta, project_id, inputs).map(
                    |mut project| {
                        // The git numbers are this computer's, by its own project ids.
                        project.diff_stats = Default::default();
                        Arc::new(project)
                    },
                )
            });
        if let Some(context) = context {
            contexts.insert(project_id.clone(), context);
        }
    }
    (
        GuestMachine {
            meta,
            parked: parked.clone(),
            membership,
            contexts,
        },
        previous,
    )
}

/// The project a plan stands for, when it may share an entry with another copy: a project group
/// that is neither a bot, an Autopilot system project, nor a worktree.
fn mergeable(
    kind: GroupKind,
    project: Option<&ProjectContextInput>,
) -> Option<&ProjectContextInput> {
    project.filter(|project| {
        kind == GroupKind::Project
            && project.bot_profile.is_none()
            && project.gbot.is_none()
            && !project.is_autopilot
            && project.worktree.is_none()
    })
}

/// The key every computer's home project shares, so the homes are one entry (`identity_of`).
pub(super) const HOME_KEY: &str = "home:";

/// The key every computer's No project project shares, so they are one entry (`identity_of`).
pub(super) const NO_PROJECT_KEY: &str = "no-project:";

/// Whether an entry is the one No project group: it names no computer on its header and its New
/// Chat (header button) starts on the copy the entry is drawn as, this computer's.
///
/// CDXC:Projects 2026-12-01 DECISION:
/// User, of three "No project" groups in the sidebar, one per computer: "merge these 3 pls (No project) like we did for Ghostex AI". With computers combined, every computer's No project project (`is_no_project`) has the same key, so they are one "No project" group whose header names no computer; its chats from every computer are one list (Pinned included), each chat keeping its computer's icon on its row. User (Q313 "This computer"): New Chat, from the header button, starts on this computer (the entry is drawn as this computer's copy), not on the copy a chat last started in as other merged projects do (Q1353). The phone matches (apps/mobile/app/src/contract/mergedComputers.ts `keyOf`, components/sessions/drawerModel.ts `withOrigins`; Q314 "Phone too").
fn is_one_no_project_entry(plan: &GroupPlan) -> bool {
    plan.project
        .as_ref()
        .is_some_and(|project| project.is_no_project)
}

/// CDXC:Chief 2026-11-08 DECISION:
/// User (Q1993): with computers combined, Main Hub is "one list with a small computer chip on each chat instead of one header per computer"; then: "can have multiple chiefs of staff from different machines in 1 place". Every computer's home project (`is_home`) has the same key, so the homes are one entry under the Main Hub header, each other computer's chat carrying that computer's chip like any merged project's, and each computer's Chief of Staff pinned at the top (`chief_row_key`, ordering.rs `sort_pinned`). Supersedes one header per computer (Q1913).
fn identity_of(project: &ProjectContextInput) -> RepoIdentity {
    if project.is_home {
        return RepoIdentity {
            key: HOME_KEY.to_string(),
            label: project.title.clone(),
        };
    }
    if project.is_no_project {
        return RepoIdentity {
            key: NO_PROJECT_KEY.to_string(),
            label: project.title.clone(),
        };
    }
    repo_identity(
        project.git_remote_origin_url.as_deref(),
        &project.path,
        None,
        &project.title,
    )
}

/// A project folder's own name, as the copies of one repository are told apart by.
pub(crate) fn folder_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
}

/// An entry's copies as the New Coordinator dialog lists them, in the entry's order: each named
/// by its computer, and by the end of its folder's path when that computer has more than one.
fn project_copies(copies: &[Copy]) -> Vec<ProjectCopy> {
    copies
        .iter()
        .enumerate()
        .map(|(index, copy)| {
            let siblings: Vec<&str> = copies
                .iter()
                .enumerate()
                .filter(|(other, sibling)| *other != index && sibling.machine == copy.machine)
                .map(|(_, sibling)| sibling.project.path.as_str())
                .collect();
            let label = if siblings.is_empty() {
                copy.machine_label.clone()
            } else {
                format!(
                    "{} · {}",
                    copy.machine_label,
                    distinguishing_path(&copy.project.path, &siblings)
                )
            };
            ProjectCopy {
                group_id: copy.group_id.clone(),
                label,
                computer: copy.machine_label.clone(),
                machine_id: copy
                    .machine
                    .remote_id()
                    .unwrap_or(LOCAL_MACHINE_ID)
                    .to_string(),
                project_id: copy.project_id.clone(),
                connected: copy.connected,
            }
        })
        .collect()
}

/// The shortest end of `path` (whole folder names) that none of `others` ends with: the folder's
/// name, or `customer-a/repo` beside `customer-b/repo`.
pub(crate) fn distinguishing_path(path: &str, others: &[&str]) -> String {
    let parts = path_parts(path);
    let others: Vec<Vec<&str>> = others.iter().map(|other| path_parts(other)).collect();
    for take in 1..=parts.len() {
        let tail = &parts[parts.len() - take..];
        if others.iter().all(|other| !other.ends_with(tail)) {
            return tail.join("/");
        }
    }
    parts.join("/")
}

fn path_parts(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect()
}

/// The session groups drawn right after the project plan at `index`, as indices.
fn subgroups_after(plans: &[GroupPlan], index: usize) -> std::ops::Range<usize> {
    let end = plans[index + 1..]
        .iter()
        .position(|plan| plan.kind != GroupKind::Subgroup)
        .map_or(plans.len(), |offset| index + 1 + offset);
    index + 1..end
}

/// The copy an entry's creating actions go to, when that is not the entry's own: the one its newest
/// session started in, or for No project the entry's own. A copy whose computer can't be reached
/// takes them only while no other can.
fn action_target(plan: &GroupPlan, copies: &[&Copy]) -> Option<PlanActionTarget> {
    let takes_new = |copy: &&Copy| copy.connected || plan.is_stale;
    let mut open = copies.iter().copied().filter(takes_new);
    let newest = plan
        .rows
        .iter()
        .filter(|_| !is_one_no_project_entry(plan))
        .filter_map(|row| {
            Some((
                row.row.timing.created_ms.unwrap_or(0),
                row.row.key.as_ref()?,
            ))
        })
        .filter(|(_, key)| open.clone().any(|copy| copy.machine == key.machine))
        .max_by_key(|(created_ms, _)| *created_ms)
        .and_then(|(_, key)| {
            open.clone()
                .find(|copy| copy.machine == key.machine && copy.project_id == key.project_id)
        });
    let copy = newest
        .or_else(|| open.clone().find(|copy| copy.group_id == plan.group_id))
        .or_else(|| open.next())?;
    (copy.group_id != plan.group_id).then(|| PlanActionTarget {
        group_id: copy.group_id.clone(),
        project: copy.project.clone(),
        remote_machine: copy.remote_machine.clone(),
    })
}

/// `machine`'s Chief of Staff session, listed in the one home entry even when it still lives in
/// that computer's Ghostex config folder project.
fn chief_row_key(store: &PresentationStore, machine: &MachineId) -> Option<SessionKey> {
    let loaded = store.machine(machine)?.loaded()?;
    let session = loaded.server_sessions().find(|session| session.is_chief)?;
    Some(SessionKey {
        machine: machine.clone(),
        project_id: session.project_id.clone(),
        session_id: session.session_id.clone(),
    })
}

/// Another machine's session row: the one already held when nothing touched it.
#[allow(clippy::too_many_arguments)]
fn guest_row(
    rows: &mut BTreeMap<SessionKey, RowRef>,
    store: &PresentationStore,
    key: SessionKey,
    machine: &MachineChip,
    inputs: &SidebarInputs,
    context: &RowContext<'_>,
    is_stale: bool,
    next_row_id: &mut u64,
    work: &mut SidebarUpdateWork,
) -> Option<RowRef> {
    let out_of_reach = is_stale.then_some(true);
    let is_autopilot = store
        .loaded(&key.machine)
        .and_then(|loaded| loaded.project(&key.project_id))
        .is_some_and(|project| project.autopilot_supervisor_project);
    let muted = super::model::project_is_muted(store, &key.machine, &key.project_id);
    if let Some(row) = rows.get_mut(&key).filter(|row| {
        row.row.machine_name.as_deref() == Some(machine.name.as_str())
            && row.row.machine_short_name.as_deref() == Some(machine.short_name.as_str())
            && row.row.is_autopilot_supervisor == is_autopilot
            && row.row.muted == muted
    }) {
        if row.row.is_out_of_reach != out_of_reach {
            Arc::make_mut(&mut row.row).is_out_of_reach = out_of_reach;
        }
        return Some(row.clone());
    }
    let session = store
        .machine(&key.machine)?
        .effective_session(&key.project_id, &key.session_id)?;
    let sidebar_id = key.to_sidebar_session_id();
    let mut row = session_row(
        key.clone(),
        &session,
        super::inputs::CloseAfterDoneInput::from_session(&session).as_ref(),
        inputs.host.local_delayed_sends.get(&sidebar_id),
        context,
    );
    row.mark_autopilot_supervisor(is_autopilot);
    row.muted = muted;
    row.machine_name = Some(machine.name.clone());
    row.machine_short_name = Some(machine.short_name.clone());
    row.is_out_of_reach = out_of_reach;
    *next_row_id += 1;
    work.rows_built += 1;
    let row = RowRef {
        id: *next_row_id,
        row: Arc::new(row),
    };
    rows.insert(key, row.clone());
    Some(row)
}

/// This computer's Spaces and groups with every other computer's added (by id, else by name), so a
/// project only another computer has is in its Space and its group here too. The documents are
/// kept alike (`project_docs::shared`); this reads them before a pass has, and holds the other
/// computers' own project ids, which only their projects' entries match.
pub(super) fn union_documents(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    spaces: Option<SpacesState>,
    mut collections: CollectionsState,
) -> (Option<SpacesState>, CollectionsState) {
    let mut spaces = spaces;
    let elsewhere = local_spaces_in_other_workspaces(store, inputs);
    for guest in guests(store, inputs) {
        let Some(side) = store
            .machine(&guest.machine)
            .map(|entry| entry.side_state())
        else {
            continue;
        };
        if let Some(theirs) = side.project_collections.as_ref() {
            let mut renamed: BTreeMap<String, String> = BTreeMap::new();
            for collection in CollectionsState::from_wire(theirs).collections {
                let key = collection.title.trim().to_lowercase();
                let found = collections.collections.iter_mut().find(|ours| {
                    ours.collection_id == collection.collection_id
                        || (!key.is_empty() && ours.title.trim().to_lowercase() == key)
                });
                match found {
                    Some(ours) => {
                        renamed
                            .insert(collection.collection_id.clone(), ours.collection_id.clone());
                        for project_id in collection.project_ids {
                            if !ours.project_ids.contains(&project_id) {
                                ours.project_ids.push(project_id);
                            }
                        }
                    }
                    None => collections.collections.push(collection),
                }
            }
            if let (Some(ours), Some(theirs)) = (spaces.as_mut(), side.spaces.as_ref()) {
                let theirs = elsewhere.leave_out(SpacesState::from_wire(theirs), ours);
                union_spaces(ours, &theirs, &renamed);
            }
        } else if let (Some(ours), Some(theirs)) = (spaces.as_mut(), side.spaces.as_ref()) {
            let theirs = elsewhere.leave_out(SpacesState::from_wire(theirs), ours);
            union_spaces(ours, &theirs, &BTreeMap::new());
        }
    }
    (spaces, collections)
}

/// [`union_documents`]' Spaces alone, with this computer's groups to read the others' through.
pub(crate) fn union_spaces_of(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    spaces: SpacesState,
) -> SpacesState {
    let collections = store
        .machine(&MachineId::Local)
        .and_then(|entry| entry.side_state().project_collections.as_ref())
        .map(CollectionsState::from_wire)
        .unwrap_or_default();
    union_documents(store, inputs, Some(spaces.clone()), collections)
        .0
        .unwrap_or(spaces)
}

/// This computer's Spaces that belong to a workspace other than the window's, and those that
/// belong to the window's, by id and by name.
///
/// CDXC:Workspaces 2026-11-21 WHY:
/// Settings sync gives every computer the same Spaces but not their workspace (workspace ids are each computer's own), so another computer holds a Work Space of this one in its own default workspace. The one list added every other computer's Spaces after the window's workspace filter had run, and a Space made in Work showed (empty) in Personal too. Another computer's Space that this computer files in another workspace, matched the way [`union_spaces`] matches (by id, else by name), stays out; one this computer does not have still joins.
///
/// CDXC:Workspaces 2026-11-21 DECISION:
/// User (via the coordinator, option b after the review): "also leave out another computer's projects whose Space this computer files in another workspace, so Work projects follow their Space and never show in Personal". Another computer's project filed in such a Space (directly, through its group, or as a worktree of such a project) is left out of the one list too, instead of falling to Other.
#[derive(Default)]
struct OtherWorkspaceSpaces {
    ids: BTreeSet<String>,
    names: BTreeSet<String>,
    shown_ids: BTreeSet<String>,
    shown_names: BTreeSet<String>,
}

fn local_spaces_in_other_workspaces(
    store: &PresentationStore,
    inputs: &SidebarInputs,
) -> OtherWorkspaceSpaces {
    let mut found = OtherWorkspaceSpaces::default();
    let Some(workspace) = super::workspaces::window_workspace(store, inputs, &MachineId::Local)
    else {
        return found;
    };
    let Some(local) = store
        .machine(&MachineId::Local)
        .and_then(|entry| entry.side_state().spaces.as_ref())
    else {
        return found;
    };
    for space in local.spaces.values() {
        let (ids, names) = match workspace.row_shows_space(space.workspace_id.as_deref()) {
            true => (&mut found.shown_ids, &mut found.shown_names),
            false => (&mut found.ids, &mut found.names),
        };
        ids.insert(space.space_id.clone());
        names.insert(space.name.trim().to_lowercase());
    }
    found
}

impl OtherWorkspaceSpaces {
    /// `theirs` without the Spaces this computer files in another workspace. A name this window's
    /// own Spaces also use still joins, as [`union_spaces`] would have merged it there.
    fn leave_out(&self, mut theirs: SpacesState, ours: &SpacesState) -> SpacesState {
        if self.ids.is_empty() {
            return theirs;
        }
        let shown_names: BTreeSet<String> = ours
            .spaces
            .values()
            .map(|space| space.name.trim().to_lowercase())
            .collect();
        theirs.spaces.retain(|space_id, space| {
            ours.spaces.contains_key(space_id)
                || shown_names.contains(&space.name.trim().to_lowercase())
                || !self.files_elsewhere(space_id, &space.name)
        });
        theirs
            .order
            .retain(|space_id| theirs.spaces.contains_key(space_id));
        theirs
    }

    /// Whether another computer's Space is one this computer files in another workspace: by id,
    /// else by a name none of the window's own Spaces use.
    fn files_elsewhere(&self, space_id: &str, name: &str) -> bool {
        if self.shown_ids.contains(space_id) {
            return false;
        }
        if self.ids.contains(space_id) {
            return true;
        }
        let name = name.trim().to_lowercase();
        !self.shown_names.contains(&name) && self.names.contains(&name)
    }

    /// `machine`'s projects filed (directly or through their group) in a Space this computer
    /// files in another workspace. A worktree project follows its parent's.
    fn guest_projects(&self, store: &PresentationStore, machine: &MachineId) -> HashSet<String> {
        let mut projects = HashSet::new();
        if self.ids.is_empty() {
            return projects;
        }
        let Some(side) = store.machine(machine).map(|entry| entry.side_state()) else {
            return projects;
        };
        let Some(spaces) = side.spaces.as_ref() else {
            return projects;
        };
        let collections = side
            .project_collections
            .as_ref()
            .map(CollectionsState::from_wire)
            .unwrap_or_default();
        for space in spaces.spaces.values() {
            if !self.files_elsewhere(&space.space_id, &space.name) {
                continue;
            }
            projects.extend(space.member_project_ids.iter().cloned());
            for collection in &collections.collections {
                if space
                    .member_collection_ids
                    .contains(&collection.collection_id)
                {
                    projects.extend(collection.project_ids.iter().cloned());
                }
            }
        }
        projects
    }
}

/// `theirs` folded into `ours`, its group ids read through `renamed` (their id → ours).
fn union_spaces(ours: &mut SpacesState, theirs: &SpacesState, renamed: &BTreeMap<String, String>) {
    for space in theirs.ordered() {
        let key = space.name.trim().to_lowercase();
        let found = ours.order.iter().find(|id| {
            ours.spaces.get(*id).is_some_and(|ours| {
                ours.space_id == space.space_id
                    || (!key.is_empty() && ours.name.trim().to_lowercase() == key)
            })
        });
        let id = match found {
            Some(id) => id.clone(),
            None => {
                let mut copy = space.clone();
                copy.member_collection_ids.clear();
                copy.member_project_ids.clear();
                ours.order.push(copy.space_id.clone());
                ours.spaces.insert(copy.space_id.clone(), copy);
                space.space_id.clone()
            }
        };
        let Some(target) = ours.spaces.get_mut(&id) else {
            continue;
        };
        for collection_id in &space.member_collection_ids {
            let collection_id = renamed.get(collection_id).unwrap_or(collection_id);
            if !target.member_collection_ids.contains(collection_id) {
                target.member_collection_ids.push(collection_id.clone());
            }
        }
        for project_id in &space.member_project_ids {
            if !target.member_project_ids.contains(project_id) {
                target.member_project_ids.push(project_id.clone());
            }
        }
    }
}
