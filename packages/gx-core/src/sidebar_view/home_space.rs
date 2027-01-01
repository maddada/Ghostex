//! Home: the first Space of the row, which is always there and holds what is in no project.
//!
//! CDXC:Spaces 2026-12-24 DECISION:
//! User, of the page that showed Home first in the Spaces row with Ghostex AI and the chats without a project in it: Home in both layouts (Q57, "in both"). It can't be removed, hidden or moved, it takes no projects, and its rows are the same in Ghostex Classic and Ghostex Flow, except for Flow's own row, which only Flow has. Supersedes "should remain top of the space that it's a part of" (2026-11-08), under which Ghostex AI and No project were members of a Space like any project. The files keep those memberships, which an older version still reads.
//!
//! CDXC:Spaces 2026-12-30 DECISION:
//! User: the bots "by default when created they should be placed in the home space". So Home also has every GBot no Space names (gbots.rs `bot_stands_at_home`), under the two that lead it. Those can be moved to a Space and back, which supersedes "it takes no projects" for bots.
//!
//! A Space that held nothing but those two would be an empty tile beside Home, so it is not drawn
//! while nothing else in it is open; Show Hidden shows it, and a project of it that is opened again
//! brings it back. Until then its parked projects count as Other's.
//!
//! SEE-ALSO: packages/gx-core/src/flow_lanes/sidebar.rs (Home in Ghostex Flow),
//! apps/desktop/src/app/native_sidebar/selectors.rs (its tile).

use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_protocol::presentation::PresentationProject;

use super::collections::CollectionsState;
use super::inputs::SidebarInputs;
use super::machines::drawn_project_ids;
use super::spaces::SpacesState;
use crate::keys::MachineId;
use crate::presentation_store::PresentationStore;

/// The reserved id of Home. A Space's own id is made by the Space editor, never typed.
pub const HOME_SPACE_ID: &str = "home";
pub const HOME_SPACE_LABEL: &str = "Home";
pub(crate) const HOME_SPACE_ICON: &str = "home";

pub(crate) fn stands_at_home(project: &PresentationProject) -> bool {
    project.is_home || project.is_help_home || project.is_no_project
}

/// The Spaces the row of `machine` draws beside Home and Other, with every computer's in the one
/// list. `None` when that computer has none to read.
pub(crate) fn row_spaces(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    machine: &MachineId,
) -> Option<SpacesState> {
    let spaces = super::workspaces::window_spaces(store, inputs, machine)?;
    let spaces = SpacesState::from_wire(&spaces);
    // The one list files every machine's projects by every machine's Spaces (`merged.rs`).
    let spaces = match inputs.host.merge_machines && machine.is_local() {
        true => super::merged::union_spaces_of(store, inputs, spaces),
        false => spaces,
    };
    Some(without_home_only(store, inputs, machine, spaces))
}

/// Leaves out the Spaces that have nothing Home doesn't show.
pub(crate) fn without_home_only(
    store: &PresentationStore,
    inputs: &SidebarInputs,
    machine: &MachineId,
    mut spaces: SpacesState,
) -> SpacesState {
    if inputs.ui.show_hidden {
        return spaces;
    }
    let machines = match inputs.host.merge_machines && machine.is_local() {
        true => super::merged::machines_in_list(store, inputs),
        false => vec![machine.clone()],
    };
    let mut at_home: BTreeSet<&str> = BTreeSet::new();
    let mut open: BTreeSet<&str> = BTreeSet::new();
    let mut collections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for machine in &machines {
        let Some(entry) = store.machine(machine) else {
            continue;
        };
        let drawn = drawn_project_ids(entry, inputs.host.parked_project_ids(machine));
        let drawn: BTreeSet<&str> = drawn.into_iter().collect();
        for project in entry.loaded().into_iter().flat_map(|all| all.projects()) {
            let id = project.project_id.as_str();
            if stands_at_home(project) {
                at_home.insert(id);
            } else if drawn.contains(id)
                && !project.autopilot_supervisor_project
                && (project.gbots_bot.is_some() || !project.gbots_project)
            {
                let worktree = project.worktree.as_ref();
                let parent = worktree.and_then(|worktree| worktree.get("parentProjectId"));
                open.insert(parent.and_then(|parent| parent.as_str()).unwrap_or(id));
            }
        }
        if let Some(wire) = &entry.side_state().project_collections {
            for collection in CollectionsState::from_wire(wire).collections {
                let projects = collections.entry(collection.collection_id).or_default();
                projects.extend(collection.project_ids);
            }
        }
    }
    let home_only: Vec<String> = spaces
        .spaces
        .values()
        .filter(|space| {
            let holds = |id: &String| at_home.contains(id.as_str());
            let is_open = |id: &String| open.contains(id.as_str());
            let mut grouped = space.member_collection_ids.iter();
            space.member_project_ids.iter().any(holds)
                && !space.member_project_ids.iter().any(is_open)
                && !grouped.any(|id| {
                    collections
                        .get(id)
                        .is_some_and(|all| all.iter().any(is_open))
                })
        })
        .map(|space| space.space_id.clone())
        .collect();
    spaces.order.retain(|known| !home_only.contains(known));
    spaces
}
