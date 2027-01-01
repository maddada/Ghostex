//! The sidebar view model: one cache that derives the list from the store, keeps it up to date
//! from a [`ChangeSummary`], and can rebuild it from scratch to the same result.
//!
//! CDXC:Sidebar 2026-09-20 WHY:
//! Every publish of the TypeScript projection re-derived every row of the machine (title, tooltip, tag lookup, sorting), which cost 30 to 40 ms on the service thread while agents were running. Here a row is derived once and kept behind an `Arc` until the store says that session changed, a group is rebuilt only when one of its own inputs moved, and an update with an empty change summary and unchanged inputs does no work at all. The from-scratch build exists so the two can be compared: anything the incremental path forgets to invalidate shows up as a difference.

mod updates;

use updates::{
    changed_timer_keys, focus_key, full_change_summary, machine_id, machine_summaries,
    min_deadline, parse_sidebar_session_key,
};
pub(super) use updates::{machine_collections, storage_id};

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::change::ChangeSummary;
use crate::core::Core;
use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::presentation_store::PresentationStore;

use super::active_projects::ActiveFacts;
use super::assemble::{assemble, empty_state_deadline_ms, AssembleInput};
use super::collections::CollectionsState;
use super::groups::{
    build_group, FocusKey, GroupBuild, GroupKind, GroupPlan, ProjectContextInput, RowRef,
};
use super::inputs::{OpenedLast, SectionCollapse, SidebarInputs, LOCAL_MACHINE_ID};
use super::machines::machine_tab_summary;
use super::membership::{project_members, ProjectMembers};
use super::projects::ProjectMeta;
use super::rows::{session_row, RowContext};
use super::spaces::SpacesState;
use super::tags::{tag_label, TagCatalog};
use super::threads::{coordinator_titles, tally_threads};
use super::view::{
    GroupCore, GroupView, MachineSummary, RemoteMachineView, SessionRow, SidebarView, ThreadTally,
};

/// The inputs of one group, so a group that nothing touched is kept as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GroupKey {
    /// A muted project's hover says what waits in its session groups too.
    waits_in_groups: usize,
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
    folders_expanded: bool,
    /// The group coordinator rows whose threads are folded (every one not unfolded this run), by position.
    collapsed_coordinators: Vec<usize>,
    /// The group's coordinator rows whose older threads the user listed, by position.
    coordinators_showing_older: Vec<usize>,
    /// The kept order of its coordinators' workers, by position (`worker_order.rs`).
    worker_orders: Vec<(usize, Arc<super::worker_order::CrewOrder>)>,
    /// Its session of `OpenedLast::Flow`, by position; `None` outside Flow.
    opened_thread: Option<Option<usize>>,
    /// The threads of the group's coordinators, which may sit in other groups, by position.
    coordinator_threads: Vec<(usize, ThreadTally)>,
    /// The titles of the coordinators the group's threads belong to, which may sit in other
    /// groups, by position (`thread_drawn_apart`).
    thread_coordinators: Vec<(usize, Option<String>)>,
    /// The projects the group's threads from other projects name (`thread_fold.rs`), by position:
    /// set on a row the cache keeps, so a renamed project would not change its number.
    thread_projects: Vec<(usize, String)>,
    /// The rows of chats the user put here whose computer is reached differently, by position.
    rows_out_of_reach: Vec<(usize, bool)>,
    /// `SessionRow::ghostex_ai_elsewhere`, which moves without the row's own session.
    ghostex_ai_elsewhere: Vec<super::view::TileStatus>,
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
    lane: Option<(super::lanes::LanePlan, bool)>,
}

pub(super) struct CachedGroup {
    pub(super) key: GroupKey,
    pub(super) build: GroupBuild,
    /// Keeps the `Arc<ProjectContextInput>` sources alive so `Arc::ptr_eq` reuse of
    /// `build.core.folded_worktrees` across session-only group rebuilds is ABA-proof.
    pub(super) folded_sources: Vec<(
        String,
        Arc<ProjectContextInput>,
        Option<super::view::RemoteMachineView>,
    )>,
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
    /// The next row number to mint; monotonic while the cache lives.
    next_row_id: u64,
    groups: BTreeMap<String, CachedGroup>,
    view: SidebarView,
    /// What the list leaves out (`left_out`).
    left_out: Vec<GroupView>,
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
    /// Cross-project thread rows marked with their `thread_project` label (`thread_fold.rs`).
    thread_rows: super::thread_fold::ThreadMarkedRows,
    /// The projects a dragged chat can be put with, while chats have places (`placed_chats.rs`).
    placeable: Vec<super::placed_chats::NamedProject>,
}

/// Replaced sidebar cache structures returned by [`SidebarViewModel::update_deferring_drops`] so
/// UI hosts can drop hundreds of `CachedGroup` / `GroupCore` / `ProjectContextInput` trees on a
/// background thread instead of stalling the UI main thread under memory pressure.
///
/// Strictly `Send + 'static` (pure `gx-core` data with zero GPUI handles).
#[derive(Default)]
pub struct RetiredSidebarCache {
    previous_state: Option<Box<CacheState>>,
    replaced_groups: Vec<CachedGroup>,
    retired_merge: Option<super::merged::MergeCache>,
}

impl RetiredSidebarCache {
    pub fn is_empty(&self) -> bool {
        self.previous_state.is_none()
            && self.replaced_groups.is_empty()
            && self.retired_merge.is_none()
    }
}

// Compile-time proof that off-thread drops never carry non-Send UI handles.
const _: fn() = || {
    fn assert_send_static<T: Send + 'static>() {}
    assert_send_static::<RetiredSidebarCache>();
    assert_send_static::<SidebarViewModel>();
};

/// The sidebar list of one machine, kept up to date from the store.
#[derive(Default)]
pub struct SidebarViewModel {
    state: Option<Box<CacheState>>,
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
            groups_only: true,
            ..Self::default()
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

    /// The projects the list leaves out, as it would have them: hidden by the user, or without a
    /// session. They are no part of [`Self::view`], so a chat of one never draws the list again.
    pub fn left_out(&self) -> &[GroupView] {
        self.state.as_ref().map_or(&[], |state| &state.left_out)
    }

    /// What each project is called where the chats' places are saved, by its group, in every Space.
    pub(crate) fn project_lane_keys(
        &self,
        store: &PresentationStore,
        inputs: &SidebarInputs,
    ) -> std::collections::HashMap<String, String> {
        let places = inputs.host.chat_places.as_ref();
        let known = self.state.as_ref().zip(places);
        known
            .map(|(state, places)| {
                super::placed_chats::project_keys(&state.placeable, store, places)
            })
            .unwrap_or_default()
    }
    /// The group a row is in, in whichever Space, and the row.
    pub(crate) fn group_of_row(&self, sidebar_session_id: &str) -> Option<(&str, &SessionRow)> {
        let groups = &self.state.as_ref()?.groups;
        groups.iter().find_map(|(group_id, group)| {
            let mut rows = group.build.store_rows.iter();
            let found = rows.find(|known| known.row.sidebar_session_id == sidebar_session_id)?;
            Some((group_id.as_str(), &*found.row))
        })
    }

    /// What the list calls a group.
    pub fn group_title(&self, group_id: &str) -> Option<&str> {
        Some(self.built_core(group_id)?.title.as_str())
    }

    pub(crate) fn built_core(&self, group_id: &str) -> Option<&GroupCore> {
        let groups = &self.state.as_ref()?.groups;
        Some(&groups.get(group_id)?.build.core)
    }

    /// The group of the list that stands for a project: its own, or the one it was merged into.
    pub(crate) fn entry_of_project(&self, group_id: &str) -> Option<String> {
        let state = self.state.as_ref()?;
        if state.groups.contains_key(group_id) {
            return Some(group_id.to_string());
        }
        let copies = state.view.project_copies(group_id)?;
        let mut copies = copies.iter().map(|copy| &copy.group_id);
        copies
            .find(|copy| state.groups.contains_key(*copy))
            .cloned()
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

    /// The order this build drew each unfolded coordinator's workers in, which the host puts in
    /// `SidebarUiState::worker_order` so the next builds keep it.
    pub fn worker_order(&self) -> super::worker_order::WorkerOrder {
        let mut order = super::worker_order::WorkerOrder::default();
        for build in self.cached_groups() {
            order.extend(&build.worker_order);
        }
        order
    }

    /// The built group with this id and the inputs it was built from, for a drop preview
    /// (drop_landing.rs).
    pub(super) fn cached_group(&self, group_id: &str) -> Option<(&GroupBuild, &SidebarInputs)> {
        let state = self.state.as_ref()?;
        let cached = state.groups.get(group_id)?;
        Some((&cached.build, &state.inputs))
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
        let (changed, _retired) = self.update_deferring_drops(core, inputs, changes, now_ms);
        changed
    }

    /// Applies what changed and returns any retired cache structures (`CacheState`, replaced
    /// `CachedGroup`s / `GroupCore`s, retired `MergeCache`) so the caller can drop them on a
    /// background thread rather than synchronously on the UI main thread.
    pub fn update_deferring_drops(
        &mut self,
        core: &Core,
        inputs: &SidebarInputs,
        changes: &ChangeSummary,
        now_ms: u64,
    ) -> (bool, RetiredSidebarCache) {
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
                return (false, RetiredSidebarCache::default());
            }
        }
        let mut retired = RetiredSidebarCache::default();
        if reset {
            retired.previous_state = self.state.take();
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
                || state.inputs.settings.show_coordinator_links
                    != inputs.settings.show_coordinator_links
                || state.inputs.settings.session_tags_enabled
                    != inputs.settings.session_tags_enabled
        });
        let meta_dirty = previous.as_ref().is_none_or(|previous| {
            changes
                .projects_changed
                .iter()
                .any(|project| project.machine == machine)
                || changes
                    .projects_removed
                    .iter()
                    .any(|project| project.machine == machine)
                || changes.project_order_changed.contains(&machine)
                || changes.side_state.workspace_groups
                || previous.inputs.host.parked_project_ids(&machine)
                    != inputs.host.parked_project_ids(&machine)
        });
        let dirty_context_projects: BTreeSet<&str> = if previous.is_none() {
            BTreeSet::new()
        } else {
            changes
                .projects_changed
                .iter()
                .chain(&changes.projects_removed)
                .filter(|project| project.machine == machine)
                .map(|project| project.project_id.as_str())
                .collect()
        };
        // The projection prunes the ticked filters to the ones the Sort & Filter menu still
        // offers before it reads them, so a filter whose tag was turned off in settings (or whose
        // custom tag the daemon dropped) filters nothing.
        let enabled_filters = inputs.settings.enabled_tag_filters(&filter_catalog);
        // Chats has no Hide (CDXC:Projects 2026-12-28 in sidebar_menu/project.rs), so one hidden by
        // an older version shows, and counts, like any other.
        let hidden_chats: Vec<String> = match inputs.ui.hidden_items.group_ids.is_empty() {
            true => Vec::new(),
            false => store
                .machines()
                .filter_map(|(machine, entry)| Some((machine, entry.loaded()?)))
                .flat_map(|(machine, loaded)| {
                    let chats = loaded.projects().iter().filter(|row| row.is_no_project);
                    chats.map(|project| {
                        ProjectKey {
                            machine: machine.clone(),
                            project_id: project.project_id.clone(),
                        }
                        .to_sidebar_group_id()
                    })
                })
                .filter(|group_id| inputs.ui.hidden_items.group_ids.contains(group_id))
                .collect(),
        };
        let effective_inputs: Cow<'_, SidebarInputs> = if hidden_chats.is_empty()
            && inputs.ui.selected_tag_filters.iter().all(|tag| {
                enabled_filters.contains(tag) || tag == crate::cloud_boxes::CLOUD_BOX_FILTER
            }) {
            Cow::Borrowed(inputs)
        } else {
            let mut pruned = inputs.clone();
            pruned.ui.selected_tag_filters.retain(|tag| {
                enabled_filters.contains(tag) || tag == crate::cloud_boxes::CLOUD_BOX_FILTER
            });
            let hidden = &mut pruned.ui.hidden_items.group_ids;
            hidden.retain(|group_id| !hidden_chats.contains(group_id));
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
            show_coordinator_links: effective.settings.show_coordinator_links,
            side_chat_needs: &side_chat_needs,
            store,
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
        // An agent's terminal names the chat that opened it, so it is rebuilt with that chat's row.
        let opened: Vec<(&str, &str)> = store
            .loaded(&machine)
            .into_iter()
            .flat_map(|loaded| loaded.server_sessions())
            .filter(|session| {
                session
                    .opened_by_project_id
                    .as_deref()
                    .zip(session.opened_by_session_id.as_deref())
                    .is_some_and(|opener| dirty_rows.contains(&opener))
            })
            .map(|session| (session.project_id.as_str(), session.session_id.as_str()))
            .collect();
        dirty_rows.extend(opened);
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

        // 4. Membership, per project: retain untouched projects across single-project deltas.
        let membership_all_dirty = previous.is_none() || changes.side_state.workspace_groups;
        let mut membership: BTreeMap<String, Arc<ProjectMembers>> = BTreeMap::new();
        for project_id in meta.grouped_project_ids() {
            let reuse = !membership_all_dirty
                && !dirty_projects.contains(project_id.as_str())
                && !dirty_context_projects.contains(project_id.as_str());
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
            next_row_id,
            groups: BTreeMap::new(),
            view: SidebarView::default(),
            left_out: Vec::new(),
            next_deadline_ms: None,
            machine_loaded,
            machine_summaries: BTreeMap::new(),
            merge: None,
            worktree_rows: BTreeMap::new(),
            thread_rows: HashMap::new(),
            placeable: Vec::new(),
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
        let is_stale = super::machines::is_out_of_reach(store, &machine);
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
            let mut rows: Vec<RowRef> = Vec::new();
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
            // A project's facts are kept unless its own daemon row, overlay, worktree count, or
            // host git diff stats moved — matching `refresh_guest` so a single-project delta does
            // not rebuild and invalidate all 600 `ProjectContextInput`s and `CachedGroup`s.
            let project_reusable = previous.as_ref().is_some_and(|prev| {
                !dirty_context_projects.contains(project_id.as_str())
                    && !diff_stats_dirty.contains(project_id)
                    && (!meta_dirty || {
                        let owner_id = project_key.to_workspace_project_id();
                        prev.meta.same_project_overlay(&meta, project_id)
                            && prev.meta.worktree_count(&owner_id) == meta.worktree_count(&owner_id)
                    })
            });
            let project = match (&previous, project_reusable) {
                (Some(previous), true) => previous.project_contexts.get(project_id).cloned(),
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
                storage_id: storage_id(&machine, &project_key.to_workspace_project_id()),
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
                lane: None,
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
                    lane: None,
                });
            }
        }

        // A worktree's sessions under its parent project (`worktree_fold.rs`); the Unified
        // sidebar groups them by repository itself.
        let mut drawn_focus = state.focus.clone();
        // The groups no longer drawn, with the one that lists their sessions.
        let mut listed_in: BTreeMap<String, String> = BTreeMap::new();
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
            if let Some(prev) = previous.as_mut() {
                prev.worktree_rows = previous_marked;
            }
            if let Some(parent) = drawn_focus
                .active_group_id
                .as_ref()
                .and_then(|group_id| folded_into.get(group_id))
            {
                drawn_focus.active_group_id = Some(parent.clone());
            }
            listed_in = folded_into;
        }

        // Chief of Staff's row, Ask Ghostex AI's chats, and Autopilot's supervisor sessions join
        // the home's group wherever their sessions live (`chief.rs`).
        super::chief::lift_into_home(&mut plans, &mut drawn_focus);

        // Every machine's projects in this one list (`merged.rs`), unless Separate by machine.
        let mut project_copies = std::collections::BTreeMap::new();
        let mut merged_project_rows = Vec::new();
        let mut left_out = super::computers::LeftOutComputers::default();
        if merging {
            let (cache, retired_merge, outcome) = super::merged::merge_machines(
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
            retired.retired_merge = retired_merge;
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
            listed_in.extend(outcome.merged_into);
            project_copies = outcome.copies;
            merged_project_rows = outcome.rows;
            left_out = outcome.left_out;
        }

        // A coordinator's threads in its computer's other projects, under it (`thread_fold.rs`):
        // after the merge, so another computer's threads fold too, and after the home lift, so
        // Ghostex AI's threads land in the group that draws its row. The Unified sidebar nests
        // across projects itself.
        let mut placed = super::placed_chats::PlacedChats::default();
        if !effective.settings.unified_sidebar {
            if let Some(places) = &effective.host.chat_places {
                state.placeable = super::placed_chats::named_projects(&plans);
                placed = super::placed_chats::place_chats(
                    &mut plans,
                    &mut drawn_focus,
                    store,
                    places,
                    &effective.ui.collapse.expanded_coordinators,
                );
            }
            let empty_thread_rows = HashMap::new();
            let previous_thread_rows = previous
                .as_ref()
                .map_or(&empty_thread_rows, |prev| &prev.thread_rows);
            super::thread_fold::fold_cross_project_threads(
                &mut plans,
                &mut drawn_focus,
                &placed,
                previous_thread_rows,
                &mut state.thread_rows,
            );
        }

        super::machines::mark_rows_out_of_reach(store, &mut plans);
        // Workers whose next coordinator is on its way (presentation_store/waiting_rows.rs).
        let mut rows_wait_until_ms = None;
        for plan in &mut plans {
            plan.rows.retain(|row| {
                let key = row.row.key.as_ref();
                let Some(until) = key.and_then(|key| store.waits_for_place(key, now_ms)) else {
                    return true;
                };
                rows_wait_until_ms = min_deadline(rows_wait_until_ms, until);
                false
            });
        }
        state.next_deadline_ms = min_deadline(state.next_deadline_ms, rows_wait_until_ms);

        // Each computer's Ghostex AI row reads that computer's name (`chief.rs`).
        super::chief::name_home_chief_rows(&mut plans, effective);
        // Autopilot's rows leave the Ghostex AI entry, or are all the list shows in its mode
        // (`chief.rs`).
        let autopilot = super::chief::split_autopilot_rows(&mut plans, effective);
        // Ghostex AI is one row, and every other chat without a project is in Chats (`chief.rs`).
        let ghostex_ai_not_drawn = match !effective.settings.unified_sidebar && !autopilot.mode {
            true => {
                super::chief::one_ghostex_ai_row(&mut plans, &mut drawn_focus, store, effective)
            }
            false => Vec::new(),
        };
        left_out.take_chats(&mut plans);

        // Every coordinator's threads, wherever they are drawn: a worktree thread is in its
        // worktree's group, not its coordinator's.
        let thread_tallies = tally_threads(
            plans
                .iter()
                .flat_map(|plan| plan.rows.iter().map(|row| &row.row)),
            now_ms,
        );
        // Before anything reads the rows' states. `group_key` holds the tallies, so a group whose
        // last worker stopped is built again.
        super::threads::hold_finished_turns(&mut plans, &thread_tallies);
        // The coordinators a thread drawn apart from its tree names (`thread_drawn_apart`).
        let coordinator_titles = coordinator_titles(
            plans
                .iter()
                .flat_map(|plan| plan.rows.iter().map(|row| &row.row)),
        );
        // What waits in a muted project's session groups, which the project's hover counts too.
        let mut waits_in_groups: HashMap<String, usize> = HashMap::new();
        for plan in plans.iter().filter(|plan| plan.project.is_none()) {
            let waits = plan.rows.iter().filter(|row| row.row.waits_muted()).count();
            if let Some(owner) = (waits > 0)
                .then(|| super::assemble::owner_project_group_id(&plan.group_id))
                .flatten()
            {
                *waits_in_groups.entry(owner).or_default() += waits;
            }
        }
        let mut builds: BTreeMap<String, GroupBuild> = BTreeMap::new();
        for plan in &plans {
            let waits_in_groups = (waits_in_groups.get(&plan.group_id))
                .copied()
                .unwrap_or_default();
            let key = group_key(
                plan,
                &drawn_focus,
                effective,
                &thread_tallies,
                &coordinator_titles,
                waits_in_groups,
            );
            let prev_cached = previous
                .as_mut()
                .and_then(|previous| previous.groups.remove(&plan.group_id));
            let full_hit = prev_cached
                .as_ref()
                .filter(|cached| cached.key == key)
                .is_some_and(|cached| {
                    cached
                        .build
                        .deadline_ms
                        .is_none_or(|deadline| now_ms < deadline)
                });
            let (build, folded_sources) = if full_hit {
                let cached = prev_cached.expect("checked full_hit");
                (cached.build, cached.folded_sources)
            } else {
                // CDXC:Sidebar 2026-12-26 WHY:
                // A session-only delta on a project with hundreds of folded worktrees rebuilt the
                // group and cloned every `FoldedWorktree`'s `ProjectContextView` (~5.6 MB of icon
                // strings) on the UI main thread (twice: once for the sidebar and once for
                // `groups_only` status indicators, which never read `folded_worktrees`). Reuse the
                // previous `Arc<Vec<FoldedWorktree>>` whenever the folded worktree inputs match by
                // ABA-safe `Arc::ptr_eq`, and skip building them altogether for `groups_only`.
                let reusable_folded = if self.groups_only {
                    None
                } else {
                    prev_cached
                        .as_ref()
                        .filter(|cached| {
                            cached.folded_sources.len() == plan.folded_worktrees.len()
                                && cached
                                    .folded_sources
                                    .iter()
                                    .zip(&plan.folded_worktrees)
                                    .all(|((gid, proj, remote), folded)| {
                                        gid == &folded.group_id
                                            && Arc::ptr_eq(proj, &folded.project)
                                            && remote == &folded.remote_machine
                                    })
                        })
                        .map(|cached| Arc::clone(&cached.build.core.folded_worktrees))
                };
                let folded_sources = if self.groups_only {
                    Vec::new()
                } else {
                    plan.folded_worktrees
                        .iter()
                        .map(|folded| {
                            (
                                folded.group_id.clone(),
                                Arc::clone(&folded.project),
                                folded.remote_machine.clone(),
                            )
                        })
                        .collect()
                };
                state.work.groups_built += 1;
                let build = build_group(
                    plan,
                    &drawn_focus,
                    &effective.ui,
                    &effective.settings,
                    &thread_tallies,
                    &coordinator_titles,
                    effective.host.home_folder.as_deref(),
                    now_ms,
                    reusable_folded,
                    self.groups_only,
                    waits_in_groups,
                );
                if let Some(replaced) = prev_cached {
                    retired.replaced_groups.push(replaced);
                }
                (build, folded_sources)
            };
            state.next_deadline_ms = min_deadline(state.next_deadline_ms, build.deadline_ms);
            if !self.groups_only {
                builds.insert(plan.group_id.clone(), build.clone());
            }
            state.groups.insert(
                plan.group_id.clone(),
                CachedGroup {
                    key,
                    build,
                    folded_sources,
                },
            );
        }
        if self.groups_only {
            self.state = Some(Box::new(state));
            if previous.is_some() {
                retired.previous_state = previous;
            }
            return (true, retired);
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
        let spaces = merged_documents
            .0
            .map(|spaces| super::home_space::without_home_only(store, effective, &machine, spaces));
        let active_facts = match effective.settings.active_projects {
            true => ActiveFacts::from_store(store),
            false => ActiveFacts::default(),
        };
        let active_until_ms;
        (state.view, state.left_out, active_until_ms) = assemble(AssembleInput {
            tag_filter_labels,
            plans: &plans,
            placed: &placed,
            listed_in: &listed_in,
            active_facts: &active_facts,
            ghostex_ai_not_drawn: &ghostex_ai_not_drawn,
            left_out_groups: &left_out.groups,
            computers: match merging {
                true => left_out.computers(effective),
                false => Vec::new(),
            },
            builds: &builds,
            meta: &meta,
            ui: &effective.ui,
            settings: &effective.settings,
            host: &effective.host,
            spaces,
            joined_spaces: super::workspaces::joined_space_workspaces(store, effective, &machine),
            spaces_enabled: super::machine_spaces::spaces_enabled_on(store, effective, &machine),
            previous_spaces: previous
                .as_ref()
                .filter(|previous| previous.machine == machine)
                .map_or(&[], |previous| previous.view.spaces.as_slice()),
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
        state.view.active_facts = Arc::new(active_facts);
        state.view.rows_wait_until_ms = rows_wait_until_ms;
        // A project leaves Active projects once its hours are up, with no store change.
        state.next_deadline_ms = min_deadline(state.next_deadline_ms, active_until_ms);
        // The waiting copy of an empty sidebar moves with the clock alone.
        state.next_deadline_ms = min_deadline(
            state.next_deadline_ms,
            empty_state_deadline_ms(
                store.loaded(&MachineId::Local).is_some(),
                effective.host.unavailable,
                now_ms,
            ),
        );
        if let Some(previous) = &previous {
            super::groups::keep_same_groups(&previous.view.groups, &mut state.view.groups);
        }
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
        self.state = Some(Box::new(state));
        if previous.is_some() {
            retired.previous_state = previous;
        }
        (changed, retired)
    }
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
    let muted = project_is_muted(store, machine, project_id);
    if let Some(row) = state
        .rows
        .get(project_id)
        .and_then(|sessions| sessions.get(session_id))
        .filter(|row| row.row.is_autopilot_supervisor == is_autopilot && row.row.muted == muted)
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
    row.muted = muted;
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
    let mut openers: Vec<RowRef> = rows
        .iter()
        .filter(|row| row.row.folds_threads() && !row.row.coordinator_remote_threads.is_empty())
        .cloned()
        .collect();
    while let Some(coordinator) = openers.pop() {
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
                // A worker there with subworkers of its own brings them along
                // (CDXC:SubworkerSessions 2026-12-24).
                if row.row.is_lead {
                    if let Some(key) = &row.row.key {
                        threads.extend(subworker_rows(state, store, key, inputs, context));
                    }
                    if !row.row.coordinator_remote_threads.is_empty() {
                        openers.push(row.clone());
                    }
                }
                threads.push(row);
            }
        }
        // Two sessions that name each other never go round more than once.
        if threads.len() > MAX_BORROWED_ROWS {
            break;
        }
    }
    threads
}

/// The most rows of other computers' threads one project borrows.
const MAX_BORROWED_ROWS: usize = 500;

/// The subworkers of the borrowed worker `opener`, on its own computer.
fn subworker_rows(
    state: &mut CacheState,
    store: &PresentationStore,
    opener: &SessionKey,
    inputs: &SidebarInputs,
    context: &RowContext<'_>,
) -> Vec<RowRef> {
    let Some(loaded) = store.loaded(&opener.machine) else {
        return Vec::new();
    };
    let keys: Vec<SessionKey> = loaded
        .server_sessions()
        .filter(|session| {
            session.is_subworker
                && session.lead_project_id.as_deref() == Some(opener.project_id.as_str())
                && session.lead_session_id.as_deref() == Some(opener.session_id.as_str())
        })
        .map(|session| SessionKey {
            machine: opener.machine.clone(),
            project_id: session.project_id.clone(),
            session_id: session.session_id.clone(),
        })
        .collect();
    keys.iter()
        .filter_map(|key| {
            let muted = project_is_muted(store, &key.machine, &key.project_id);
            if let Some(row) = (state.box_rows.get(key)).filter(|row| row.row.muted == muted) {
                return Some(row.clone());
            }
            let session = store
                .machine(&key.machine)?
                .effective_session(&key.project_id, &key.session_id)?;
            let mut row = session_row(
                key.clone(),
                &session,
                super::inputs::CloseAfterDoneInput::from_session(&session).as_ref(),
                inputs
                    .host
                    .local_delayed_sends
                    .get(&key.to_sidebar_session_id()),
                context,
            );
            row.muted = muted;
            state.next_row_id += 1;
            state.work.rows_built += 1;
            let row = RowRef {
                id: state.next_row_id,
                row: Arc::new(row),
            };
            state.box_rows.insert(key.clone(), row.clone());
            Some(row)
        })
        .collect()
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

/// Every builder of a row asks this, and keeps a row only while the answer is the same.
pub(super) fn project_is_muted(
    store: &PresentationStore,
    machine: &MachineId,
    project_id: &str,
) -> bool {
    (store.machine(machine)).is_some_and(|entry| entry.project_is_muted(project_id))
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
    let muted = project_is_muted(store, &key.machine, &key.project_id);
    if let Some(row) = rows.get(&key).filter(|row| {
        row.row.coordinator_parent.as_ref() == parent
            && row.row.muted == muted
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
    row.muted = muted;
    row.coordinator_parent = parent.cloned();
    row.is_subworker |= thread.is_subworker;
    row.started_by_coordinator |= thread.started_by_coordinator;
    row.lead_linked = row.is_subworker && !row.started_by_coordinator;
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
    let muted = project_is_muted(core.presentation(), &key.machine, &key.project_id);
    if let Some(row) = (state.box_rows.get(key)).filter(|row| row.row.muted == muted) {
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
    row.muted = muted;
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
    let worktree_count = meta.worktree_count(&owner_id);
    Some(ProjectContextInput {
        project_id: project_id.to_string(),
        title: project.title.clone(),
        path: project.path.clone().unwrap_or_default(),
        icon_data_url: overlay.and_then(|overlay| overlay.icon_data_url.clone()),
        icon_tile: overlay.and_then(|overlay| overlay.icon_tile.clone()),
        ghost_color: overlay.and_then(|overlay| overlay.ghost_color.clone()),
        discovered_icon_data_url: loaded.discovered_icon_url(project_id),
        worktree,
        repos: project.repos.iter().map(|repo| repo.name.clone()).collect(),
        extra_folders: project.extra_folders.clone(),
        missing_extra_folders: project.missing_extra_folders.clone(),
        diff_stats: inputs
            .host
            .project_diff_stats
            .get(project_id)
            .copied()
            .unwrap_or_default(),
        worktree_count,
        // `Tri` keeps "not probed" apart from "probed, no origin"; the menu tests the value for
        // truthiness, so both collapse to nothing here.
        git_provider: project.git_provider,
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
        muted: project.muted,
        muted_by_space: project.muted_by_space,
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
        added_by_agent: project.added_by_agent,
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

pub(super) fn group_key(
    plan: &GroupPlan,
    focus: &FocusKey,
    inputs: &SidebarInputs,
    thread_tallies: &HashMap<SessionKey, ThreadTally>,
    coordinator_titles: &HashMap<SessionKey, String>,
    waits_in_groups: usize,
) -> GroupKey {
    let is_active = focus.active_group_id.as_deref() == Some(plan.group_id.as_str());
    GroupKey {
        waits_in_groups,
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
        folders_expanded: inputs
            .ui
            .collapse
            .expanded_project_folders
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
                row.row.folds_threads()
                    && inputs
                        .ui
                        .collapse
                        .expanded_coordinator_older_threads
                        .contains(&row.row.sidebar_session_id)
            })
            .map(|(index, _)| index)
            .collect(),
        worker_orders: plan
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.row.is_coordinator)
            .filter_map(|(index, row)| {
                let kept = &inputs.ui.worker_order;
                Some((index, Arc::clone(kept.get(&row.row.sidebar_session_id)?)))
            })
            .collect(),
        opened_thread: match &inputs.ui.opened_last {
            OpenedLast::OnScreen => None,
            OpenedLast::Flow { session, .. } => Some(session.as_ref().and_then(|opened| {
                let mut rows = plan.rows.iter();
                rows.position(|row| row.row.key.as_ref() == Some(opened))
            })),
        },
        coordinator_threads: plan
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.row.folds_threads() || row.row.is_chief)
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
        thread_projects: plan
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| Some((index, row.row.thread_project.clone()?)))
            .collect(),
        rows_out_of_reach: plan
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| Some((index, row.row.is_out_of_reach?)))
            .collect(),
        ghostex_ai_elsewhere: plan
            .rows
            .iter()
            .flat_map(|row| row.row.ghostex_ai_elsewhere.iter().copied())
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
        lane: plan.lane.clone(),
    }
}
