//! Which computers the one list shows: the whole sidebar's choice (Sort & Filter › Computers), and
//! what it leaves out.
//!
//! CDXC:RemoteMachines 2027-01-01 DECISION:
//! User: "please let's not show these icons for the machines on the project header in the sidebar … since some ppl hae tens of machines", "maybe we filter the whole sidebar from sort & filter instead of here inside each project", and of the three designs on the page (Q4149): "do A". A project's header names no computer. Sort & Filter › Computers hides computers in the whole sidebar, and Computers in a project's ⋯ menu hides them in that project only (`merged.rs` `hide_machines`); both open the same list, built like the Inbox's project filter (sidebar_menu/computers.rs). The hidden ones are what is kept, so a new computer shows. While some are hidden a line above the projects says how many show and carries the dot of a hidden chat that waits, so hiding never swallows a request. A new session starts on a computer that is shown. The Unified sidebar keeps its own filter, and Separate by machine has a tab per computer instead. It supersedes the icons of 2026-11-15 and 2026-11-18 on the header.
//! SEE-ALSO: apps/mobile/app/src/machines/shownComputers.ts (the phone's twin).

use std::collections::{BTreeMap, BTreeSet};

use crate::keys::{MachineId, ProjectKey};

use super::groups::{GroupKind, GroupPlan};
use super::inputs::{SidebarInputs, LOCAL_MACHINE_ID};
use super::view::{NeedsYou, SidebarView};

/// One computer of the one list, as Sort & Filter › Computers offers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedComputer {
    pub machine_id: String,
    pub label: String,
    pub connected: bool,
    /// Left out of the whole sidebar.
    pub hidden: bool,
    /// While hidden, the most urgent wait among the chats it leaves out.
    pub hidden_needs_you: Option<NeedsYou>,
}

/// The computers the list can be narrowed to, this one first; empty where there is nothing to
/// choose: one computer, a tab per computer, or the Unified sidebar.
pub(super) fn listed_computers(inputs: &SidebarInputs) -> Vec<ListedComputer> {
    if !inputs.host.merge_machines
        || inputs.settings.separate_by_machine
        || inputs.settings.unified_sidebar
    {
        return Vec::new();
    }
    let hidden = &inputs.ui.collapse.hidden_machines;
    let mut computers: Vec<ListedComputer> = inputs
        .host
        .machines
        .iter()
        .filter(|tab| tab.is_local() || !tab.this_computer)
        .map(|tab| ListedComputer {
            machine_id: tab.machine_id.clone(),
            label: match tab.label.trim() {
                "" => tab.machine_id.clone(),
                label => label.to_string(),
            },
            connected: tab.is_local() || tab.is_connected(),
            hidden: hidden.contains(&tab.machine_id),
            hidden_needs_you: None,
        })
        .collect();
    computers.sort_by_key(|computer| computer.machine_id != LOCAL_MACHINE_ID);
    if computers.len() < 2 {
        computers.clear();
    }
    computers
}

/// The ids of the computers the whole sidebar leaves out, while there is a choice at all.
pub(super) fn left_out_machines(inputs: &SidebarInputs) -> BTreeSet<String> {
    if inputs.ui.collapse.hidden_machines.is_empty() {
        return BTreeSet::new();
    }
    listed_computers(inputs)
        .into_iter()
        .filter(|computer| computer.hidden)
        .map(|computer| computer.machine_id)
        .collect()
}

pub(super) fn machine_id_of(machine: &MachineId) -> &str {
    machine.remote_id().unwrap_or(LOCAL_MACHINE_ID)
}

/// The computer a row's session runs on; a browser tab, which is host state, is this computer's.
pub(super) fn row_machine_id(row: &super::view::SessionRow) -> &str {
    row.key
        .as_ref()
        .map_or(LOCAL_MACHINE_ID, |key| machine_id_of(&key.machine))
}

/// What the whole sidebar's choice left out.
#[derive(Default)]
pub(super) struct LeftOutComputers {
    pub(super) machines: BTreeSet<String>,
    /// The groups only those computers have.
    pub(super) groups: BTreeSet<String>,
    /// The most urgent wait each of them hides.
    pub(super) waits: BTreeMap<String, NeedsYou>,
}

impl LeftOutComputers {
    /// Takes the left out computers' rows out of `plan`.
    pub(super) fn take_rows(&mut self, plan: &mut GroupPlan) {
        if self.machines.is_empty() {
            return;
        }
        let (machines, waits) = (&self.machines, &mut self.waits);
        plan.rows.retain(|row| {
            let machine_id = row_machine_id(&row.row);
            if !machines.contains(machine_id) {
                return true;
            }
            if let Some(wait) = row.row.counted_needs_you() {
                let held = waits.entry(machine_id.to_string()).or_insert(wait);
                if urgency(wait) > urgency(*held) {
                    *held = wait;
                }
            }
            false
        });
    }

    /// The list's chats without a project, which Ghostex AI's other chats have joined since the
    /// merge (`chief.rs` `one_ghostex_ai_row`).
    pub(super) fn take_chats(&mut self, plans: &mut [GroupPlan]) {
        for plan in plans {
            let chats = plan.kind == GroupKind::Project
                && (plan.project.as_ref()).is_some_and(|project| project.is_no_project);
            if chats {
                self.take_rows(plan);
            }
        }
    }

    /// The computers of the list with what each hides.
    pub(super) fn computers(&self, inputs: &SidebarInputs) -> Vec<ListedComputer> {
        let mut computers = listed_computers(inputs);
        for computer in &mut computers {
            computer.hidden_needs_you = self.waits.get(&computer.machine_id).copied();
        }
        computers
    }
}

impl SidebarView {
    /// Where a new session asked for from the project `group_id` starts: that copy, or while its
    /// computer is hidden (in the sidebar or in this project) the copy on one that shows. A project
    /// no shown computer has keeps its own.
    pub fn shown_copy(&self, group_id: &str) -> String {
        let Some(own) = ProjectKey::parse_sidebar_group_id(group_id) else {
            return group_id.to_string();
        };
        let copies = self.project_copies(group_id).unwrap_or_default();
        let is_copy = |id: &str| id == group_id || copies.iter().any(|copy| copy.group_id == id);
        let entry = (self.groups.iter()).find(|group| is_copy(&group.core.group_id));
        let hidden = |machine_id: &str| {
            let left_out = (self.computers.iter())
                .any(|computer| computer.hidden && computer.machine_id == machine_id);
            left_out
                || entry.is_some_and(|entry| {
                    (entry.core.machine_names.iter())
                        .any(|chip| chip.hidden && chip.machine_id == machine_id)
                })
        };
        if !hidden(machine_id_of(&own.machine)) {
            return group_id.to_string();
        }
        // The copy the entry's own buttons start in: its newest shown chat's.
        let target = entry.map(|entry| match &entry.core.action_target {
            Some(target) => target.group_id.as_str(),
            None => entry.core.group_id.as_str(),
        });
        let shown = || copies.iter().filter(|copy| !hidden(&copy.machine_id));
        shown()
            .find(|copy| Some(copy.group_id.as_str()) == target)
            .or_else(|| shown().find(|copy| copy.connected))
            .or_else(|| shown().next())
            .map_or(group_id, |copy| copy.group_id.as_str())
            .to_string()
    }
}

/// The most urgent of the waits hidden computers hold.
pub fn most_urgent(waits: impl Iterator<Item = Option<NeedsYou>>) -> Option<NeedsYou> {
    waits.flatten().max_by_key(|wait| urgency(*wait))
}

/// Approval outranks a question, which outranks an unseen finished turn (`SessionRow::needs_you`).
pub(super) fn urgency(wait: NeedsYou) -> u8 {
    match wait {
        NeedsYou::Approval => 3,
        NeedsYou::Question => 2,
        NeedsYou::Attention => 1,
    }
}
