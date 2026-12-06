//! The sidebar view model: one cache that derives the list from the store, keeps it up to date
//! from a [`ChangeSummary`], and can rebuild it from scratch to the same result.
//!
//! CDXC:Sidebar 2026-09-20 WHY:
//! Every publish of the TypeScript projection re-derived every row of the machine (title, tooltip, tag lookup, sorting), which cost 30 to 40 ms on the service thread while agents were running. Here a row is derived once and kept behind an `Arc` until the store says that session changed, a group is rebuilt only when one of its own inputs moved, and an update with an empty change summary and unchanged inputs does no work at all. The from-scratch build exists so the two can be compared: anything the incremental path forgets to invalidate shows up as a difference.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::change::ChangeSummary;
use crate::core::Core;
use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::presentation_store::PresentationStore;

use super::assemble::{assemble, empty_state_deadline_ms, AssembleInput};
use super::collections::CollectionsState;
use super::groups::{
    build_group, FocusKey, GroupBuild, GroupKind, GroupPlan, ProjectContextInput, RowRef,
};
use super::inputs::{BrowserTabInput, SectionCollapse, SidebarInputs, LOCAL_MACHINE_ID};
use super::machines::machine_tab_summary;
use super::membership::{project_members, ProjectMembers};
use super::projects::ProjectMeta;
use super::rows::{browser_row, session_row, RowContext};
use super::spaces::SpacesState;
use super::tags::{tag_label, TagCatalog};
use super::threads::{coordinator_titles, tally_threads};
use super::view::{MachineSummary, RemoteMachineView, SidebarView, ThreadTally};

/// The inputs of one group, so a group that nothing touched is kept as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
struct GroupKey {
    /// The cache's number for every row of the group, in order. A rebuilt row gets a new number,
    /// so this says both "the same rows" and "the same values" without holding on to anything.
    rows: Vec<u64>,
    title: String,
    storage_id: String,
    /// Identity of the project facts; a changed project gives a new one.
    project: Option<usize>,
    /// The project tooltip writes paths under it as `~`.
    home_folder: Option<String>,
    is_active: bool,
    /// Focus only matters for the active group; every other group draws no focused row.
    focused_session_id: Option<String>,
    visible_session_ids: Vec<String>,
    active_project_matches: bool,
    selected_rows: Vec<usize>,
    tag_filters: Vec<String>,
    group_working_sessions: bool,
    collapsed: bool,
    hover_actions_expanded: bool,
    /// The group coordinator rows whose threads are folded (every one not unfolded this run), by position.
    collapsed_coordinators: Vec<usize>,
    /// The group's coordinator rows whose older threads the user listed, by position.
    coordinators_showing_older: Vec<usize>,
    /// The threads of the group's coordinators, which may sit in other groups, by position.
    coordinator_threads: Vec<(usize, ThreadTally)>,
    /// The titles of the coordinators the group's threads belong to, which may sit in other
    /// groups, by position (`thread_drawn_apart`).
    thread_coordinators: Vec<(usize, Option<String>)>,
    section_collapse: SectionCollapse,
    enable_parking: bool,
    sort_mode: super::inputs::SessionSortMode,
    /// Pinned order orders the Pinned section (`order_rows_for_display`), so a change re-sorts it.
    pinned_session_order: super::inputs::PinnedSessionOrder,
    /// Session order orders Working and Sessions, so a change re-sorts them.
    project_session_order: super::inputs::ProjectSessionOrder,
    /// The machine's stream dropped while its rows are held, which fades the whole group.
    is_stale: bool,
    /// The remote machine's name as the settings spell it; it rides in the group's Copy Details.
    machine_name: Option<String>,
    /// The machines a merged entry names, and the copy its actions go to (`merged.rs`).
    machine_names: Vec<super::view::MachineChip>,
    action_target: Option<(String, usize)>,
    /// Identity of the worktree projects the group lists (`worktree_fold.rs`).
    folded_worktrees: Vec<usize>,
}

struct CachedGroup {
    key: GroupKey,
    build: GroupBuild,
}

/// What one update actually did.
///
/// CDXC:Sidebar 2026-09-20 WHY:
/// An update that takes twenty milliseconds and one that takes twenty microseconds are the same
/// call with the same arguments from outside, and the difference is always which caches it had to
/// drop. Counts only, never a clock: this crate reads no clock, and the host times the call it
/// makes anyway. The flags are the three that invalidate everything at once, which is what a slow
/// update almost always is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SidebarUpdateWork {
    /// The whole cache was dropped: another machine, a machine that (un)loaded, or a reload.
    pub reset: bool,
    /// Every row was re-derived: the tag catalog or Debugging Mode moved.
    pub rows_all_dirty: bool,
    /// Every project fact was rebuilt.
    pub meta_dirty: bool,
    /// Rows derived from a session this time; the rest were kept.
    pub rows_built: usize,
    /// Rows derived from a browser tab this time.
    pub browser_rows_built: usize,
    /// Groups ordered, sectioned and summarised this time.
    pub groups_built: usize,
    /// Machines whose badge was counted off the store this time.
    pub machine_summaries_built: usize,
    /// What the update ended up holding, so a count is read against a size.
    pub group_count: usize,
    pub row_count: usize,
}

struct CacheState {
    machine: MachineId,
    inputs: SidebarInputs,
    focus: FocusKey,
    catalog: TagCatalog,
    /// This computer's catalog alone; see [`TagCatalog`].
    filter_catalog: TagCatalog,
    meta: Arc<ProjectMeta>,
    membership: BTreeMap<String, Arc<ProjectMembers>>,
    project_contexts: BTreeMap<String, Arc<ProjectContextInput>>,
    rows: BTreeMap<String, BTreeMap<String, RowRef>>,
    /// The rows of Cloud Box sessions merged into this computer's projects, by their key on the
    /// box machine (`cloud_boxes.rs`). Kept like `rows`; dropped whole when the registry moves.
    box_rows: BTreeMap<SessionKey, RowRef>,
    browser_rows: BTreeMap<String, (Vec<BrowserTabInput>, Vec<RowRef>)>,
    /// The next row number to mint; monotonic while the cache lives.
    next_row_id: u64,
    groups: BTreeMap<String, CachedGroup>,
    view: SidebarView,
    next_deadline_ms: Option<u64>,
    machine_loaded: bool,
    /// The badge counts of every machine tab, kept until that machine's rows move. The selected
    /// machine's come out of its built groups; the others are counted straight off the store.
    machine_summaries: BTreeMap<MachineId, MachineSummary>,
    work: SidebarUpdateWork,
    /// The other machines' projects of the one-list sidebar (`merged.rs`), while it merges.
    merge: Option<super::merged::MergeCache>,
    /// The rows a parent project lists for its worktrees, marked with their worktree
    /// (`worktree_fold.rs`).
    worktree_rows: super::worktree_fold::MarkedRows,
}

/// The sidebar list of one machine, kept up to date from the store.
#[derive(Default)]
pub struct SidebarViewModel {
    state: Option<CacheState>,
    /// Builds the groups and stops there: no machine tabs and no list (see [`Self::groups_only`]).
    groups_only: bool,
}

impl SidebarViewModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// A model for a reader of [`Self::built_groups`] alone (the menu bar indicators): every update
    /// builds the same groups the full model builds, and skips the machine tabs and the list
    /// (`view` stays empty).
    ///
    /// CDXC:StatusPet 2026-11-08 WHY:
    /// User: "ghostex app gets slower with time until it becomes super slow ... even pasting an image takes long". The menu bar indicators kept a full sidebar model per machine with every project shown, and on every session change it laid out the whole list (sections, collections, Spaces, chief rows, home headers, machine tabs) that nothing reads: in the samples taken while the user reproduced the slow paste it was most of the sidebar store's main-thread time, eight times the visible sidebar's own update. The groups the indicators count are built by the same steps; only the list after them is skipped.
    pub fn groups_only() -> Self {
        Self {
            state: None,
            groups_only: true,
        }
    }

    /// The list as it stands. Empty until the first [`Self::update`].
    pub fn view(&self) -> &SidebarView {
        static EMPTY: std::sync::OnceLock<SidebarView> = std::sync::OnceLock::new();
        match &self.state {
            Some(state) => &state.view,
            None => EMPTY.get_or_init(SidebarView::default),
        }
    }

    /// `resolveCloseProjectSuccessorSessionId`: the session Close Project focuses before it parks
    /// the project, or `None` when no candidate holds an awake row.
    ///
    /// The rows are read from the group's UNFILTERED, unsorted set, which is what the TypeScript's
    /// `sessionIdsByGroup` is: the drawn `GroupCore::sessions` is the display layout after the tag
    /// filter, and a successor chosen out of that would move with a filter the close has nothing to
    /// do with.
    pub fn close_project_successor_session_id(&self, closing_group_id: &str) -> Option<String> {
        self.close_projects_successor_session_id(closing_group_id, &[])
    }

    /// The same when `closing_too` are going with it (a repository's other checkouts), so the
    /// session it names is not in a project about to leave as well.
    pub fn close_projects_successor_session_id(
        &self,
        closing_group_id: &str,
        closing_too: &[String],
    ) -> Option<String> {
        let state = self.state.as_ref()?;
        super::close_successor::close_project_successor_candidates(&state.view, closing_group_id)
            .into_iter()
            .filter(|group_id| !closing_too.contains(group_id))
            .find_map(|group_id| {
                let build = state.groups.get(&group_id)?;
                super::close_successor::first_awake_successor_session_id(&build.build.store_rows)
                    .map(str::to_string)
            })
    }

    /// Every group this model built, drawn or not, in the order it planned them, with each one's
    /// rows before any filter: each project followed by its user-made groups. Quick Access lists the
    /// sessions of hidden and filtered groups too, which is what the old runtime's
    /// `sessionIdsByGroup` held.
    pub fn built_groups(&self) -> Vec<(&super::view::GroupCore, Vec<&super::view::SessionRow>)> {
        let Some(state) = &self.state else {
            return Vec::new();
        };
        let mut ids: Vec<String> = Vec::new();
        for project_id in state.meta.grouped_project_ids() {
            ids.push(
                ProjectKey {
                    machine: state.machine.clone(),
                    project_id: project_id.clone(),
                }
                .to_sidebar_group_id(),
            );
            if let Some(members) = state.membership.get(project_id) {
                ids.extend(
                    members
                        .subgroups
                        .iter()
                        .map(|subgroup| subgroup.sidebar_group_id.clone()),
                );
            }
        }
        ids.iter()
            .filter_map(|id| state.groups.get(id))
            .map(|cached| {
                (
                    cached.build.core.as_ref(),
                    cached
                        .build
                        .store_rows
                        .iter()
                        .map(|session| session.row.as_ref())
                        .collect(),
                )
            })
            .collect()
    }

    /// The built group with this id and the inputs it was built from, for a drop preview
    /// (drop_landing.rs).
    pub(super) fn cached_group(&self, group_id: &str) -> Option<(&GroupBuild, &SidebarInputs)> {
        let state = self.state.as_ref()?;
        Some((&state.groups.get(group_id)?.build, &state.inputs))
    }

    /// Every built group, for finding the row a cross-group drop carries.
    pub(super) fn cached_groups(&self) -> impl Iterator<Item = &GroupBuild> {
        self.state
            .iter()
            .flat_map(|state| state.groups.values().map(|cached| &cached.build))
    }

    /// The next host time at which a row moves on its own (a new session stops leading the list, a
    /// snooze ends). The host re-runs the update then; nothing else has to.
    pub fn next_deadline_ms(&self) -> Option<u64> {
        self.state.as_ref().and_then(|state| state.next_deadline_ms)
    }

    /// What the newest [`Self::update`] had to rebuild. An update that returned early because
    /// nothing moved leaves the previous answer standing, which is why the host only reads this
    /// for an update it timed.
    pub fn last_work(&self) -> SidebarUpdateWork {
        self.state
            .as_ref()
            .map(|state| state.work)
            .unwrap_or_default()
    }

    /// Builds the whole list without any cache. The incremental update must give the same result;
    /// the replay tool compares the two on every event.
    pub fn build_from_scratch(core: &Core, inputs: &SidebarInputs, now_ms: u64) -> SidebarView {
        let mut model = Self::new();
        model.update(core, inputs, &full_change_summary(), now_ms);
        model.view().clone()
    }

    /// Applies what changed. Returns whether the list itself moved.
    pub fn update(
        &mut self,
        core: &Core,
        inputs: &SidebarInputs,
        changes: &ChangeSummary,
        now_ms: u64,
    ) -> bool {
        let machine = machine_id(&inputs.ui.selected_machine_id);
        let merging = machine.is_local() && inputs.host.merge_machines;
        let focus = focus_key(core, &machine, merging);
        let store = core.presentation();
        let machine_loaded = store.loaded(&machine).is_some();

        let reset = match &self.state {
            None => true,
            Some(state) => {
                state.machine != machine
                    || state.machine_loaded != machine_loaded
                    || changes.machines_reloaded.contains(&machine)
            }
        };
        if !reset {
            let state = self.state.as_ref().expect("checked above");
            let time_passed = state
                .next_deadline_ms
                .is_some_and(|deadline| now_ms >= deadline);
            if changes.is_empty() && !time_passed && state.focus == focus && state.inputs == *inputs
            {
                return false;
            }
        }
        if reset {
            self.state = None;
        }

        let mut previous = self.state.take();
        // What a tag id RESOLVES to: every machine's catalog, this computer's first, which is
        // `getSessionTagCatalogs`. A row's label and its tag icon read this.
        let catalog = TagCatalog::merged(
            std::iter::once(MachineId::Local)
                .chain(
                    store
                        .machines()
                        .map(|(machine, _)| machine.clone())
                        .filter(|machine| !machine.is_local()),
                )
                .map(|machine| {
                    store
                        .machine(&machine)
                        .and_then(|entry| entry.side_state().custom_session_tags.as_ref())
                })
                .collect::<Vec<_>>(),
        );
        // Which tag FILTERS the sidebar offers, and which ticked ones survive a prune: this
        // computer's catalog alone, whichever machine tab is selected.
        let filter_catalog = TagCatalog::from_state(
            store
                .machine(&MachineId::Local)
                .and_then(|machine| machine.side_state().custom_session_tags.as_ref()),
        );
        let rows_all_dirty = previous.as_ref().is_none_or(|state| {
            state.catalog != catalog
                || state.filter_catalog != filter_catalog
                || state.inputs.settings.debugging_mode != inputs.settings.debugging_mode
                || state.inputs.settings.session_notes_enabled
                    != inputs.settings.session_notes_enabled
                || state.inputs.settings.session_tags_enabled
                    != inputs.settings.session_tags_enabled
        });
        let meta_dirty = previous.as_ref().is_none_or(|previous| {
            !changes.projects_changed.is_empty()
                || !changes.projects_removed.is_empty()
                || !changes.project_order_changed.is_empty()
                || changes.side_state.workspace_groups
                || previous.inputs.host.recent_project_ids != inputs.host.recent_project_ids
                || previous.inputs.host.remote_recent_project_ids
                    != inputs.host.remote_recent_project_ids
        });
        // The projection prunes the ticked filters to the ones the Sort & Filter menu still
        // offers before it reads them, so a filter whose tag was turned off in settings (or whose
        // custom tag the daemon dropped) filters nothing.
        let enabled_filters = inputs.settings.enabled_tag_filters(&filter_catalog);
        let effective_inputs: Cow<'_, SidebarInputs> =
            if inputs.ui.selected_tag_filters.iter().all(|tag| {
                enabled_filters.contains(tag) || tag == crate::cloud_boxes::CLOUD_BOX_FILTER
            }) {
                Cow::Borrowed(inputs)
            } else {
                let mut pruned = inputs.clone();
                pruned.ui.selected_tag_filters.retain(|tag| {
                    enabled_filters.contains(tag) || tag == crate::cloud_boxes::CLOUD_BOX_FILTER
                });
                Cow::Owned(pruned)
            };
        let effective = effective_inputs.as_ref();
        let side_chat_needs = super::rows::side_chat_needs(store, &machine);
        let row_context = RowContext {
            catalog: &catalog,
            debugging_mode: effective.settings.debugging_mode,
            always_show_state_tooltip: !machine.is_local(),
            session_notes: effective.settings.session_notes_enabled,
            session_tags: effective.settings.session_tags_enabled,
            side_chat_needs: &side_chat_needs,
        };

        // 1. Project facts.
        let meta = match (&previous, meta_dirty) {
            (Some(previous), false) => previous.meta.clone(),
            _ => Arc::new(match store.machine(&machine) {
                Some(entry) => super::projects::build_project_meta(
                    entry,
                    // The machine's OWN order document. `orderGpuiRemotePresentationGroups` reads
                    // `presentation.workspaceGroups.projectOrder` of the remote daemon, so reading
                    // this computer's here would order a remote machine's projects by a list of
                    // project ids that belong to another daemon.
                    entry
                        .side_state()
                        .workspace_groups
                        .as_ref()
                        .map(|groups| groups.project_order.as_slice())
                        .unwrap_or_default(),
                    inputs.host.parked_project_ids(&machine),
                ),
                None => ProjectMeta::default(),
            }),
        };

        // 2. Which sessions and projects moved.
        let mut dirty_projects: BTreeSet<&str> = BTreeSet::new();
        let mut dirty_rows: BTreeSet<(&str, &str)> = BTreeSet::new();
        for project in changes
            .session_order_changed
            .iter()
            .filter(|project| project.machine == machine)
        {
            dirty_projects.insert(project.project_id.as_str());
        }
        for session in changes
            .sessions_changed
            .iter()
            .chain(&changes.sessions_removed)
            .filter(|session| session.machine == machine)
        {
            dirty_projects.insert(session.project_id.as_str());
            dirty_rows.insert((session.project_id.as_str(), session.session_id.as_str()));
        }
        let timer_keys: BTreeSet<(String, String)> = match &previous {
            Some(previous) if !rows_all_dirty => changed_timer_keys(&previous.inputs, inputs)
                .iter()
                .filter_map(|key| parse_sidebar_session_key(key))
                .collect(),
            _ => BTreeSet::new(),
        };
        // Projects whose git numbers moved; their header and tooltip are rebuilt.
        let diff_stats_dirty: BTreeSet<String> = match &previous {
            Some(previous) => previous
                .inputs
                .host
                .project_diff_stats
                .keys()
                .chain(inputs.host.project_diff_stats.keys())
                .filter(|project_id| {
                    previous.inputs.host.project_diff_stats.get(*project_id)
                        != inputs.host.project_diff_stats.get(*project_id)
                })
                .cloned()
                .collect(),
            None => BTreeSet::new(),
        };
        for (project_id, session_id) in &timer_keys {
            dirty_rows.insert((project_id.as_str(), session_id.as_str()));
        }

        // Never restarts, not even when every row is dropped: the cached groups live on, and a
        // group is kept when its `rows` numbers match. Minting 1, 2, 3 again for re-derived rows
        // would hand a rebuilt group the number sequence of the one it replaces, and every group
        // whose membership did not move would keep serving its pre-catalog tag label and tooltip.
        let next_row_id = previous.as_ref().map_or(1, |previous| previous.next_row_id);
        // 3. The rows themselves: kept from the previous round unless the store or a host timer
        // touched them.
        // The rows are moved out of the previous round rather than copied: a machine with two
        // hundred sessions would otherwise clone every key on every update.
        let mut rows = match (&mut previous, rows_all_dirty) {
            (Some(previous), false) => std::mem::take(&mut previous.rows),
            _ => BTreeMap::new(),
        };
        for (project_id, session_id) in &dirty_rows {
            if let Some(sessions) = rows.get_mut(*project_id) {
                sessions.remove(*session_id);
            }
            // A side chat's questions and approvals show on its main session's row.
            let parent = store
                .machine(&machine)
                .and_then(|entry| entry.effective_session(project_id, session_id))
                .and_then(|session| session.side_chat_parent_session_id.clone());
            if let (Some(parent), Some(sessions)) = (parent, rows.get_mut(*project_id)) {
                sessions.remove(&parent);
            }
        }
        for project in changes
            .projects_removed
            .iter()
            .filter(|project| project.machine == machine)
        {
            rows.remove(&project.project_id);
        }
        // A draft's ☁ badge reads the box its first message started from the registry.
        if changes.cloud_boxes_changed {
            for sessions in rows.values_mut() {
                sessions.retain(|_, row| row.row.cloud_box.is_none());
            }
        }
        let mut box_rows = match (&mut previous, rows_all_dirty || changes.cloud_boxes_changed) {
            (Some(previous), false) => std::mem::take(&mut previous.box_rows),
            _ => BTreeMap::new(),
        };
        if changes
            .machines_reloaded
            .iter()
            .any(crate::cloud_boxes::is_cloud_box_machine)
        {
            box_rows.clear();
        }
        for session in changes
            .sessions_changed
            .iter()
            .chain(&changes.sessions_removed)
        {
            box_rows.remove(session);
        }

        // 4. Membership, per project.
        let membership_all_dirty = previous.is_none() || meta_dirty;
        let mut membership: BTreeMap<String, Arc<ProjectMembers>> = BTreeMap::new();
        for project_id in meta.grouped_project_ids() {
            let reuse = !membership_all_dirty && !dirty_projects.contains(project_id.as_str());
            let members = match (&previous, reuse) {
                (Some(previous), true) => previous.membership.get(project_id).cloned(),
                _ => None,
            };
            let members = members.unwrap_or_else(|| {
                Arc::new(match store.machine(&machine) {
                    Some(entry) => project_members(store, entry, &machine, project_id),
                    None => ProjectMembers::default(),
                })
            });
            membership.insert(project_id.clone(), members);
        }

        // 5. Group plans, with every row resolved.
        let mut state = CacheState {
            machine: machine.clone(),
            inputs: inputs.clone(),
            focus,
            catalog: catalog.clone(),
            filter_catalog,
            meta: meta.clone(),
            membership,
            project_contexts: BTreeMap::new(),
            rows,
            box_rows,
            browser_rows: BTreeMap::new(),
            next_row_id,
            groups: BTreeMap::new(),
            view: SidebarView::default(),
            next_deadline_ms: None,
            machine_loaded,
            machine_summaries: BTreeMap::new(),
            merge: None,
            worktree_rows: BTreeMap::new(),
            work: SidebarUpdateWork {
                reset,
                rows_all_dirty,
                meta_dirty,
                ..SidebarUpdateWork::default()
            },
        };
        // A machine whose rows are held while its stream is not live draws them faded rather than
        // dropping them, which is what `createRemoteSidebarGroups` does with its last-seen copy.
        // Never for this computer: the old projection has an unavailable placeholder group for it
        // and marks no group stale.
        //
        // CDXC:RemoteMachines 2026-09-20 WHY:
        // "Not live" rather than `Stale`, which is what this first tested. A client that cannot
        // reach its daemon walks a reconnect ladder, and every rung emits `Connecting` before the
        // failure emits `Lost`; the store maps only the second of those to `Stale`, so an
        // unreachable machine alternated faded and not faded once per rung, and each flip cost a
        // badge recount and a full install of the list.
        let is_stale = !machine.is_local()
            && store.machine(&machine).is_some_and(|entry| {
                entry.loaded().is_some() && entry.connection().phase != crate::ConnectionPhase::Live
            });
        let machine_name = machine
            .remote_id()
            .map(|machine_id| {
                effective
                    .host
                    .machine(machine_id)
                    .map(|tab| tab.label.clone())
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        let remote_context = |project_id: Option<&str>| -> Option<RemoteMachineView> {
            machine.remote_id().map(|machine_id| RemoteMachineView {
                machine_id: machine_id.to_string(),
                machine_name: machine_name.clone(),
                project_id: project_id.map(str::to_string),
            })
        };
        let mut plans: Vec<GroupPlan> = Vec::new();
        let window_workspace = super::workspaces::window_workspace(store, effective, &machine);
        let remote_workspace =
            super::workspaces::remote_window_workspace(store, effective, &machine);
        let loaded = store.loaded(&machine);
        for project_id in meta.grouped_project_ids() {
            // Bots belong to no workspace; every other project shows in its workspace's windows.
            if let Some(loaded) = loaded {
                let shown = match (&window_workspace, &remote_workspace) {
                    (Some(workspace), _) => workspace.shows_project(loaded, project_id),
                    (None, Some(workspace)) => workspace.shows_project(loaded, project_id),
                    (None, None) => true,
                };
                let is_autopilot = loaded
                    .project(project_id)
                    .is_some_and(|project| project.autopilot_supervisor_project);
                if !shown
                    && meta.bot_profile(project_id).is_none()
                    && !meta.is_gbot(project_id)
                    && !is_autopilot
                {
                    continue;
                }
            }
            let project_key = ProjectKey {
                machine: machine.clone(),
                project_id: project_id.clone(),
            };
            let members = state
                .membership
                .get(project_id)
                .cloned()
                .unwrap_or_default();
            // The app's browser tabs carry the MACHINE-SCOPED project id for a remote project and
            // the raw id for a local one, which is the same string. The desktop host stopped
            // feeding them on 2026-09-20, when browser tabs left the sidebar for the view panel's
            // tab strip; this path is still here for a caller that supplies its own tabs.
            let tab_project_id = project_key.to_workspace_project_id();
            let mut rows: Vec<RowRef> = browser_rows_for_project(
                &mut state,
                previous.as_ref().filter(|_| !rows_all_dirty),
                project_id,
                &tab_project_id,
                effective,
                &row_context,
            );
            for session_id in &members.session_ids {
                if let Some(row) = resolve_row(
                    &mut state,
                    store,
                    core.cloud_boxes(),
                    &machine,
                    project_id,
                    session_id,
                    effective,
                    &row_context,
                ) {
                    rows.push(row);
                }
            }
            // The project's Cloud Box sessions, after its own (Q1015 "in project with badge").
            if machine.is_local() {
                for key in
                    crate::cloud_boxes::box_session_keys(store, core.cloud_boxes(), project_id)
                {
                    if let Some(row) =
                        resolve_box_row(&mut state, core, &key, effective, &row_context)
                    {
                        rows.push(row);
                    }
                }
            }
            // The project's coordinators' threads on other computers, nested under them.
            let remote_threads =
                remote_thread_rows(&mut state, store, &rows, effective, &row_context);
            rows.extend(remote_threads);
            // A GBot's chats on other computers, after its own.
            if meta.is_gbot(project_id) {
                let chats = store
                    .project(&project_key)
                    .and_then(|project| project.gbots_bot.as_ref())
                    .map(|bot| bot.remote_chats.clone())
                    .unwrap_or_default();
                if !chats.is_empty() {
                    let chat_rows = gbot_remote_chat_rows(
                        &mut state,
                        store,
                        &machine,
                        &chats,
                        effective,
                        &row_context,
                    );
                    rows.extend(chat_rows);
                }
            }
            // A project's facts are kept until the project row, the overlays, or the host's git
            // numbers move.
            let project_dirty = meta_dirty
                || dirty_projects.contains(project_id.as_str())
                || diff_stats_dirty.contains(project_id);
            let project = match (&previous, project_dirty) {
                (Some(previous), false) => previous.project_contexts.get(project_id).cloned(),
                _ => None,
            }
            .or_else(|| {
                project_context(store, &machine, &meta, project_id, effective).map(Arc::new)
            });
            if let Some(project) = &project {
                state
                    .project_contexts
                    .insert(project_id.clone(), project.clone());
            }
            plans.push(GroupPlan {
                group_id: project_key.to_sidebar_group_id(),
                // `projectNativeSidebarGroup` keys a project group by
                // `projectContext.editor.projectId`, which is the workspace project id: the raw id
                // locally, `remote:<machine>:project:<id>` on a remote machine. The prefix below
                // is then applied on top of it, which is what the persisted collapse state holds.
                storage_id: storage_id(&machine, &tab_project_id),
                title: project
                    .as_ref()
                    .map(|project| project.title.clone())
                    .unwrap_or_default(),
                kind: GroupKind::Project,
                rows,
                project,
                remote_machine: remote_context(Some(project_id)),
                is_stale,
                machine_names: Vec::new(),
                action_target: None,
                folded_worktrees: Vec::new(),
            });
            for subgroup in &members.subgroups {
                let mut rows: Vec<RowRef> = Vec::new();
                for session_id in &subgroup.session_ids {
                    if let Some(row) = resolve_row(
                        &mut state,
                        store,
                        core.cloud_boxes(),
                        &machine,
                        project_id,
                        session_id,
                        effective,
                        &row_context,
                    ) {
                        rows.push(row);
                    }
                }
                plans.push(GroupPlan {
                    group_id: subgroup.sidebar_group_id.clone(),
                    storage_id: storage_id(&machine, &subgroup.sidebar_group_id),
                    title: subgroup.title.clone(),
                    kind: GroupKind::Subgroup,
                    rows,
                    project: None,
                    remote_machine: remote_context(Some(project_id)),
                    is_stale,
                    machine_names: Vec::new(),
                    action_target: None,
                    folded_worktrees: Vec::new(),
                });
            }
        }

        // A worktree's sessions under its parent project (`worktree_fold.rs`); the Unified
        // sidebar groups them by repository itself.
        let mut drawn_focus = state.focus.clone();
        if effective.settings.worktree_sessions_in_project && !effective.settings.unified_sidebar {
            let mut previous_marked = previous
                .as_mut()
                .map(|previous| std::mem::take(&mut previous.worktree_rows))
                .unwrap_or_default();
            let folded_into = super::worktree_fold::fold_worktrees(
                &mut plans,
                &mut previous_marked,
                &mut state.worktree_rows,
            );
            if let Some(parent) = drawn_focus
                .active_group_id
                .as_ref()
                .and_then(|group_id| folded_into.get(group_id))
            {
                drawn_focus.active_group_id = Some(parent.clone());
            }
        }

        // Chief of Staff's row, Ask Ghostex AI's chats, and Autopilot's supervisor sessions join
        // the home's group wherever their sessions live (`chief.rs`).
        super::chief::lift_into_home(&mut plans, &mut drawn_focus);

        // Every machine's projects in this one list (`merged.rs`), unless Separate by machine.
        let mut project_copies = std::collections::BTreeMap::new();
        let mut merged_project_rows = Vec::new();
        if merging {
            let (cache, outcome) = super::merged::merge_machines(
                previous.as_mut().and_then(|previous| previous.merge.take()),
                &super::merged::MergeInput {
                    core,
                    inputs: effective,
                    changes,
                    rows_all_dirty,
                    context: &row_context,
                },
                &mut plans,
                &mut state.next_row_id,
                &mut state.work,
            );
            state.merge = Some(cache);
            // A session of a merged copy is drawn in its entry, so that entry is the active one.
            if let Some(entry) = drawn_focus
                .active_group_id
                .as_ref()
                .and_then(|group_id| outcome.merged_into.get(group_id))
            {
                drawn_focus.active_group_id = Some(entry.clone());
            }
            // A thread drawn under another computer's coordinator: that coordinator's entry.
            if let Some((_, _, to)) = outcome.thread_moves.iter().find(|(from, session, _)| {
                drawn_focus.focused_session_id.as_deref() == Some(session.as_str())
                    && drawn_focus.active_group_id.as_deref() == Some(from.as_str())
            }) {
                drawn_focus.active_group_id = Some(to.clone());
            }
            project_copies = outcome.copies;
            merged_project_rows = outcome.rows;
        }

        // A coordinator's threads in its computer's other projects, under it (`thread_fold.rs`):
        // after the merge, so another computer's threads fold too, and after the home lift, so
        // Ghostex AI's threads land in the group that draws its row. The Unified sidebar nests
        // across projects itself.
        if !effective.settings.unified_sidebar {
            super::thread_fold::fold_cross_project_threads(&mut plans, &mut drawn_focus);
        }

        // Each computer's Ghostex AI row reads that computer's name (`chief.rs`).
        super::chief::name_home_chief_rows(&mut plans, effective);
        // Autopilot's rows leave the Ghostex AI entry, or are all the list shows in its mode
        // (`chief.rs`).
        let autopilot = super::chief::split_autopilot_rows(&mut plans, effective);

        // Every coordinator's threads, wherever they are drawn: a worktree thread is in its
        // worktree's group, not its coordinator's.
        let thread_tallies = tally_threads(
            plans
                .iter()
                .flat_map(|plan| plan.rows.iter().map(|row| &row.row)),
            now_ms,
        );
        // The coordinators a thread drawn apart from its tree names (`thread_drawn_apart`).
        let coordinator_titles = coordinator_titles(
            plans
                .iter()
                .flat_map(|plan| plan.rows.iter().map(|row| &row.row)),
        );
        let mut builds: BTreeMap<String, GroupBuild> = BTreeMap::new();
        for plan in &plans {
            let key = group_key(
                plan,
                &drawn_focus,
                effective,
                &thread_tallies,
                &coordinator_titles,
            );
            let reuse = previous
                .as_mut()
                .and_then(|previous| previous.groups.remove(&plan.group_id))
                .filter(|cached| cached.key == key)
                .filter(|cached| {
                    cached
                        .build
                        .deadline_ms
                        .is_none_or(|deadline| now_ms < deadline)
                });
            let build = match reuse {
                Some(cached) => cached.build,
                None => {
                    state.work.groups_built += 1;
                    build_group(
                        plan,
                        &drawn_focus,
                        &effective.ui,
                        &effective.settings,
                        &thread_tallies,
                        &coordinator_titles,
                        effective.host.home_folder.as_deref(),
                        now_ms,
                    )
                }
            };
            state.next_deadline_ms = min_deadline(state.next_deadline_ms, build.deadline_ms);
            if !self.groups_only {
                builds.insert(plan.group_id.clone(), build.clone());
            }
            state
                .groups
                .insert(plan.group_id.clone(), CachedGroup { key, build });
        }
        if self.groups_only {
            self.state = Some(state);
            return true;
        }

        // 6. The machine tabs. The selected machine's counts come out of the groups just built;
        // every other machine's are counted off the store and kept until its rows move.
        let (summaries, summaries_built) = machine_summaries(
            store,
            &machine,
            effective,
            previous
                .as_ref()
                // Hiding or unhiding a project or collection, or Show hidden, changes what every tab counts.
                .filter(|previous| {
                    previous.inputs.ui.show_hidden == effective.ui.show_hidden
                        && previous.inputs.ui.hidden_items == effective.ui.hidden_items
                        && previous.inputs.host.stored_project_collections
                            == effective.host.stored_project_collections
                })
                .map(|previous| &previous.machine_summaries),
            changes,
        );
        state.machine_summaries = summaries;
        state.work.machine_summaries_built = summaries_built;

        // 7. The list itself.
        let tag_filter_labels = effective
            .ui
            .selected_tag_filters
            .iter()
            .map(|tag| tag_label(Some(tag), &catalog).unwrap_or_else(|| tag.clone()))
            .collect();
        let spaces = super::workspaces::window_spaces(store, effective, &machine)
            .map(|spaces| SpacesState::from_wire(&spaces));
        let collections = machine_collections(store, effective, &machine);
        // The one list files every machine's projects by every machine's documents (`merged.rs`).
        let merged_documents = match merging {
            true => super::merged::union_documents(store, effective, spaces, collections),
            false => (spaces, collections),
        };
        state.view = assemble(AssembleInput {
            tag_filter_labels,
            plans: &plans,
            builds: &builds,
            meta: &meta,
            ui: &effective.ui,
            settings: &effective.settings,
            host: &effective.host,
            spaces: merged_documents.0,
            joined_spaces: super::workspaces::joined_space_workspaces(store, effective, &machine),
            spaces_enabled: super::machine_spaces::spaces_enabled_on(store, effective, &machine),
            autopilot,
            collections: merged_documents.1,
            local_machine_loaded: store.loaded(&MachineId::Local).is_some(),
            machine_summaries: &state.machine_summaries,
            // Asked only when the two cheap tests before it both say no, which on a populated
            // sidebar they never do; walking every machine's projects is not per-update work.
            any_machine_draws_a_project: &|| {
                super::machines::any_machine_draws_a_project(store, &effective.host)
            },
            now_ms,
        });
        state.view.chiefs = super::chief::chief_rows(
            store,
            effective,
            &machine,
            merging,
            &state.focus,
            &row_context,
        );
        state.view.home_headers = super::chief::home_headers(
            store,
            effective,
            &state.view.groups,
            &state.focus,
            &row_context,
        );
        state.view.machines_with_home =
            super::chief::machines_with_home(store, effective, &state.view.chiefs);
        state.view.project_copies = project_copies;
        state.view.merged_project_rows = merged_project_rows;
        // A project leaves Active projects once its 8 hours are up, with no store change.
        state.next_deadline_ms =
            min_deadline(state.next_deadline_ms, state.view.active_projects_until_ms);
        // The waiting copy of an empty sidebar moves with the clock alone.
        state.next_deadline_ms = min_deadline(
            state.next_deadline_ms,
            empty_state_deadline_ms(
                store.loaded(&MachineId::Local).is_some(),
                effective.host.unavailable,
                now_ms,
            ),
        );
        state.work.group_count = state.view.groups.len();
        state.work.row_count = state
            .view
            .groups
            .iter()
            .map(|group| group.core.sessions.len())
            .sum();
        let changed = previous
            .as_ref()
            .is_none_or(|previous| previous.view != state.view);
        self.state = Some(state);
        changed
    }
}

/// Every row of a project's browser tabs, kept until the tabs themselves change.
///
/// CDXC:Sidebar 2026-09-20 WHY:
/// `previous` is withheld when every row is dirty, and that is the whole point of the argument
/// rather than a detail. A browser row is built from the same [`RowContext`] as a session row, so
/// its tooltip carries the tag catalog and Debugging Mode, and reusing it on the strength of an
/// unchanged tab list alone kept a pre-catalog tooltip on a row whose id never moved, which kept
/// its group's cache key unchanged, which kept the whole group. It survived every replay because
/// no recording carries browser tabs; it took a live sidebar with a browser row open and one tag
/// catalog change to show, as one row differing from a build with no cache at all.
fn browser_rows_for_project(
    state: &mut CacheState,
    previous: Option<&CacheState>,
    project_id: &str,
    tab_project_id: &str,
    inputs: &SidebarInputs,
    context: &RowContext<'_>,
) -> Vec<RowRef> {
    let tabs: Vec<BrowserTabInput> = inputs
        .host
        .browser_tabs
        .iter()
        .filter(|tab| tab.project_id == tab_project_id)
        .cloned()
        .collect();
    if tabs.is_empty() {
        return Vec::new();
    }
    let reuse = previous
        .and_then(|previous| previous.browser_rows.get(project_id))
        .filter(|(cached_tabs, _)| *cached_tabs == tabs)
        .map(|(_, rows)| rows.clone());
    let rows = reuse.unwrap_or_else(|| {
        tabs.iter()
            .map(|tab| {
                state.work.browser_rows_built += 1;
                state.next_row_id += 1;
                RowRef {
                    id: state.next_row_id,
                    row: Arc::new(browser_row(tab, context)),
                }
            })
            .collect()
    });
    state
        .browser_rows
        .insert(project_id.to_string(), (tabs, rows.clone()));
    rows
}

/// One session's row: the one already held when nothing touched it, a fresh one otherwise. The
/// rows of sessions the store reported as changed were dropped before the plans were built.
fn resolve_row(
    state: &mut CacheState,
    store: &PresentationStore,
    boxes: &crate::cloud_boxes::CloudBoxes,
    machine: &MachineId,
    project_id: &str,
    session_id: &str,
    inputs: &SidebarInputs,
    context: &RowContext<'_>,
) -> Option<RowRef> {
    let is_autopilot = store
        .loaded(machine)
        .and_then(|loaded| loaded.project(project_id))
        .is_some_and(|project| project.autopilot_supervisor_project);
    if let Some(row) = state
        .rows
        .get(project_id)
        .and_then(|sessions| sessions.get(session_id))
        .filter(|row| row.row.is_autopilot_supervisor == is_autopilot)
    {
        return Some(row.clone());
    }
    let session = store
        .machine(machine)?
        .effective_session(project_id, session_id)?;
    let key = SessionKey {
        machine: machine.clone(),
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
    };
    let sidebar_id = key.to_sidebar_session_id();
    let mut row = session_row(
        key,
        &session,
        super::inputs::CloseAfterDoneInput::from_session(&session).as_ref(),
        inputs.host.local_delayed_sends.get(&sidebar_id),
        context,
    );
    row.mark_autopilot_supervisor(is_autopilot);
    row.cloud_box = row.cloud_box.map(|badge| badge.with_started_box(boxes));
    state.next_row_id += 1;
    state.work.rows_built += 1;
    let row = RowRef {
        id: state.next_row_id,
        row: Arc::new(row),
    };
    state
        .rows
        .entry(project_id.to_string())
        .or_default()
        .insert(session_id.to_string(), row.clone());
    Some(row)
}

/// The rows of the threads `rows`' coordinators run on other computers, each built from that
/// computer's own session and marked as the coordinator's thread. A computer whose rows are not in
/// the store (not connected from this app) shows none.
///
/// CDXC:RemoteMachines 2026-11-03 WHY:
/// The thread's own computer does not know it is a thread (the link lives with the coordinator, and that computer may run an older gxserver), so its row carries no coordinator fields; the coordinator's `coordinatorRemoteThreads` names it, and the row is taken from that machine's store like a Cloud Box row, reusing the cross-machine row cache, which a change to that session clears.
/// SEE-ALSO: server/src/coordinators/remote_threads.rs (the field), resolve_box_row below (the same cache).
fn remote_thread_rows(
    state: &mut CacheState,
    store: &PresentationStore,
    rows: &[RowRef],
    inputs: &SidebarInputs,
    context: &RowContext<'_>,
) -> Vec<RowRef> {
    let mut threads = Vec::new();
    for coordinator in rows
        .iter()
        .filter(|row| row.row.is_coordinator && !row.row.coordinator_remote_threads.is_empty())
    {
        let Some(parent) = coordinator.row.key.clone() else {
            continue;
        };
        for thread in &coordinator.row.coordinator_remote_threads {
            if let Some(row) = foreign_session_row(
                state,
                store,
                &parent.machine,
                Some(&parent),
                thread,
                inputs,
                context,
            ) {
                threads.push(row);
            }
        }
    }
    threads
}

/// A GBot's chats on other computers (`gbotsBot.remoteChats`), drawn in its group after its own
/// chats, each from that computer's own row with that computer's badge. A computer whose rows are
/// not in the store (not connected from this app) shows none.
///
/// CDXC:GBots 2026-11-09 WHY:
/// The computer a GBot chat runs on does not know whose chat it is (its GBot lives on the home computer, which may be this one or not), so, as for a coordinator's threads elsewhere, the GBot's row carries its chats there and each is taken from that machine's store with the same row cache.
/// SEE-ALSO: server/src/gbots/computer/mod.rs (`decorate_presented_bots`), remote_thread_rows above.
fn gbot_remote_chat_rows(
    state: &mut CacheState,
    store: &PresentationStore,
    machine: &MachineId,
    chats: &[ghostex_gx_protocol::presentation::PresentationRemoteThread],
    inputs: &SidebarInputs,
    context: &RowContext<'_>,
) -> Vec<RowRef> {
    chats
        .iter()
        .filter_map(|chat| foreign_session_row(state, store, machine, None, chat, inputs, context))
        .collect()
}

/// The row of a session another computer runs, built from that computer's own session: marked as
/// `parent`'s thread when it is one, with that computer's name for its badge.
fn foreign_session_row(
    state: &mut CacheState,
    store: &PresentationStore,
    own_machine: &MachineId,
    parent: Option<&SessionKey>,
    thread: &ghostex_gx_protocol::presentation::PresentationRemoteThread,
    inputs: &SidebarInputs,
    context: &RowContext<'_>,
) -> Option<RowRef> {
    borrowed_session_row(
        &mut state.box_rows,
        &mut state.next_row_id,
        &mut state.work,
        store,
        own_machine,
        parent,
        thread,
        inputs,
        context,
    )
}

/// [`foreign_session_row`] with its row cache and counters passed in, for the one list of every
/// computer (`merged.rs`), which keeps its own.
#[allow(clippy::too_many_arguments)]
pub(super) fn borrowed_session_row(
    rows: &mut BTreeMap<SessionKey, RowRef>,
    next_row_id: &mut u64,
    work: &mut SidebarUpdateWork,
    store: &PresentationStore,
    own_machine: &MachineId,
    parent: Option<&SessionKey>,
    thread: &ghostex_gx_protocol::presentation::PresentationRemoteThread,
    inputs: &SidebarInputs,
    context: &RowContext<'_>,
) -> Option<RowRef> {
    let machine = store
        .machine_for_server_session(&thread.server_id, &thread.project_id, &thread.session_id)
        .filter(|machine| machine != own_machine)?;
    let key = SessionKey {
        machine,
        project_id: thread.project_id.clone(),
        session_id: thread.session_id.clone(),
    };
    // The machine's tab names it; this computer's tab when the coordinator is elsewhere.
    let machine_id = key.machine.remote_id().unwrap_or(super::LOCAL_MACHINE_ID);
    let computer_name = inputs
        .host
        .machine(machine_id)
        .map(|tab| tab.label.trim())
        .filter(|label| !label.is_empty())
        .unwrap_or(if key.machine.is_local() {
            "Local"
        } else {
            machine_id
        })
        .to_string();
    // Its pill (`machine_short_names.rs`), which the badge draws.
    let short_name = inputs
        .host
        .machine(machine_id)
        .map(|tab| tab.short_name.trim().to_string())
        .filter(|short| !short.is_empty());
    if let Some(row) = rows.get(&key).filter(|row| {
        row.row.coordinator_parent.as_ref() == parent
            && row.row.thread_state == thread.thread_state
            && row.row.computer_name.as_deref() == Some(computer_name.as_str())
            && row.row.machine_short_name == short_name
    }) {
        return Some(row.clone());
    }
    let session = store
        .machine(&key.machine)
        .and_then(|entry| entry.effective_session(&key.project_id, &key.session_id))?;
    let sidebar_id = key.to_sidebar_session_id();
    let mut row = session_row(
        key.clone(),
        &session,
        super::inputs::CloseAfterDoneInput::from_session(&session).as_ref(),
        inputs.host.local_delayed_sends.get(&sidebar_id),
        context,
    );
    row.coordinator_parent = parent.cloned();
    row.thread_state = thread.thread_state.clone();
    row.computer_name = Some(computer_name);
    row.machine_short_name = short_name;
    *next_row_id += 1;
    work.rows_built += 1;
    let row = RowRef {
        id: *next_row_id,
        row: Arc::new(row),
    };
    rows.insert(key, row.clone());
    Some(row)
}

/// A Cloud Box session's row in its home project: built like any row from the box machine's
/// session, with the badge taken from the registry, which knows the box's state better than the
/// box itself (a stopped box publishes nothing).
fn resolve_box_row(
    state: &mut CacheState,
    core: &Core,
    key: &SessionKey,
    inputs: &SidebarInputs,
    context: &RowContext<'_>,
) -> Option<RowRef> {
    if let Some(row) = state.box_rows.get(key) {
        return Some(row.clone());
    }
    let session = core
        .presentation()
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
    if let Some(cloud_box) = core.cloud_boxes().of_machine(&key.machine) {
        row.cloud_box = Some(crate::cloud_boxes::SessionCloudBoxBadge::from_box(
            cloud_box,
        ));
    }
    // Listed with the sessions, never Drafts: the rows of a box that is not up (`cached_box_snapshot`)
    // carry no draft flag, so a not-started agent jumped out of Drafts when its box stopped.
    row.is_draft = false;
    state.next_row_id += 1;
    state.work.rows_built += 1;
    let row = RowRef {
        id: state.next_row_id,
        row: Arc::new(row),
    };
    state.box_rows.insert(key.clone(), row.clone());
    Some(row)
}

/// The project facts a project group draws.
pub(super) fn project_context(
    store: &PresentationStore,
    machine: &MachineId,
    meta: &ProjectMeta,
    project_id: &str,
    inputs: &SidebarInputs,
) -> Option<ProjectContextInput> {
    let loaded = store.loaded(machine)?;
    let project = loaded.project(project_id)?;
    let overlay = meta.overlay(project_id);
    let worktree = overlay.and_then(|overlay| overlay.worktree.clone());
    // `project-sections.ts` counts the GROUPS the sidebar holds, so a parked or otherwise
    // unlisted worktree project does not raise the number.
    //
    // It compares a candidate's `worktree.parentProjectId`, which is the RAW project id of the
    // daemon that published it, against this project's `projectContext.editor.projectId`, which is
    // the WORKSPACE project id. The two are the same string for a local project and never the same
    // for a remote one, so a remote project's worktree count is zero there and has to be zero
    // here: the number on a remote header is the TypeScript's, not a better one.
    let owner_id = ProjectKey {
        machine: machine.clone(),
        project_id: project_id.to_string(),
    }
    .to_workspace_project_id();
    let worktree_count = meta
        .project_order
        .iter()
        .filter(|candidate| {
            meta.overlay(candidate)
                .and_then(|overlay| overlay.worktree.as_ref())
                .is_some_and(|worktree| worktree.parent_project_id == owner_id)
        })
        .count();
    Some(ProjectContextInput {
        project_id: project_id.to_string(),
        title: project.title.clone(),
        path: project.path.clone().unwrap_or_default(),
        icon_data_url: overlay.and_then(|overlay| overlay.icon_data_url.clone()),
        discovered_icon_data_url: project.discovered_icon_data_url.clone(),
        worktree,
        repos: project.repos.iter().map(|repo| repo.name.clone()).collect(),
        diff_stats: inputs
            .host
            .project_diff_stats
            .get(project_id)
            .copied()
            .unwrap_or_default(),
        worktree_count,
        // `Tri` keeps "not probed" apart from "probed, no origin"; the menu tests the value for
        // truthiness, so both collapse to nothing here.
        git_remote_origin_url: project
            .git_remote_origin_url
            .value()
            .filter(|url| !url.is_empty())
            .cloned(),
        git_repository_root_path: project
            .git_repository_root_path
            .clone()
            .filter(|root| !root.trim().is_empty()),
        git_work_tree: !project.git_remote_origin_url.is_absent()
            || project.git_repository_root_path.is_some(),
        bot_profile: meta.bot_profile(project_id).map(str::to_string),
        bot_gateway_running: project.bot_gateway_running == Some(true),
        bot_runs_today: project.bot_runs_today.unwrap_or_default(),
        work_mode: project.work_mode,
        autopilot: project.autopilot,
        work_linear: project.work_mode && project.work_linear,
        work_linear_create: project.work_mode && project.work_linear && project.work_linear_create,
        work_pull_requests: project.work_mode && !project.work_github_off,
        work_github: project.work_mode
            && !project.work_github_off
            && project.work_tracker.as_deref() == Some("github"),
        work_tracker_github: project.work_tracker.as_deref() == Some("github"),
        work_jira_create_url: project
            .work_jira_create_url
            .clone()
            .filter(|_| project.work_mode && project.work_tracker.as_deref() == Some("jira")),
        is_home: project.is_home,
        is_help_home: project.is_help_home,
        is_no_project: project.is_no_project,
        is_autopilot: project.autopilot_supervisor_project,
        gbot: project.gbots_bot.clone(),
        folder_problem: super::folder_problem::FolderProblemView::new(
            &project.title,
            project.path.as_deref().unwrap_or_default(),
            project.path_state.as_ref(),
            project.path_problem.as_ref(),
        ),
    })
}

fn group_key(
    plan: &GroupPlan,
    focus: &FocusKey,
    inputs: &SidebarInputs,
    thread_tallies: &HashMap<SessionKey, ThreadTally>,
    coordinator_titles: &HashMap<SessionKey, String>,
) -> GroupKey {
    let is_active = focus.active_group_id.as_deref() == Some(plan.group_id.as_str());
    GroupKey {
        rows: plan.rows.iter().map(|row| row.id).collect(),
        title: plan.title.clone(),
        storage_id: plan.storage_id.clone(),
        project: plan
            .project
            .as_ref()
            .map(|project| Arc::as_ptr(project) as usize),
        home_folder: inputs.host.home_folder.clone(),
        is_active,
        focused_session_id: is_active
            .then(|| focus.focused_session_id.clone())
            .flatten(),
        visible_session_ids: if is_active {
            focus.visible_session_ids.clone()
        } else {
            Vec::new()
        },
        active_project_matches: plan.project.as_ref().is_some_and(|project| {
            focus.active_project_id.as_deref() == Some(project.project_id.as_str())
        }),
        selected_rows: plan
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                inputs
                    .ui
                    .selected_session_ids
                    .iter()
                    .any(|selected| *selected == row.row.sidebar_session_id)
            })
            .map(|(index, _)| index)
            .collect(),
        tag_filters: inputs.ui.selected_tag_filters.clone(),
        group_working_sessions: inputs.settings.group_working_sessions,
        collapsed: inputs.ui.collapse.collapsed_groups.contains(&plan.group_id),
        hover_actions_expanded: inputs
            .ui
            .collapse
            .expanded_hover_actions
            .contains(&plan.storage_id),
        collapsed_coordinators: plan
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.row.folds_threads()
                    && !inputs
                        .ui
                        .collapse
                        .expanded_coordinators
                        .contains(&row.row.sidebar_session_id)
            })
            .map(|(index, _)| index)
            .collect(),
        coordinators_showing_older: plan
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.row.is_coordinator
                    && inputs
                        .ui
                        .collapse
                        .expanded_coordinator_older_threads
                        .contains(&row.row.sidebar_session_id)
            })
            .map(|(index, _)| index)
            .collect(),
        coordinator_threads: plan
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.row.folds_threads())
            .filter_map(|(index, row)| {
                let key = row.row.key.as_ref()?;
                Some((index, thread_tallies.get(key).copied()?))
            })
            .collect(),
        thread_coordinators: plan
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let parent = row.row.coordinator_parent.as_ref()?;
                Some((index, coordinator_titles.get(parent).cloned()))
            })
            .collect(),
        section_collapse: inputs
            .ui
            .collapse
            .section_collapse
            .get(&plan.storage_id)
            .copied()
            .unwrap_or_default(),
        enable_parking: inputs.settings.enable_session_parking,
        sort_mode: inputs.settings.sort_mode,
        pinned_session_order: inputs.settings.pinned_session_order,
        project_session_order: inputs.settings.project_session_order,
        is_stale: plan.is_stale,
        machine_name: plan
            .remote_machine
            .as_ref()
            .map(|remote| remote.machine_name.clone()),
        machine_names: plan.machine_names.clone(),
        action_target: plan.action_target.as_ref().map(|target| {
            (
                target.group_id.clone(),
                Arc::as_ptr(&target.project) as usize,
            )
        }),
        folded_worktrees: plan
            .folded_worktrees
            .iter()
            .map(|folded| Arc::as_ptr(&folded.project) as usize)
            .collect(),
    }
}

/// The sidebar session ids whose host-owned timers changed.
fn changed_timer_keys(previous: &SidebarInputs, next: &SidebarInputs) -> BTreeSet<String> {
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
fn parse_sidebar_session_key(sidebar_session_id: &str) -> Option<(String, String)> {
    SessionKey::parse_sidebar_session_id(sidebar_session_id)
        .map(|key| (key.project_id, key.session_id))
}

/// The id a group's own UI state is stored under.
///
/// `projectNativeSidebarGroup` prefixes every group of a remote machine with `remote:<machine>:`,
/// on top of an id that already names the machine for a project group. The double prefix is what
/// the persisted collapse state holds, so it is reproduced rather than tidied up.
pub(super) fn storage_id(machine: &MachineId, raw: &str) -> String {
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
fn machine_summaries(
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
        let touched = changes.machines_reloaded.contains(&machine)
            || changes.connection_changed.contains(&machine)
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
fn machine_collections(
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

fn machine_id(selected_machine_id: &str) -> MachineId {
    if selected_machine_id == LOCAL_MACHINE_ID {
        MachineId::Local
    } else {
        MachineId::Remote(selected_machine_id.to_string())
    }
}

/// Focus in the vocabulary the rows compare against: raw session ids of this machine.
fn focus_key(core: &Core, machine: &MachineId, merging: bool) -> FocusKey {
    let focus = core.focus();
    // A Cloud Box session is drawn in its home project on this computer's tab, so its focus is
    // this tab's focus, and the project it lives in on the box reads as that home project. The
    // one-list sidebar draws every machine's sessions (`merged.rs`).
    let drawn_here = |owner: &MachineId| {
        merging
            || owner == machine
            || (machine.is_local() && crate::cloud_boxes::is_cloud_box_machine(owner))
    };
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

fn min_deadline(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (value, None) | (None, value) => value,
    }
}

/// A change summary that invalidates everything, for the from-scratch build.
fn full_change_summary() -> ChangeSummary {
    ChangeSummary::default()
}
