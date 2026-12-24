//! A machine's Spaces as the Unified sidebar's filter offers them, and the Space its list is scoped
//! to while Spaces is on.

use crate::keys::MachineId;
use crate::presentation_store::PresentationStore;
use crate::sidebar_view::machine_spaces::spaces_enabled_on;
use crate::sidebar_view::spaces::resolve_selected_space;
use crate::sidebar_view::{
    window_spaces, SidebarInputs, SidebarMode, SpacesState, LOCAL_MACHINE_ID, OTHER_SPACE_ID,
};

/// `machine`'s Spaces as this window sees them, or `None` when that machine has Spaces off.
/// `list_inputs` are the Project sidebar's own inputs, which carry this computer's Spaces switch.
/// In the one list (`sidebar_view/merged.rs`) the Spaces are shared, so this computer's switch
/// turns them on or off for every machine.
pub fn unified_machine_spaces(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
    machine: &MachineId,
) -> Option<SpacesState> {
    let switch_of = match list_inputs.host.merge_machines {
        true => &MachineId::Local,
        false => machine,
    };
    if !spaces_enabled_on(store, list_inputs, switch_of) {
        return None;
    }
    window_spaces(store, list_inputs, machine).map(|spaces| SpacesState::from_wire(&spaces))
}

/// The Space the Unified list is scoped to: the one the Project sidebar's Space row has selected,
/// on the machine that row belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnifiedSpaceScope {
    pub machine: MachineId,
    /// A Space id, or [`OTHER_SPACE_ID`].
    pub space_id: String,
    /// The Space's name, for the empty list's sentence.
    pub label: String,
    /// The one list's shared Spaces (`sidebar_view/merged.rs`): every machine's cards are scoped,
    /// each by its own copy of the Space.
    pub every_machine: bool,
    /// The Space's tile shows its first project's icon, so its cards draw no project icons beside
    /// their project's name (CDXC:Spaces 2026-12-22 in gx-protocol space_icon.rs).
    pub hide_project_icons: bool,
}

impl UnifiedSpaceScope {
    /// The Active projects tile is selected: every machine's active projects, whatever their Space
    /// (`sidebar_view/active_projects.rs`).
    pub fn is_active_projects(&self) -> bool {
        self.space_id == crate::sidebar_view::ACTIVE_SPACE_ID
    }

    /// Whether this machine's cards draw no project icons: the Space scopes them and says so.
    pub fn hides_project_icons_of(&self, machine: &MachineId) -> bool {
        self.hide_project_icons && (self.every_machine || self.machine == *machine)
    }
}

/// The Space the Project sidebar's Space row has selected, or `None` when the machine that row
/// belongs to (the Project sidebar's selected machine) has Spaces off, or while the Project sidebar
/// is left in Bots mode, where that row selects no Space.
///
/// CDXC:Spaces 2026-11-05 DECISION:
/// User: "please implement spaces for the unified sidebar so when that extension is enabled it applies for unified sidebar also not just projecst sidebar". The Unified sidebar draws the Project sidebar's own Space row under its header, so it is one selection read and written in one place: a switch in either sidebar is the same active Space in the other. The scope is that row's machine and Space, resolved exactly as the Project sidebar resolves it (a stored Space that is gone falls back to the first, then Other), so both sidebars always agree on which Space is active.
pub fn unified_space_scope(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
) -> Option<UnifiedSpaceScope> {
    if list_inputs.settings.bots_enabled
        && list_inputs.ui.collapse.sidebar_mode == SidebarMode::Bots
    {
        return None;
    }
    picked_space_scope(store, list_inputs)
}

/// The same whatever list the sidebar shows. Ghostex Flow's lanes are in the window beside the bots
/// too, so they stay those of the Space the user picked.
pub(crate) fn picked_space_scope(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
) -> Option<UnifiedSpaceScope> {
    let machine = match list_inputs.ui.selected_machine_id.as_str() {
        LOCAL_MACHINE_ID => MachineId::Local,
        remote => MachineId::Remote(remote.to_string()),
    };
    let every_machine = list_inputs.host.merge_machines && machine.is_local();
    let spaces = space_row_spaces(store, list_inputs, &machine)?;
    let selection = resolve_selected_space(
        &spaces,
        list_inputs
            .ui
            .collapse
            .selected_space_by_section
            .get(&list_inputs.ui.section_key())
            .map(String::as_str),
        list_inputs.settings.active_projects,
        list_inputs.ui.show_hidden,
    );
    let space_id = selection.space_id().to_string();
    let label = if selection.is_active_projects() {
        crate::sidebar_view::ACTIVE_SPACE_LABEL.to_string()
    } else if selection.is_home() {
        crate::sidebar_view::HOME_SPACE_LABEL.to_string()
    } else {
        spaces
            .spaces
            .get(&space_id)
            .filter(|_| space_id != OTHER_SPACE_ID)
            .map_or_else(|| "Other".to_string(), |space| space.name.clone())
    };
    let hide_project_icons = !selection.is_active_projects()
        && spaces
            .spaces
            .get(&space_id)
            .is_some_and(|space| space.icon_choice().first_project);
    Some(UnifiedSpaceScope {
        hide_project_icons,
        machine,
        space_id,
        label,
        every_machine,
    })
}

/// The Spaces the Space row of `machine` draws; the row of the one list draws every machine's
/// together. `None` when `machine` has Spaces off.
pub(crate) fn space_row_spaces(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
    machine: &MachineId,
) -> Option<SpacesState> {
    if !crate::sidebar_view::machine_spaces::spaces_enabled_on(store, list_inputs, machine) {
        return None;
    }
    crate::sidebar_view::home_space::row_spaces(store, list_inputs, machine)
}
