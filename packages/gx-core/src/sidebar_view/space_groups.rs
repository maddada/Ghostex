//! Every Space at once, for a list that draws each one as a group of its own (Bots mode,
//! apps/desktop/src/app/gx_air/). The Spaces, their order and what is in each are the Spaces row's
//! (`home_space::row_spaces`), with every computer's in the one list, whether or not the sidebar
//! has a tab per computer.

use std::collections::BTreeMap;

use ghostex_gx_protocol::SidebarSpacesState;

use super::collections::CollectionsState;
use super::home_space::row_spaces;
use super::inputs::SidebarInputs;
use super::machine_spaces::spaces_enabled_on;
use super::spaces::{space_claims_project, SpacesState};
use crate::flow_lanes::FlowSpaceRef;
use crate::keys::MachineId;
use crate::presentation_store::PresentationStore;

/// Where a project is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpacePlace {
    /// By the Space's id in [`SpaceGroups::spaces`].
    Space(String),
    /// In no Space.
    Other,
    /// In a hidden Space, or in one of another workspace: the sidebar doesn't list it here either.
    LeftOut,
}

/// One computer's own files, which name its own projects.
struct Filed {
    spaces: SpacesState,
    collection_of: BTreeMap<String, String>,
}

pub struct SpaceGroups {
    row: SpacesState,
    show_hidden: bool,
    filed: BTreeMap<MachineId, Filed>,
}

impl SpaceGroups {
    /// `None` while Spaces are off, or before this computer's have arrived.
    pub fn read(store: &PresentationStore, list_inputs: &SidebarInputs) -> Option<Self> {
        if !spaces_enabled_on(store, list_inputs, &MachineId::Local) {
            return None;
        }
        let mut inputs = list_inputs.clone();
        inputs.host.merge_machines = true;
        let row = row_spaces(store, &inputs, &MachineId::Local)?;
        let machines = super::merged::machines_in_list(store, &inputs);
        let filed = machines
            .into_iter()
            .filter_map(|machine| {
                let side = store.machine(&machine)?.side_state();
                let spaces: &SidebarSpacesState = side.spaces.as_ref()?;
                let collections = side.project_collections.as_ref();
                let collection_of = collections
                    .map(CollectionsState::from_wire)
                    .into_iter()
                    .flat_map(|all| all.collections)
                    .flat_map(|collection| {
                        let id = collection.collection_id;
                        let projects = collection.project_ids.into_iter();
                        projects.map(move |project| (project, id.clone()))
                    })
                    .collect();
                let spaces = SpacesState::from_wire(spaces);
                Some((
                    machine,
                    Filed {
                        spaces,
                        collection_of,
                    },
                ))
            })
            .collect();
        Some(Self {
            row,
            show_hidden: inputs.ui.show_hidden,
            filed,
        })
    }

    /// The Spaces that show, by id and name, in the row's order.
    pub fn spaces(&self) -> impl Iterator<Item = (&str, &str)> {
        self.row
            .ordered()
            .into_iter()
            .filter(|space| space.shown(self.show_hidden))
            .map(|space| (space.space_id.as_str(), space.name.as_str()))
    }

    /// `parent` is the project a worktree is of, whose Space it follows.
    pub fn place(&self, machine: &MachineId, project: &str, parent: Option<&str>) -> SpacePlace {
        let Some(filed) = self.filed.get(machine) else {
            return SpacePlace::Other;
        };
        let collection = parent
            .and_then(|parent| filed.collection_of.get(parent))
            .or_else(|| filed.collection_of.get(project))
            .map(String::as_str);
        let mut spaces = filed.spaces.ordered().into_iter();
        let Some(own) =
            spaces.find(|space| space_claims_project(space, project, collection, parent))
        else {
            return SpacePlace::Other;
        };
        // Each computer has its own copy of a Space, and until two have synced its own id for it.
        let wanted = FlowSpaceRef {
            id: own.space_id.clone(),
            name: own.name.clone(),
        };
        let Some(space_id) = self.row.id_of(&wanted) else {
            // Another workspace's Space keeps another computer's project out of the list
            // (CDXC:Workspaces 2026-11-21 in merged.rs); this computer's projects are filtered
            // one by one before they get here.
            return match machine.is_local() {
                true => SpacePlace::Other,
                false => SpacePlace::LeftOut,
            };
        };
        if self.row.is_at_home(&space_id) {
            return SpacePlace::Other;
        }
        let space = self.row.spaces.get(&space_id);
        match space.is_some_and(|space| space.shown(self.show_hidden)) {
            true => SpacePlace::Space(space_id),
            false => SpacePlace::LeftOut,
        }
    }
}
