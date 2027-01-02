//! The sidebar's own state, the intents that move it, and which values a write still owes storage.
//!
//! CDXC:Sidebar 2026-09-20 WHY:
//! Two things live here that a reader would expect to find with the list: the selection, which is
//! not persisted and so is not part of what storage holds, and the memory of which projects were
//! expanded before a Collapse All, which is per machine and per collection and would otherwise be
//! reconstructed from a list that has already moved. Everything here is applied synchronously and
//! owes its write afterwards; nothing waits on the host.

use std::collections::BTreeMap;

use super::intents::{MachinePick, SidebarUiIntent, SidebarUiOutcome, ToggleAllProjectsInput};
use crate::sidebar_view::{SidebarMode, SidebarUiState};

/// Which persisted values a change made stale. The host writes each one at most once per burst.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SidebarPersistSet {
    pub collapse: bool,
    pub machine_tab: bool,
    pub hidden_items: bool,
}

impl SidebarPersistSet {
    fn collapse() -> Self {
        Self {
            collapse: true,
            ..Self::default()
        }
    }

    fn machine_tab() -> Self {
        Self {
            machine_tab: true,
            ..Self::default()
        }
    }

    fn hidden_items() -> Self {
        Self {
            hidden_items: true,
            ..Self::default()
        }
    }

    pub fn is_empty(self) -> bool {
        !self.collapse && !self.machine_tab && !self.hidden_items
    }

    pub fn merge(&mut self, other: Self) {
        self.collapse |= other.collapse;
        self.machine_tab |= other.machine_tab;
        self.hidden_items |= other.hidden_items;
    }
}

/// The sidebar's own state and the writes it still owes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarUiStore {
    state: SidebarUiState,
    /// Per machine, the projects that were expanded when Collapse All ran, so Expand All puts
    /// exactly those back rather than every project the machine has.
    previous_expanded_groups: BTreeMap<String, Vec<String>>,
    pending: SidebarPersistSet,
}

impl SidebarUiStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> &SidebarUiState {
        &self.state
    }

    /// Seeds the state from client storage at startup. Owes no write: this is what storage holds.
    pub fn restore(&mut self, state: SidebarUiState) {
        self.state = state;
    }

    /// Drops rows the list no longer draws from the multi-selection, the way the projection prunes
    /// `selectedSessionIds` against the sessions it holds before it builds. Returns whether the
    /// selection moved. Never persisted: a selection does not survive a restart.
    pub fn retain_selected_sessions(&mut self, mut keep: impl FnMut(&str) -> bool) -> bool {
        let before = self.state.selected_session_ids.len();
        self.state
            .selected_session_ids
            .retain(|session_id| keep(session_id));
        before != self.state.selected_session_ids.len()
    }

    /// Drops ticked tag filters the Sort & Filter menu no longer offers, which is what the
    /// projection did on every build. Returns whether the list moved. Never persisted.
    pub fn retain_tag_filters(&mut self, offered: &[String]) -> bool {
        let before = self.state.selected_tag_filters.len();
        self.state
            .selected_tag_filters
            .retain(|tag| offered.iter().any(|offered| offered == tag));
        before != self.state.selected_tag_filters.len()
    }

    /// Forgets a shrunk machine notice once its machine connected, moved to any other state than
    /// the one shrunk (another failure, plain `disconnected`), or left the tabs, so the next
    /// failure opens the full card. A connect attempt in between keeps it, so a retry that fails the same way stays
    /// a pill. Returns whether anything was forgotten. Never persisted.
    pub fn retain_machine_notice_collapses(
        &mut self,
        machines: &[crate::sidebar_view::MachineTabInput],
    ) -> bool {
        let notices = &mut self.state.collapsed_machine_notices;
        let before = notices.len();
        notices.retain(|machine_id, state| {
            machines.iter().any(|machine| {
                machine.machine_id == *machine_id
                    && (machine.state == *state
                        || crate::sidebar_view::machine_state_is_busy(&machine.state)
                        // A shrunk "This is the computer you're on" card stays shrunk while it still is.
                        || (machine.this_computer
                            && machine.is_connected()
                            && state == crate::sidebar_view::THIS_COMPUTER_NOTICE_STATE))
            })
        });
        before != notices.len()
    }

    /// Hides each of `group_ids` the first time it is seen, as the user's own Hide would, and
    /// remembers it so a project the user shows again stays shown. Returns whether anything moved;
    /// the hidden items are then owed a write.
    ///
    /// CDXC:Autopilot 2026-11-18 DECISION:
    /// Q87, "A. Hidden, opened from Autopilot": Autopilot's project starts hidden like a project the user hid, and Show hidden still lists it. A project's hidden state is each sidebar's own (`ghostex.sidebar.hidden-items.v1`), so gxserver marks the project (`autopilotSupervisorProject`) and each sidebar hides it here once; `autoHiddenGroupIds` tells "never hidden yet" apart from "the user unhid it", so an unhide is respected and nothing re-hides it on the next start.
    pub fn hide_once(&mut self, group_ids: &[String]) -> bool {
        let items = &mut self.state.hidden_items;
        let mut moved = false;
        for group_id in group_ids {
            if items
                .auto_hidden_group_ids
                .iter()
                .any(|seen| seen == group_id)
            {
                continue;
            }
            items.auto_hidden_group_ids.push(group_id.clone());
            if !items.group_ids.iter().any(|hidden| hidden == group_id) {
                items.group_ids.push(group_id.clone());
            }
            moved = true;
        }
        if moved {
            self.pending.merge(SidebarPersistSet::hidden_items());
        }
        moved
    }

    /// The machine tab the sidebar draws.
    pub fn selected_machine_id(&self) -> &str {
        &self.state.selected_machine_id
    }

    /// Everything the host still has to write, taken once so a burst writes each value once.
    pub fn take_pending(&mut self) -> SidebarPersistSet {
        std::mem::take(&mut self.pending)
    }

    /// Whether a write is still owed, without taking it.
    pub fn pending(&self) -> SidebarPersistSet {
        self.pending
    }

    /// Owes these writes again. A host calls this when a write it had taken did not reach storage,
    /// so the next one carries the change rather than dropping it.
    pub fn mark_pending(&mut self, owed: SidebarPersistSet) {
        self.pending.merge(owed);
    }

    /// Applies one intent. The state moves at once; the write is owed afterwards.
    pub fn apply(&mut self, intent: SidebarUiIntent) -> SidebarUiOutcome {
        let outcome = self.apply_inner(intent);
        if outcome.changed {
            self.pending.merge(outcome.persist);
        }
        outcome
    }

    fn apply_inner(&mut self, intent: SidebarUiIntent) -> SidebarUiOutcome {
        match intent {
            SidebarUiIntent::ToggleGroupCollapsed { group_id } => {
                toggle(&mut self.state.collapse.collapsed_groups, group_id);
                changed(SidebarPersistSet::collapse())
            }
            SidebarUiIntent::ToggleHoverActions { storage_id } => {
                toggle(&mut self.state.collapse.expanded_hover_actions, storage_id);
                changed(SidebarPersistSet::collapse())
            }
            SidebarUiIntent::ToggleProjectFolders { storage_id } => {
                toggle(
                    &mut self.state.collapse.expanded_project_folders,
                    storage_id,
                );
                changed(SidebarPersistSet::collapse())
            }
            SidebarUiIntent::ToggleSection {
                storage_id,
                section,
            } => {
                let sections = self
                    .state
                    .collapse
                    .section_collapse
                    .entry(storage_id)
                    .or_default();
                let collapsed = sections.get(section);
                sections.set(section, !collapsed);
                changed(SidebarPersistSet::collapse())
            }
            SidebarUiIntent::ToggleCollectionCollapsed { storage_id } => {
                toggle(&mut self.state.collapse.collapsed_collections, storage_id);
                changed(SidebarPersistSet::collapse())
            }
            SidebarUiIntent::ToggleCoordinatorCollapsed { sidebar_session_id } => {
                // Folded and unfolded, it lists the first ten again (CDXC:Coordinators 2026-12-31 in
                // sidebar_view/worker_order.rs).
                let listed_all = self
                    .state
                    .collapse
                    .expanded_coordinator_older_threads
                    .remove(&sidebar_session_id);
                toggle(
                    &mut self.state.collapse.expanded_coordinators,
                    sidebar_session_id,
                );
                // The fold is never stored: coordinators start folded on every launch.
                outcome(
                    true,
                    match listed_all {
                        true => SidebarPersistSet::collapse(),
                        false => SidebarPersistSet::default(),
                    },
                )
            }
            SidebarUiIntent::ToggleCoordinatorOlderThreads { sidebar_session_id } => {
                toggle(
                    &mut self.state.collapse.expanded_coordinator_older_threads,
                    sidebar_session_id,
                );
                changed(SidebarPersistSet::collapse())
            }
            SidebarUiIntent::ToggleMachineFold { key } => {
                toggle(&mut self.state.collapse.expanded_machine_folds, key);
                // Never stored: per-computer folds start folded on every launch.
                outcome(true, SidebarPersistSet::default())
            }
            SidebarUiIntent::PickMachines { group_id, pick } => {
                let collapse = &mut self.state.collapse;
                let hidden = match group_id {
                    Some(_) => &mut collapse.hidden_project_machines,
                    None => &mut collapse.hidden_machines,
                };
                let before = hidden.clone();
                let key = |machine_id: &str| match &group_id {
                    Some(group_id) => {
                        crate::sidebar_view::project_machine_key(group_id, machine_id)
                    }
                    None => machine_id.to_string(),
                };
                let mut set = |machine_id: &str, hide: bool| match hide {
                    true => _ = hidden.insert(key(machine_id)),
                    false => _ = hidden.remove(&key(machine_id)),
                };
                match pick {
                    MachinePick::Toggle(id) => set(&id, !before.contains(&key(&id))),
                    MachinePick::Show(id) => set(&id, false),
                    MachinePick::Only {
                        machine_id,
                        machines,
                    } => (machines.iter()).for_each(|id| set(id, *id != machine_id)),
                    MachinePick::All(machines) => machines.iter().for_each(|id| set(id, false)),
                    MachinePick::None(machines) => machines.iter().for_each(|id| set(id, true)),
                    MachinePick::Invert(machines) => {
                        (machines.iter()).for_each(|id| set(id, !before.contains(&key(id))))
                    }
                }
                outcome(before != *hidden, SidebarPersistSet::collapse())
            }
            SidebarUiIntent::SelectSpace { space_id } => {
                let section_key = self.state.section_key();
                // A Space shows projects, so picking one from Bots mode goes back to Projects.
                let left_bots = self.set_sidebar_mode(SidebarMode::Projects);
                let mut selected = self.set_section_space(section_key, space_id);
                selected.changed |= left_bots;
                selected
            }
            SidebarUiIntent::SetSidebarMode { mode } => {
                outcome(self.set_sidebar_mode(mode), SidebarPersistSet::collapse())
            }
            SidebarUiIntent::DockExtension { extension_id } => {
                let before = self.state.collapse.extension_dock.clone();
                let mut left_mode = false;
                if self.state.collapse.sidebar_mode.extension_id() == Some(extension_id.as_str()) {
                    left_mode = self.set_sidebar_mode(SidebarMode::Projects);
                }
                let dock = &mut self.state.collapse.extension_dock;
                if !dock.contains(&extension_id) {
                    dock.docked.push(extension_id.clone());
                }
                dock.active = Some(extension_id);
                dock.folded = false;
                let moved = left_mode || before != self.state.collapse.extension_dock;
                outcome(moved, SidebarPersistSet::collapse())
            }
            SidebarUiIntent::UndockExtension { extension_id } => {
                let dock = &mut self.state.collapse.extension_dock;
                let moved = remove_entry(&mut dock.docked, &extension_id);
                if dock.active.as_deref() == Some(extension_id.as_str()) {
                    dock.active = dock.docked.first().cloned();
                }
                if dock.docked.is_empty() {
                    *dock = Default::default();
                }
                outcome(moved, SidebarPersistSet::collapse())
            }
            SidebarUiIntent::SelectDockedExtension { extension_id } => {
                let dock = &mut self.state.collapse.extension_dock;
                if !dock.contains(&extension_id) {
                    return outcome(false, SidebarPersistSet::collapse());
                }
                let moved = dock.active.as_deref() != Some(extension_id.as_str()) || dock.folded;
                dock.active = Some(extension_id);
                dock.folded = false;
                outcome(moved, SidebarPersistSet::collapse())
            }
            SidebarUiIntent::SetExtensionDockFolded { folded } => {
                let dock = &mut self.state.collapse.extension_dock;
                let moved = dock.folded != folded;
                dock.folded = folded;
                outcome(moved, SidebarPersistSet::collapse())
            }
            SidebarUiIntent::SetExtensionDockHeight { height } => {
                // Kept within what the stored state reads back, so a relaunch keeps it.
                let range = super::persist::EXTENSION_DOCK_HEIGHT_RANGE;
                let height = height.clamp(*range.start(), *range.end());
                let dock = &mut self.state.collapse.extension_dock;
                let moved = dock.height != Some(height) || dock.folded;
                dock.height = Some(height);
                dock.folded = false;
                outcome(moved, SidebarPersistSet::collapse())
            }
            SidebarUiIntent::SetSectionSpace {
                section_key,
                space_id,
            } => self.set_section_space(section_key, space_id),
            SidebarUiIntent::SelectMachine { machine_id } => {
                let moved = self.state.selected_machine_id != machine_id;
                self.state.selected_machine_id = machine_id;
                outcome(moved, SidebarPersistSet::machine_tab())
            }
            SidebarUiIntent::SetMachineNoticeCollapsed { machine_id, state } => {
                let notices = &mut self.state.collapsed_machine_notices;
                let moved = match state {
                    Some(state) => notices.insert(machine_id, state.clone()) != Some(state),
                    None => notices.remove(&machine_id).is_some(),
                };
                outcome(moved, SidebarPersistSet::default())
            }
            SidebarUiIntent::ToggleTagFilter { tag } => {
                match self
                    .state
                    .selected_tag_filters
                    .iter()
                    .position(|held| *held == tag)
                {
                    Some(index) => {
                        self.state.selected_tag_filters.remove(index);
                    }
                    // The order the user ticked them in; the filter itself is a set, but the menu
                    // and the projection both keep the list as it was built.
                    None => self.state.selected_tag_filters.push(tag),
                }
                changed(SidebarPersistSet::default())
            }
            SidebarUiIntent::ToggleShowHidden => {
                self.state.show_hidden = !self.state.show_hidden;
                // Turned off, it hides everything the user hid.
                self.state.hidden_items.shown_again.clear();
                changed(SidebarPersistSet::default())
            }
            SidebarUiIntent::ShowHiddenItem { id } => {
                let moved = insert_unique(&mut self.state.hidden_items.shown_again, id);
                outcome(moved, SidebarPersistSet::default())
            }
            SidebarUiIntent::ToggleShowAllProjects => {
                self.state.show_all_projects = !self.state.show_all_projects;
                changed(SidebarPersistSet::default())
            }
            SidebarUiIntent::HideGroup { group_id } => {
                let items = &mut self.state.hidden_items;
                let again = remove_entry(&mut items.shown_again, &group_id);
                let moved = insert_unique(&mut items.group_ids, group_id) || again;
                outcome(moved, SidebarPersistSet::hidden_items())
            }
            SidebarUiIntent::UnhideGroup { group_id } => {
                let moved = remove_entry(&mut self.state.hidden_items.group_ids, &group_id);
                outcome(moved, SidebarPersistSet::hidden_items())
            }
            SidebarUiIntent::HideCollection { storage_id } => {
                let items = &mut self.state.hidden_items;
                let again = remove_entry(&mut items.shown_again, &storage_id);
                let moved = insert_unique(&mut items.collection_keys, storage_id) || again;
                outcome(moved, SidebarPersistSet::hidden_items())
            }
            SidebarUiIntent::UnhideCollection { storage_id } => {
                let moved = remove_entry(&mut self.state.hidden_items.collection_keys, &storage_id);
                outcome(moved, SidebarPersistSet::hidden_items())
            }
            SidebarUiIntent::SetSelectedSessions { session_ids } => {
                let moved = self.state.selected_session_ids != session_ids;
                self.state.selected_session_ids = session_ids;
                outcome(moved, SidebarPersistSet::default())
            }
            SidebarUiIntent::ToggleAllProjects(input) => self.toggle_all_projects(input),
            SidebarUiIntent::RememberSpaceSession {
                section_key,
                space_id,
                sidebar_session_id,
            } => self.remember_space_session(section_key, space_id, sidebar_session_id),
            SidebarUiIntent::ForgetSectionSpace { section_key } => {
                let moved = self
                    .state
                    .collapse
                    .selected_space_by_section
                    .remove(&section_key)
                    .is_some();
                outcome(moved, SidebarPersistSet::collapse())
            }
            SidebarUiIntent::ExpandProjectForSlotJump { group_id } => {
                // DELETE, not toggle: `runNativeProjectSlotHotkey` removes the key, so a jump to a
                // project that is already expanded leaves it expanded.
                let moved = self.state.collapse.collapsed_groups.remove(&group_id);
                outcome(moved, SidebarPersistSet::collapse())
            }
        }
    }

    /// One section's chosen Space. `SelectSpace` is this against the section the tab is on and
    /// `SetSectionSpace` against a named one; they are one function because the follow and the
    /// renderer's command must not be able to disagree about what writing a Space means.
    fn set_section_space(&mut self, section_key: String, space_id: String) -> SidebarUiOutcome {
        let collapse = &mut self.state.collapse;
        let previous = collapse
            .selected_space_by_section
            .insert(section_key.clone(), space_id.clone());
        if previous.as_deref() != Some(space_id.as_str()) {
            let recent = collapse
                .recent_spaces_by_section
                .entry(section_key)
                .or_default();
            // The one left counts too, so the first switch after an update keeps it in the row.
            for id in previous.iter().chain([&space_id]) {
                recent.retain(|held| held != id);
                recent.insert(0, id.clone());
            }
            recent.truncate(crate::sidebar_view::MAX_RECENT_SPACE_IDS);
        }
        outcome(
            previous.as_deref() != Some(space_id.as_str()),
            SidebarPersistSet::collapse(),
        )
    }

    /// Returns whether the mode moved.
    fn set_sidebar_mode(&mut self, mode: SidebarMode) -> bool {
        let moved = self.state.collapse.sidebar_mode != mode;
        self.state.collapse.sidebar_mode = mode;
        moved
    }

    /// `rememberSidebarSpaceSession`: the row to the front of that Space's list, capped, with the
    /// list left exactly as it is when the row is already first.
    ///
    /// A section whose object ends up empty is not stored empty, because the reader drops an empty
    /// one and the two sides must agree on the object that is written.
    fn remember_space_session(
        &mut self,
        section_key: String,
        space_id: String,
        sidebar_session_id: String,
    ) -> SidebarUiOutcome {
        let by_space = self
            .state
            .collapse
            .recent_sessions_by_space
            .entry(section_key)
            .or_default();
        let current = by_space.entry(space_id).or_default();
        if current.first().map(String::as_str) == Some(sidebar_session_id.as_str()) {
            return outcome(false, SidebarPersistSet::collapse());
        }
        current.retain(|held| *held != sidebar_session_id);
        current.insert(0, sidebar_session_id);
        current.truncate(crate::sidebar_view::MAX_RECENT_SPACE_SESSION_IDS);
        changed(SidebarPersistSet::collapse())
    }

    /// `toggleProjects`: collapse every drawn project when any is expanded, else put back the ones
    /// that were expanded last time, falling back to every drawn project.
    fn toggle_all_projects(&mut self, input: ToggleAllProjectsInput) -> SidebarUiOutcome {
        let moved = crate::fold_all::toggle_fold_all(
            &mut self.state.collapse.collapsed_groups,
            input.group_ids,
            self.previous_expanded_groups
                .entry(input.machine_id)
                .or_default(),
        );
        outcome(moved, SidebarPersistSet::collapse())
    }
}

fn toggle(set: &mut std::collections::BTreeSet<String>, key: String) {
    if !set.remove(&key) {
        set.insert(key);
    }
}

fn insert_unique(list: &mut Vec<String>, value: String) -> bool {
    if list.contains(&value) {
        return false;
    }
    list.push(value);
    true
}

fn remove_entry(list: &mut Vec<String>, value: &str) -> bool {
    let before = list.len();
    list.retain(|held| held != value);
    before != list.len()
}

fn changed(persist: SidebarPersistSet) -> SidebarUiOutcome {
    SidebarUiOutcome {
        changed: true,
        persist,
    }
}

fn outcome(changed: bool, persist: SidebarPersistSet) -> SidebarUiOutcome {
    SidebarUiOutcome { changed, persist }
}
