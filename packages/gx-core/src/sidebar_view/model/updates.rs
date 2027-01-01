//! Change detection, machine summaries and focus for a sidebar update.

use super::*;

/// The sidebar session ids whose host-owned timers changed.
pub(super) fn changed_timer_keys(
    previous: &SidebarInputs,
    next: &SidebarInputs,
) -> BTreeSet<String> {
    let mut keys: BTreeSet<String> = BTreeSet::new();
    for key in previous
        .host
        .local_delayed_sends
        .keys()
        .chain(next.host.local_delayed_sends.keys())
    {
        if previous.host.local_delayed_sends.get(key) != next.host.local_delayed_sends.get(key) {
            keys.insert(key.clone());
        }
    }
    keys
}

/// `combined-session:<project>:<session>` back to its parts.
pub(super) fn parse_sidebar_session_key(sidebar_session_id: &str) -> Option<(String, String)> {
    SessionKey::parse_sidebar_session_id(sidebar_session_id)
        .map(|key| (key.project_id, key.session_id))
}

/// The id a group's own UI state is stored under.
///
/// `projectNativeSidebarGroup` prefixes every group of a remote machine with `remote:<machine>:`,
/// on top of an id that already names the machine for a project group. The double prefix is what
/// the persisted collapse state holds, so it is reproduced rather than tidied up.
pub(in crate::sidebar_view) fn storage_id(machine: &MachineId, raw: &str) -> String {
    match machine.remote_id() {
        None => raw.to_string(),
        Some(machine_id) => format!("remote:{machine_id}:{raw}"),
    }
}

/// The badge counts of every machine tab the host offers EXCEPT the selected one, whose counts
/// come out of the groups the list just built.
///
/// A machine whose rows the burst did not touch keeps the count it had: the walk is over every
/// session of that machine and a tab strip is redrawn far more often than a machine's rows move.
/// Leaving the selected machine out is what keeps a one-machine sidebar paying nothing for this.
pub(super) fn machine_summaries(
    store: &PresentationStore,
    selected: &MachineId,
    inputs: &SidebarInputs,
    previous: Option<&BTreeMap<MachineId, MachineSummary>>,
    changes: &ChangeSummary,
) -> (BTreeMap<MachineId, MachineSummary>, usize) {
    let mut summaries: BTreeMap<MachineId, MachineSummary> = BTreeMap::new();
    let mut built = 0usize;
    let wanted = inputs
        .host
        .machines
        .iter()
        .map(|machine| machine_id(&machine.machine_id))
        .chain(std::iter::once(MachineId::Local));
    for machine in wanted {
        if machine == *selected || summaries.contains_key(&machine) {
            continue;
        }
        // Another computer's coming or going moves the coordinators here with threads there
        // (`machines.rs` `sessions_with_working_crew`).
        let touched = !changes.machines_reloaded.is_empty()
            || !changes.connection_changed.is_empty()
            || changes.project_order_changed.contains(&machine)
            || changes
                .sessions_changed
                .iter()
                .chain(&changes.sessions_removed)
                .any(|session| session.machine == machine)
            || changes
                .projects_changed
                .iter()
                .chain(&changes.projects_removed)
                .any(|project| project.machine == machine)
            || changes
                .session_order_changed
                .iter()
                .any(|project| project.machine == machine)
            // The user-made groups of every machine live in this computer's document.
            || changes.side_state.workspace_groups
            // A project filed into, or out of, a hidden collection moves the counts.
            || changes.side_state.project_collections;
        let summary = match previous
            .filter(|_| !touched)
            .and_then(|held| held.get(&machine))
        {
            Some(summary) => *summary,
            None => {
                built += 1;
                machine_tab_summary(
                    store,
                    &machine,
                    inputs.host.parked_project_ids(&machine),
                    &inputs.ui,
                    &machine_collections(store, inputs, &machine),
                )
            }
        };
        summaries.insert(machine, summary);
    }
    (summaries, built)
}

/// The project collections a machine's list files its projects by.
pub(in crate::sidebar_view) fn machine_collections(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    machine: &MachineId,
) -> CollectionsState {
    let side_state = store.machine(machine).map(|entry| entry.side_state());
    match side_state.and_then(|side| side.project_collections.as_ref()) {
        // A document has arrived for this machine, so the daemon is authoritative from
        // here on, an empty one included: after the user deletes their last collection
        // the stored copy still holds it for as long as it takes the sidebar to write,
        // and falling back to it there would draw the collection the user just removed.
        Some(state) => CollectionsState::from_wire(state),
        None => inputs
            .host
            .stored_project_collections
            .as_ref()
            .map(CollectionsState::from_local_json)
            .unwrap_or_default(),
    }
}

pub(super) fn machine_id(selected_machine_id: &str) -> MachineId {
    if selected_machine_id == LOCAL_MACHINE_ID {
        MachineId::Local
    } else {
        MachineId::Remote(selected_machine_id.to_string())
    }
}

/// Focus in the vocabulary the rows compare against: raw session ids of this machine.
pub(super) fn focus_key(core: &Core, machine: &MachineId, merging: bool) -> FocusKey {
    let focus = core.focus();
    // A Cloud Box session is drawn in its home project on this computer's tab, so its focus is
    // this tab's focus, and the project it lives in on the box reads as that home project. The
    // one-list sidebar draws every machine's sessions (`merged.rs`).
    let drawn_here = |owner: &MachineId| {
        merging
            || owner == machine
            || (machine.is_local() && crate::cloud_boxes::is_cloud_box_machine(owner))
    };
    if let Some(pending) = core.pending_focus().filter(|pending| {
        drawn_here(&pending.machine) && core.presentation().session(pending).is_some()
    }) {
        let project = pending.project_key();
        return FocusKey {
            active_group_id: Some(project.to_sidebar_group_id()),
            active_project_id: (pending.machine == *machine).then(|| pending.project_id.clone()),
            focused_session_id: Some(pending.session_id.clone()),
            visible_session_ids: vec![pending.session_id.clone()],
        };
    }
    let home_project = |owner: &MachineId| -> Option<String> {
        core.cloud_boxes()
            .of_machine(owner)
            .and_then(|cloud_box| cloud_box.home_project_id.clone())
    };
    let box_home = focus
        .active_project
        .as_ref()
        .filter(|project| {
            machine.is_local() && crate::cloud_boxes::is_cloud_box_machine(&project.machine)
        })
        .and_then(|project| home_project(&project.machine));
    FocusKey {
        active_group_id: match &box_home {
            Some(home) => Some(ProjectKey::local(home.clone()).to_sidebar_group_id()),
            None => focus
                .active_group
                .as_ref()
                .map(crate::focus::ActiveGroup::to_sidebar_group_id),
        },
        active_project_id: box_home.or_else(|| {
            focus
                .active_project
                .as_ref()
                .filter(|project| project.machine == *machine)
                .map(|project| project.project_id.clone())
        }),
        focused_session_id: focus
            .focused_session
            .as_ref()
            .filter(|session| drawn_here(&session.machine))
            .map(|session| session.session_id.clone()),
        visible_session_ids: focus
            .visible_sessions
            .iter()
            .filter(|session| drawn_here(&session.machine))
            .map(|session| session.session_id.clone())
            .collect(),
    }
}

pub(super) fn min_deadline(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (value, None) | (None, value) => value,
    }
}

/// A change summary that invalidates everything, for the from-scratch build.
pub(super) fn full_change_summary() -> ChangeSummary {
    ChangeSummary::default()
}
