//! The Unified sidebar's store half: one neutral list per machine (every Space, no filter,
//! collapse or hide), drawn with the classic rows' own snapshot builder so every card carries the
//! same menu, hover buttons and icon, then put in one list by gx-core (`unified_sidebar/`).
//!
//! Nothing here runs while the Project sidebar is selected: the lanes are dropped and the renderer
//! draws the classic list it always did. The web build compiles this file too.

use crate::app::native_sidebar::project_tile::ProjectMark;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use ghostex_gx_core::unified_sidebar::{
    UNIFIED_SAVED_STATE_KEY, UnifiedFilter, UnifiedFilterOption, UnifiedMachineInput,
    UnifiedRevealSpot, UnifiedRow, UnifiedSavedState, UnifiedShelf, UnifiedTreeLine,
    build_unified_sidebar_folded, find_unified_row, group_unified_by_tags, group_unified_sidebar,
    move_unified_project, open_unified_reveal, repo_of_project, unified_branch_line,
    unified_lane_inputs, unified_lane_menu_inputs, unified_list_settings, unified_machine_spaces,
    unified_shows_machine, unified_space_of_project, unified_space_scope, unified_tag_entries,
};
use ghostex_gx_core::{
    ChangeSummary, Core, HoverAction, LOCAL_MACHINE_ID, MachineId, MenuHost, MenuItem, ProjectKey,
    RowNesting, SessionKey, SidebarInputs, SidebarMenus, SidebarViewModel,
    unified_delete_worktree_menu,
};
use serde_json::Value;

use super::sidebar_snapshot::{
    RetiredSnapshotCache, SnapshotCache, SnapshotInput, snapshot_groups_from_view,
};
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::OlderThreadsRow;
use crate::app::native_sidebar::model::{NativeSidebarGroup, NativeSidebarSession};
use crate::app::native_sidebar::unified::model::{
    UnifiedCard, UnifiedCardLine, UnifiedGroupView, UnifiedShelfView, UnifiedSidebarSnapshot,
    UnifiedStatusGroupView, UnifiedStatusProjectView,
};

/// One machine's neutral list and the cached group/session elements built from it, so a delta on
/// another computer skips rebuilding menus and snapshots for untouched machines.
#[derive(Default)]
struct MachineLane {
    model: SidebarViewModel,
    cache: SnapshotCache,
    inputs: SidebarInputs,
    cached_groups: HashMap<String, Arc<NativeSidebarGroup>>,
    cached_sessions: HashMap<String, Arc<NativeSidebarSession>>,
    cached_session_groups: HashMap<String, String>,
    cached_hud: Option<Arc<Value>>,
    cached_menu_host: Option<MenuHost>,
    cached_populated: bool,
    /// The model's `left_out` as Flow's strips were last made with it.
    left_out: Vec<ghostex_gx_core::GroupView>,
}

#[cfg(not(ghostex_web))]
mod persist_writer {
    use std::sync::{Condvar, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use ghostex_gx_core::unified_sidebar::UNIFIED_SAVED_STATE_KEY;

    const DEBOUNCE: Duration = Duration::from_millis(250);

    #[derive(Default)]
    struct State {
        pending: Option<String>,
        flush_at: Option<Instant>,
        flush_now: bool,
        in_flight: bool,
    }

    struct Writer {
        state: Mutex<State>,
        wake: Condvar,
        drained: Condvar,
    }

    static WRITER: OnceLock<std::sync::Arc<Writer>> = OnceLock::new();

    fn writer() -> &'static Writer {
        WRITER.get_or_init(|| {
            let writer = std::sync::Arc::new(Writer {
                state: Mutex::new(State::default()),
                wake: Condvar::new(),
                drained: Condvar::new(),
            });
            let worker = std::sync::Arc::clone(&writer);
            let _ = std::thread::Builder::new()
                .name("ghostex-unified-sidebar-persist".into())
                .spawn(move || run(worker));
            writer
        })
    }

    fn run(writer: std::sync::Arc<Writer>) {
        loop {
            let payload = {
                let mut state = writer
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                loop {
                    if state.pending.is_none() {
                        state.flush_at = None;
                        state.flush_now = false;
                        writer.drained.notify_all();
                        state = writer
                            .wake
                            .wait(state)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        continue;
                    }
                    if !state.flush_now
                        && let Some(deadline) = state.flush_at
                    {
                        let left = deadline.saturating_duration_since(Instant::now());
                        if !left.is_zero() {
                            state = writer
                                .wake
                                .wait_timeout(state, left)
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .0;
                            continue;
                        }
                    }
                    state.flush_at = None;
                    state.flush_now = false;
                    state.in_flight = true;
                    break state.pending.take();
                }
            };
            if let Some(raw) = payload {
                let _ = super::super::sidebar_ui_storage::write_client_document_value(
                    UNIFIED_SAVED_STATE_KEY,
                    Some(&raw),
                );
            }
            let mut state = writer
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.in_flight = false;
            if state.pending.is_none() {
                writer.drained.notify_all();
            }
        }
    }

    pub(super) fn enqueue(raw: String) {
        let writer = writer();
        let mut state = writer
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.pending = Some(raw);
        state.flush_at = Some(Instant::now() + DEBOUNCE);
        writer.wake.notify_one();
    }

    pub(super) fn flush() {
        let Some(writer) = WRITER.get() else {
            return;
        };
        let mut state = writer
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.pending.is_none() && !state.in_flight {
            return;
        }
        state.flush_now = true;
        writer.wake.notify_one();
        let deadline = Instant::now() + Duration::from_secs(2);
        while state.pending.is_some() || state.in_flight {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = writer
                .drained
                .wait_timeout(state, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

/// Synchronously flushes any debounced Unified sidebar state write before the app exits.
#[cfg(not(ghostex_web))]
pub(crate) fn flush_unified_sidebar_write() {
    persist_writer::flush();
}

/// Retired Unified sidebar lane models and caches dropped off the UI main thread.
#[derive(Default)]
struct RetiredUnifiedDrops {
    lanes: Vec<MachineLane>,
    caches: Vec<ghostex_gx_core::RetiredSidebarCache>,
    snapshots: Vec<RetiredSnapshotCache>,
    snapshot_caches: Vec<SnapshotCache>,
    cached_groups: Vec<HashMap<String, Arc<NativeSidebarGroup>>>,
    cached_sessions: Vec<HashMap<String, Arc<NativeSidebarSession>>>,
    cached_session_groups: Vec<HashMap<String, String>>,
}

impl RetiredUnifiedDrops {
    fn is_empty(&self) -> bool {
        self.lanes.is_empty()
            && self.caches.is_empty()
            && self.snapshots.is_empty()
            && self.snapshot_caches.is_empty()
            && self.cached_groups.is_empty()
            && self.cached_sessions.is_empty()
            && self.cached_session_groups.is_empty()
    }
}

impl MachineLane {
    fn retire_cached_elements(&mut self, retired: &mut RetiredUnifiedDrops) {
        let old_groups = std::mem::take(&mut self.cached_groups);
        let old_sessions = std::mem::take(&mut self.cached_sessions);
        let old_session_groups = std::mem::take(&mut self.cached_session_groups);
        #[cfg(not(ghostex_web))]
        {
            if !old_groups.is_empty() {
                retired.cached_groups.push(old_groups);
            }
            if !old_sessions.is_empty() {
                retired.cached_sessions.push(old_sessions);
            }
            if !old_session_groups.is_empty() {
                retired.cached_session_groups.push(old_session_groups);
            }
        }
        #[cfg(ghostex_web)]
        let _ = (retired, old_groups, old_sessions, old_session_groups);
    }

    fn retire_snapshot_state(&mut self, retired: &mut RetiredUnifiedDrops) {
        self.retire_cached_elements(retired);
        let old_cache = std::mem::take(&mut self.cache);
        #[cfg(not(ghostex_web))]
        retired.snapshot_caches.push(old_cache);
        #[cfg(ghostex_web)]
        let _ = old_cache;
        self.cached_hud = None;
        self.cached_menu_host = None;
        self.cached_populated = false;
    }
}

const _: fn() = || {
    fn assert_send_static<T: Send + 'static>() {}
    assert_send_static::<RetiredUnifiedDrops>();
};

#[derive(Default)]
pub(crate) struct UnifiedSidebarHost {
    lanes: BTreeMap<MachineId, MachineLane>,
    retired_drops: RetiredUnifiedDrops,
    /// A list in `lanes` changed in the update under way.
    moved: bool,
    /// The last HUD `Arc` seen by `gx_store_read_machine_lists` while Unified sidebar is off, so
    /// Flow's strips still follow shared HUD/settings changes without building Unified snapshots.
    #[cfg(not(ghostex_web))]
    last_lanes_hud: Option<Arc<Value>>,
    /// The last machine order seen by `update_lanes` (`flow_machines` order affects `flow_list`).
    last_lane_machines: Vec<MachineId>,
    /// Flow-only settings that `flow_list` reads outside per-machine `lane.model` (which runs with
    /// `spaces_lifted` and `merge_machines = false`): `(separate_by_machine,
    /// merge_repository_copies, sidebar_spaces_enabled)`.
    last_flow_flags: Option<(bool, bool, bool)>,
    /// This window shows Ghostex Flow, whose strips keep the chats of a computer out of reach.
    keeps_out_of_reach: bool,
    /// What the header's filter bar keeps.
    pub(crate) filter: UnifiedFilter,
    /// The filter's picks, the open shelves and the folded groups, kept across restarts.
    pub(crate) saved: UnifiedSavedState,
    saved_read: bool,
    /// The order the user just dragged, until the settings fan-out brings it back (and all along
    /// on the web build, which has no settings writes).
    order_override: Option<Vec<String>>,
    /// Every repository the list knows, including what the filter and search keep off screen, for
    /// a drag to keep their places.
    all_repos: Vec<UnifiedFilterOption>,
    /// Each repository's icon as last seen, for a chip whose projects have all left the list.
    repo_icons: HashMap<String, ProjectMark>,
    /// The group the picker's launch goes to, set from the picker's pick as it launches.
    pub(crate) picker_target: Option<String>,
    /// A draft moving to another project, taken by the launch it asked for.
    pub(crate) pending_draft_move: Option<super::unified_new_session::PendingDraftMove>,
    /// The project a draft was in before "No project" moved it to Main Hub, so toggling "No
    /// project" back off returns to that project.
    pub(crate) no_project_return: Option<ghostex_gx_core::unified_sidebar::UnifiedNewSessionTarget>,
    /// True while a coordinator draft is being moved to another project (or toggled to/from Main
    /// Hub), so the newly mounted chat view inherits Coordinator mode.
    pub(crate) carry_coordinator_draft: std::cell::Cell<bool>,
    /// A project picked in Quick Access whose repository the filter is set to once the list
    /// holds it (a reopened project arrives a moment later).
    pending_project: Option<String>,
    /// The branch each card last showed, by machine and row id, for the card's third line while
    /// its branch is not known (`unified_branch_line`).
    last_branches: HashMap<(MachineId, String), String>,
    /// A reveal asked for before the list held its row (the list not built yet, or the row's computer
    /// not loaded, as when the web build opens a session from its link on load), tried again after
    /// each build until the row is there.
    pending_reveal: Option<String>,
    /// The same for a session the web build opened by its key before any list held its row.
    pending_reveal_key: Option<SessionKey>,
    /// The newest session started here, whose project joins the filter when it is revealed
    /// (`UnifiedFilter::joining`), and when it started: a later reveal lifts the filter as usual.
    new_session: Option<(SessionKey, web_time::Instant)>,
    /// The newest reveal's row and the coordinators above it when it was revealed. A computer that
    /// answers later can nest the row under a coordinator it did not have then; when its
    /// coordinators change, the reveal runs again, so the coordinators it now has unfold. A fold the
    /// user makes afterwards leaves the coordinators the same and sticks.
    reveal_watch: Option<RevealWatch>,
    /// The row the newest reveal brought on screen: listed with the coordinators above it while
    /// their other older threads stay tucked (gx-core `UnifiedFolds::reveal`). Not saved.
    reveal_target: Option<String>,
    /// The moment the booked rebuild is for, when a nested thread stops being recent or a snoozed
    /// one wakes (gx-core `UnifiedSidebarView::deadline_ms`).
    deadline_booked: Option<i64>,
    /// The order of each unfolded coordinator's threads, kept from build to build until the minute
    /// tick (worker_resort.rs).
    pub(super) worker_order: ghostex_gx_core::WorkerOrder,
}

impl UnifiedSidebarHost {
    /// The store key of a row the Unified sidebar draws, which the Project sidebar's list may not
    /// hold (a session in another Space). The web build resolves a clicked row through it; the
    /// desktop parses the row id instead.
    #[cfg_attr(not(ghostex_web), allow(dead_code))]
    pub(crate) fn session_key_for_row(&self, sidebar_session_id: &str) -> Option<SessionKey> {
        self.lanes
            .values()
            .flat_map(|lane| lane.model.view().groups.iter())
            .flat_map(|group| group.core.sessions.iter())
            .find(|session| session.row.sidebar_session_id == sidebar_session_id)
            .and_then(|session| session.row.key.clone())
    }

    /// A session was just started here (its staged row first, then the real one).
    pub(crate) fn note_new_session(&mut self, session: &SessionKey) {
        self.new_session = Some((session.clone(), web_time::Instant::now()));
    }

    /// The staged row of a new session became `real`.
    pub(crate) fn new_session_landed(&mut self, staged: &SessionKey, real: &SessionKey) {
        if self
            .new_session
            .as_ref()
            .is_some_and(|(session, _)| session == staged)
        {
            self.note_new_session(real);
        }
    }

    fn is_new_session(&self, sidebar_session_id: &str) -> bool {
        self.new_session.as_ref().is_some_and(|(session, at)| {
            at.elapsed() < NEW_SESSION_WINDOW
                && self.session_key_for_row(sidebar_session_id).as_ref() == Some(session)
        })
    }

    /// The machine list that holds the project a header action names, while the Unified sidebar
    /// is on (CDXC:Sidebar 2026-11-09 in gx-core `view_has_action_project`).
    pub(crate) fn view_holding_project(
        &self,
        group_id: &str,
    ) -> Option<&ghostex_gx_core::SidebarView> {
        self.lanes
            .values()
            .map(|lane| lane.model.view())
            .find(|view| ghostex_gx_core::view_has_action_project(view, group_id))
    }

    /// The machine list that holds a session's row, its own computer's before the copy under a
    /// coordinator on another one.
    fn view_holding_row(&self, sidebar_session_id: &str) -> Option<&ghostex_gx_core::SidebarView> {
        let holding = |borrowed: bool| {
            let mut views = self.lanes.values().map(|lane| lane.model.view());
            views.find(|view| {
                let mut rows = view.groups.iter().flat_map(|group| &group.core.sessions);
                rows.any(|session| {
                    session.row.sidebar_session_id == sidebar_session_id
                        && session.row.is_borrowed_thread() == borrowed
                })
            })
        };
        holding(false).or_else(|| holding(true))
    }

    /// The row id the Unified lists draw `key` under: a borrowed thread's copy in its coordinator's
    /// lane first, since that is the row nested under the card. The web build reveals it when it
    /// opens a session.
    #[cfg_attr(not(ghostex_web), allow(dead_code))]
    pub(crate) fn row_for_session_key(&self, key: &SessionKey) -> Option<String> {
        let rows = || {
            self.lanes
                .values()
                .flat_map(|lane| lane.model.view().groups.iter())
                .flat_map(|group| group.core.sessions.iter())
                .filter(|session| session.row.key.as_ref() == Some(key))
        };
        rows()
            .find(|session| session.row.is_borrowed_thread())
            .or_else(|| rows().next())
            .map(|session| session.row.sidebar_session_id.clone())
    }

    /// The coordinators' saved folds, with the newest reveal's target and the user's own thread.
    fn folds(&self, list_inputs: &SidebarInputs) -> ghostex_gx_core::unified_sidebar::UnifiedFolds {
        let mut folds = self.saved.folds();
        folds.opened_last = list_inputs.ui.opened_last.clone();
        folds.reveal.clone_from(&self.reveal_target);
        folds.worker_order.clone_from(&self.worker_order);
        folds
    }

    /// A Quick Access pick waiting to filter the list gives way to a filter set since.
    pub(crate) fn pending_project_clear(&mut self) {
        self.pending_project = None;
    }

    /// Reads the saved state once, the first time the list is built.
    pub(crate) fn ensure_saved_read(&mut self) {
        if self.saved_read {
            return;
        }
        self.saved_read = true;
        let raw = super::sidebar_ui_storage::read_preference_value(UNIFIED_SAVED_STATE_KEY)
            .ok()
            .flatten();
        self.saved = UnifiedSavedState::parse(raw.as_deref());
        self.filter = self.saved.filter();
    }

    /// Writes the saved state with the filter's current picks (debounced off the UI thread on
    /// desktop, flushed synchronously on quit).
    pub(crate) fn persist(&mut self) {
        self.saved.set_filter(&self.filter);
        let raw = self.saved.to_json();
        #[cfg(not(ghostex_web))]
        persist_writer::enqueue(raw);
        #[cfg(ghostex_web)]
        let _ = super::sidebar_ui_storage::write_client_document_value(
            UNIFIED_SAVED_STATE_KEY,
            Some(&raw),
        );
    }

    /// A card's right-click menu, or one of its hover buttons' submenus, from the machine list
    /// that holds the session. `None` while the Unified sidebar is off (it has no lists then) or
    /// when no list holds the row.
    ///
    /// CDXC:Sidebar 2026-10-30 WHY:
    /// User: "right clicking only works on the currently active session, doesn't work on other one". A card's menu opens as a stub that asks the store for its items (`sessionMenu`), and the store answered only from the Project sidebar's own list: the selected Space's drawn rows, without other Spaces, other machines or folded projects. Any card it did not hold got an empty answer, which closes the menu. The Unified lists hold every session, so they answer first while the Unified sidebar is on.
    pub(crate) fn row_menu(
        &self,
        core: &Core,
        menu_host: &MenuHost,
        sidebar_session_id: &str,
        action: Option<HoverAction>,
        now_ms: u64,
    ) -> Option<Vec<Value>> {
        self.row_menu_in_list(core, menu_host, sidebar_session_id, action, None, now_ms)
    }

    /// The same for a list that has other rows under it than its computer's: `below`.
    pub(crate) fn row_menu_in_list(
        &self,
        core: &Core,
        menu_host: &MenuHost,
        sidebar_session_id: &str,
        action: Option<HoverAction>,
        below: Option<Vec<Arc<ghostex_gx_core::SessionRow>>>,
        now_ms: u64,
    ) -> Option<Vec<Value>> {
        // A thread on another computer is also held, borrowed, in its coordinator's lane, inside the
        // coordinator's project: its own computer's lane comes first, so its project actions (Delete
        // Worktree) are its own project's.
        let borrowed_here = |lane: &MachineLane| {
            lane.model
                .view()
                .groups
                .iter()
                .flat_map(|group| group.core.sessions.iter())
                .any(|session| {
                    session.row.sidebar_session_id == sidebar_session_id
                        && session.row.is_borrowed_thread()
                })
        };
        let menu_from = |lane: &MachineLane| {
            let menus = SidebarMenus::new(core, lane.model.view(), &lane.inputs, menu_host, now_ms)
                .with_rows_below(below.clone());
            let items = match action {
                // A card's Snooze button opens the submenu whatever the hover strip shows.
                Some(action) => menus.row_action_submenu(sidebar_session_id, action),
                None => menus.unified_row_menu(sidebar_session_id),
            }?;
            (!items.is_empty()).then(|| items.iter().map(MenuItem::to_json).collect())
        };
        self.lanes
            .values()
            .filter(|lane| !borrowed_here(lane))
            .find_map(menu_from)
            .or_else(|| self.lanes.values().find_map(menu_from))
    }

    /// A card's Copy ID text from the machine list that holds the session, its own computer's
    /// first, as `row_menu` picks the list. `None` while the Unified sidebar is off or no list
    /// holds the row.
    pub(crate) fn row_mention(
        &self,
        core: &Core,
        menu_host: &MenuHost,
        sidebar_session_id: &str,
        now_ms: u64,
    ) -> Option<String> {
        let mention_from = |lane: &MachineLane| {
            SidebarMenus::new(core, lane.model.view(), &lane.inputs, menu_host, now_ms)
                .row_mention(sidebar_session_id)
        };
        let own = |lane: &&MachineLane| {
            !lane
                .model
                .view()
                .groups
                .iter()
                .flat_map(|group| group.core.sessions.iter())
                .any(|session| {
                    session.row.sidebar_session_id == sidebar_session_id
                        && session.row.is_borrowed_thread()
                })
        };
        self.lanes
            .values()
            .filter(own)
            .find_map(mention_from)
            .or_else(|| self.lanes.values().find_map(mention_from))
    }

    /// One focused-session menu action (Pin / Snooze / Park / Copy Link) from the Unified lane
    /// that holds the row, its own computer's first. `None` while the Unified sidebar is off or
    /// no lane holds the row.
    pub(crate) fn row_focused_action(
        &self,
        core: &Core,
        menu_host: &MenuHost,
        sidebar_session_id: &str,
        action: ghostex_gx_core::FocusedSessionMenuAction,
        now_ms: u64,
    ) -> Option<MenuItem> {
        let action_from = |lane: &MachineLane| {
            SidebarMenus::new(core, lane.model.view(), &lane.inputs, menu_host, now_ms)
                .row_focused_action(sidebar_session_id, action)
        };
        let own = |lane: &&MachineLane| {
            !lane
                .model
                .view()
                .groups
                .iter()
                .flat_map(|group| group.core.sessions.iter())
                .any(|session| {
                    session.row.sidebar_session_id == sidebar_session_id
                        && session.row.is_borrowed_thread()
                })
        };
        self.lanes
            .values()
            .filter(own)
            .find_map(action_from)
            .or_else(|| self.lanes.values().find_map(action_from))
    }

    /// A project's menu as its Project sidebar header shows it, from the machine list that holds
    /// it, with that machine's Spaces (`unified_lane_menu_inputs`).
    pub(crate) fn project_menu(
        &self,
        core: &Core,
        menu_host: &MenuHost,
        group_id: &str,
        now_ms: u64,
    ) -> Option<Vec<Value>> {
        self.lanes.values().find_map(|lane| {
            let group = lane
                .model
                .view()
                .groups
                .iter()
                .find(|group| group.core.group_id == group_id)?;
            let inputs = unified_lane_menu_inputs(&lane.inputs);
            let menus = SidebarMenus::new(core, lane.model.view(), &inputs, menu_host, now_ms);
            let mut menu = menus.project_menu(group);
            // A worktree's own menu already ends with its Delete Worktree.
            if group
                .core
                .project_context
                .as_ref()
                .is_some_and(|project| project.worktree.is_none())
            {
                menu.extend(unified_delete_worktree_menu(&self.repo_worktrees(group_id)));
            }
            Some(menu.iter().map(MenuItem::to_json).collect())
        })
    }

    /// The worktrees of the repository `group_id` is a checkout of, on every machine, as
    /// `(label, group id)` for the Delete Worktree submenu: the worktree's name, and its machine's
    /// when that is not this computer.
    fn repo_worktrees(&self, group_id: &str) -> Vec<(String, String)> {
        let Some(repo) = self
            .all_repos
            .iter()
            .find(|repo| repo.project_group_ids.iter().any(|id| id == group_id))
        else {
            return Vec::new();
        };
        let mut worktrees: Vec<(String, String)> = self
            .lanes
            .values()
            .flat_map(|lane| lane.model.view().groups.iter())
            .filter(|group| {
                repo.project_group_ids
                    .iter()
                    .any(|id| *id == group.core.group_id)
            })
            .filter_map(|group| {
                let worktree = group.core.project_context.as_ref()?.worktree.as_ref()?;
                let name = if worktree.name.is_empty() {
                    &worktree.branch
                } else {
                    &worktree.name
                };
                let label = match &group.core.remote_machine {
                    Some(remote) => format!("{name} · {}", remote.machine_name),
                    None => name.clone(),
                };
                Some((label, group.core.group_id.clone()))
            })
            .collect();
        worktrees.sort_by(|left, right| left.0.to_lowercase().cmp(&right.0.to_lowercase()));
        worktrees.dedup_by(|left, right| left.1 == right.1);
        worktrees
    }

    /// Brings every machine's list up to date with `changes`, and notes whether any of them moved
    /// or a machine came or went. Ghostex Flow's strips are worked out from these too (flow_lanes.rs).
    ///
    /// CDXC:Sidebar 2026-12-28 WHY:
    /// When the Unified sidebar is off (`snapshots` is `None`), Ghostex Flow reads only `lane_views()`
    /// (`lane.model.view()` + `left_out()`) and Gx Air reads `machine_groups()` plus lazy right-click
    /// menus (`machine_group_menu`). Building `SidebarMenus` + `snapshot_groups_from_view` across all
    /// Spaces and machines (600+ projects, 2,500+ chats) and dropping `cached_groups` on the UI thread
    /// caused multi-second startup freezes in Flow mode (W127). Snapshot elements are therefore built
    /// only when Unified sidebar is active, and replaced maps are retired off the UI thread.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update_lanes(
        &mut self,
        core: &Core,
        list_inputs: &SidebarInputs,
        machines: &[(MachineId, String)],
        changes: &ChangeSummary,
        snapshots: Option<(&MenuHost, &Arc<Value>)>,
        now_ms: u64,
    ) {
        let known = self.lanes.len();
        let removed_keys: Vec<MachineId> = self
            .lanes
            .keys()
            .filter(|machine| !machines.iter().any(|(id, _)| id == *machine))
            .cloned()
            .collect();
        for key in removed_keys {
            if let Some(lane) = self.lanes.remove(&key) {
                self.retired_drops.lanes.push(lane);
            }
        }
        let mut moved = self.lanes.len() != known;
        if self.last_lane_machines.len() != machines.len()
            || self
                .last_lane_machines
                .iter()
                .zip(machines)
                .any(|(previous, (current, _))| previous != current)
        {
            self.last_lane_machines = machines.iter().map(|(id, _)| id.clone()).collect();
            moved = true;
        }
        let flow_flags = (
            list_inputs.settings.separate_by_machine,
            list_inputs.settings.merge_repository_copies,
            list_inputs.settings.sidebar_spaces_enabled,
        );
        if self.last_flow_flags != Some(flow_flags) {
            self.last_flow_flags = Some(flow_flags);
            moved = true;
        }
        if changes.side_state.spaces || changes.side_state.project_collections {
            moved = true;
        }

        for (machine, _) in machines {
            let lane = self.lanes.entry(machine.clone()).or_default();
            let next_inputs = unified_lane_inputs(list_inputs, machine);
            let settings_moved = lane.inputs.settings != next_inputs.settings;
            lane.inputs = next_inputs;
            let machine_changes = changes.for_machine(machine);
            let (model_changed, retired) =
                lane.model
                    .update_deferring_drops(core, &lane.inputs, &machine_changes, now_ms);
            if !retired.is_empty() {
                self.retired_drops.caches.push(retired);
            }
            if model_changed {
                moved = true;
            }
            // What nothing lists still has its strips.
            if lane.left_out != lane.model.left_out() {
                lane.left_out = lane.model.left_out().to_vec();
                moved = true;
            }
            let Some((menu_host, hud)) = snapshots else {
                if lane.cached_populated
                    || !lane.cached_groups.is_empty()
                    || !lane.cached_sessions.is_empty()
                {
                    lane.retire_snapshot_state(&mut self.retired_drops);
                }
                continue;
            };
            let carry_same = lane.cached_populated
                && lane
                    .cached_hud
                    .as_ref()
                    .is_some_and(|cached| Arc::ptr_eq(cached, hud))
                && lane.cached_menu_host.as_ref() == Some(menu_host);
            let menu_inputs_moved = machine_changes.side_state.custom_session_tags
                || machine_changes.side_state.project_collections
                || machine_changes.side_state.spaces
                || !machine_changes.machines_reloaded.is_empty()
                || settings_moved;
            if !model_changed && carry_same && !menu_inputs_moved {
                continue;
            }
            moved = true;
            let menus = SidebarMenus::new(core, lane.model.view(), &lane.inputs, menu_host, now_ms);
            let (snapshot_groups, retired_snapshot) = snapshot_groups_from_view(
                lane.model.view(),
                &SnapshotInput {
                    menus: &menus,
                    hud,
                    rename_request: None,
                    reveal_request: None,
                    search_shortcut: None,
                    commands_shortcut: None,
                    settings: &lane.inputs.settings,
                    hidden_items: &lane.inputs.ui.hidden_items,
                    host: menu_host,
                    collapsed_groups: &lane.inputs.ui.collapse.collapsed_groups,
                    show_hidden: lane.inputs.ui.show_hidden,
                    selected_tag_filters: &lane.inputs.ui.selected_tag_filters,
                    now_ms,
                },
                &mut lane.cache,
            );
            if let Some(retired) = retired_snapshot {
                self.retired_drops.snapshots.push(retired);
            }
            lane.retire_cached_elements(&mut self.retired_drops);
            for mut group in snapshot_groups {
                for session in &group.sessions {
                    lane.cached_sessions
                        .insert(session.session_id.clone(), session.clone());
                    lane.cached_session_groups
                        .insert(session.session_id.clone(), group.group_id.clone());
                }
                // A card never draws its group's other rows.
                group.sessions = Vec::new();
                lane.cached_groups
                    .insert(group.group_id.clone(), Arc::new(group));
            }
            lane.cached_hud = Some(Arc::clone(hud));
            lane.cached_menu_host = Some(menu_host.clone());
            lane.cached_populated = true;
        }
        self.moved |= moved;
    }

    /// Every machine's list and what it leaves out, for Ghostex Flow's strips (flow_lanes.rs).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(super) fn lane_views(
        &self,
    ) -> impl Iterator<Item = ghostex_gx_core::flow_lanes::FlowView<'_>> {
        self.lanes.iter().map(|(machine, lane)| {
            let model = &lane.model;
            (machine, model.view(), Some(model.left_out()))
        })
    }

    /// Every computer's projects with all their chats, for Gx Air's sidebar (app/gx_air/).
    #[cfg(not(ghostex_web))]
    pub(crate) fn machine_groups(
        &self,
    ) -> impl Iterator<
        Item = (
            &ghostex_gx_core::GroupCore,
            Vec<&ghostex_gx_core::SessionRow>,
        ),
    > {
        self.lanes
            .values()
            .flat_map(|lane| lane.model.built_groups())
    }

    /// The projects the user hid, alone or with their project group; none while Show Hidden is on.
    #[cfg(not(ghostex_web))]
    pub(crate) fn hidden_machine_groups(&self) -> HashSet<&str> {
        let hidden = self.lanes.values().flat_map(|lane| {
            let alone = lane.model.left_out().iter();
            let alone = alone.map(|group| group.core.group_id.as_str());
            let grouped = &lane.model.view().hidden_collection_group_ids;
            alone.chain(grouped.iter().map(String::as_str))
        });
        hidden.collect()
    }

    /// Whether any machine lane currently lists `group_id`.
    #[cfg(not(ghostex_web))]
    pub(crate) fn has_machine_group(&self, group_id: &str) -> bool {
        self.lanes
            .values()
            .any(|lane| lane.model.view().group(group_id).is_some())
    }

    /// The menu of a project as its own computer's list has it. Reuses the cached Unified snapshot
    /// when populated, otherwise builds the single group's menu on demand from its lane.
    #[cfg(not(ghostex_web))]
    pub(crate) fn machine_group_menu(
        &self,
        core: &Core,
        menu_host: &MenuHost,
        group_id: &str,
        now_ms: u64,
    ) -> Option<Value> {
        if let Some(menu) = self.lanes.values().find_map(|lane| {
            lane.cached_groups
                .get(group_id)
                .map(|group| group.menu.as_ref().clone())
        }) {
            return Some(menu);
        }
        self.lanes.values().find_map(|lane| {
            let group = lane.model.view().group(group_id)?;
            let menus = SidebarMenus::new(core, lane.model.view(), &lane.inputs, menu_host, now_ms);
            Some(ghostex_gx_core::menu_to_json(&menus.project_menu(group)))
        })
    }

    /// Brings every machine's list up to date with `changes` and builds the Unified list.
    #[allow(clippy::too_many_arguments)]
    fn update(
        &mut self,
        core: &Core,
        list_inputs: &SidebarInputs,
        changes: &ChangeSummary,
        menu_host: &MenuHost,
        hud: &Arc<Value>,
        now_ms: u64,
    ) -> UnifiedSidebarSnapshot {
        self.ensure_saved_read();
        #[cfg(not(ghostex_web))]
        {
            self.last_lanes_hud = None;
        }
        let store = core.presentation();
        let machines = unified_machines(core, list_inputs);
        // With the ones out of reach, whose chats Ghostex Flow keeps in their strips.
        let all = match self.keeps_out_of_reach {
            true => flow_machines(core, list_inputs),
            false => machines.clone(),
        };
        self.update_lanes(
            core,
            list_inputs,
            &all,
            changes,
            Some((menu_host, hud)),
            now_ms,
        );

        if let Some(project_id) = self.pending_project.clone() {
            let views: Vec<&ghostex_gx_core::SidebarView> = machines
                .iter()
                .filter_map(|(machine, _)| Some(self.lanes.get(machine)?.model.view()))
                .collect();
            let repo = repo_of_project(&views, &project_id);
            if let Some(repo) = repo {
                self.filter = UnifiedFilter {
                    repos: [repo.key].into(),
                    query: std::mem::take(&mut self.filter.query),
                    ..UnifiedFilter::default()
                };
                self.pending_project = None;
                self.persist();
            }
        }
        let inputs: Vec<UnifiedMachineInput<'_>> = machines
            .iter()
            .filter_map(|(machine, label)| {
                Some(UnifiedMachineInput {
                    machine: machine.clone(),
                    label: label.clone(),
                    view: self.lanes.get(machine)?.model.view(),
                    spaces: unified_machine_spaces(store, list_inputs, machine),
                })
            })
            .collect();
        let by_tags = list_inputs.settings.group_sessions_by_tags;
        let settings = unified_list_settings(list_inputs);
        let has_projects = inputs.iter().any(|input| !input.view.groups.is_empty());
        let scope = unified_space_scope(store, list_inputs);
        // A computer without Spaces is in every Space unscoped, so its cards keep their icons.
        let lanes_without_icons: HashSet<MachineId> = inputs
            .iter()
            .filter(|input| input.spaces.is_some())
            .filter(|input| {
                scope
                    .as_ref()
                    .is_some_and(|scope| scope.hides_project_icons_of(&input.machine))
            })
            .map(|input| input.machine.clone())
            .collect();
        let folds = self.folds(list_inputs);
        let mut view = build_unified_sidebar_folded(
            &inputs,
            settings,
            &self.filter,
            scope.as_ref(),
            &folds,
            now_ms,
        );
        // A restored pick of what is hidden or away narrows nothing (`UnifiedFilter::within`), nor
        // does a Space pick of the machine the Space row scopes.
        let filter = self.filter.within(&view.options);
        if filter != self.filter {
            view = build_unified_sidebar_folded(
                &inputs,
                settings,
                &filter,
                scope.as_ref(),
                &folds,
                now_ms,
            );
        }
        self.worker_order = std::mem::take(&mut view.worker_order);
        if let Some(watch) = self.reveal_watch.as_mut() {
            let ancestors = find_unified_row(&view, &watch.row_id).map(|found| found.ancestors);
            if let Some(ancestors) = ancestors.filter(|ancestors| *ancestors != watch.ancestors) {
                // Only coordinators to unfold call for a new reveal; a row that lost its
                // coordinator is a card again and needs nothing.
                watch.changed = !ancestors.is_empty();
                watch.ancestors = ancestors;
            }
        }
        self.all_repos.clone_from(&view.options.repos);
        let repo_menu_groups = repo_menu_groups(&view.options.repos, &self.lanes);
        // One icon per repository, from the project gx-core picks for it (unified_sidebar/repo_icon.rs).
        let icons: HashMap<String, ProjectMark> = view
            .repo_icons
            .iter()
            .filter_map(|(key, (machine, group_id))| {
                let group = self.lanes.get(machine)?.cached_groups.get(group_id)?;
                let mut icon = ProjectMark::of_context(group.project_context.as_ref())?;
                if let ProjectMark::Tile(tile) = &mut icon {
                    // The project's own letter, not the first one of the repository's name.
                    tile.letter = Some(tile.letter_for(&group.title));
                }
                Some((key.clone(), icon))
            })
            .collect();
        for repo in &view.options.repos {
            match icons.get(&repo.key) {
                Some(icon) => self.repo_icons.insert(repo.key.clone(), icon.clone()),
                None => self.repo_icons.remove(&repo.key),
            };
        }
        let repo_icons = filter
            .repos
            .iter()
            .filter_map(|key| Some((key.clone(), self.repo_icons.get(key)?.clone())))
            .collect();
        if self
            .order_override
            .as_ref()
            .is_some_and(|order| *order == list_inputs.settings.unified_project_order)
        {
            self.order_override = None;
        }
        let order = self
            .order_override
            .as_ref()
            .unwrap_or(&list_inputs.settings.unified_project_order);
        // Group by Project's own groups are drawn only while Group sessions by tags is off; while
        // it is on, its projects are headings inside each status group.
        let grouped = list_inputs.settings.unified_group_by_project && !by_tags;
        let project_groups = if grouped {
            group_unified_sidebar(&view, order)
        } else {
            Vec::new()
        };
        for row in view
            .drafts
            .iter()
            .chain(&view.pinned)
            .chain(&view.active)
            .chain(&view.working)
            .chain(&view.snoozed)
            .chain(&view.parked)
            .flat_map(UnifiedRow::rows_in_tree)
        {
            if let Some(branch) = &row.session.row.menu_facts.branch {
                self.last_branches.insert(
                    (
                        row.machine.clone(),
                        row.session.row.sidebar_session_id.clone(),
                    ),
                    branch.clone(),
                );
            }
        }
        let last_branches = &self.last_branches;
        // Every computer's name and id (its icon is drawn from the id, gx-core
        // computer_icons.rs), from the machine tabs the host builds.
        let chips: HashMap<MachineId, (String, String)> = list_inputs
            .host
            .machines
            .iter()
            .map(|tab| {
                let machine = if tab.machine_id == LOCAL_MACHINE_ID {
                    MachineId::Local
                } else {
                    MachineId::Remote(tab.machine_id.clone())
                };
                let name = if machine.is_local() {
                    super::machine_short_names::local_computer_name()
                } else {
                    tab.label.clone()
                };
                (machine, (name, tab.machine_id.clone()))
            })
            .collect();
        let lanes = &self.lanes;
        let base = |row: &UnifiedRow, nesting: RowNesting| -> Option<UnifiedCard> {
            let branch_line = unified_branch_line(
                row,
                last_branches
                    .get(&(
                        row.machine.clone(),
                        row.session.row.sidebar_session_id.clone(),
                    ))
                    .map(String::as_str),
            );
            // The drawn row lives in the lane that holds it: a borrowed thread's is its
            // coordinator's computer (gx-core `UnifiedRow::lane`).
            let session = lanes
                .get(&row.lane)
                .and_then(|lane| {
                    lane.cached_sessions
                        .get(&row.session.row.sidebar_session_id)
                })?
                .clone();
            Some(UnifiedCard {
                session: with_unified_nesting(&session, row, &nesting),
                row: row.session.row.clone(),
                repo_icon: icons.get(&row.repo.key).cloned(),
                repo_key: row.repo.key.clone(),
                repo_label: row.repo.label.clone(),
                status: row.status,
                branch_line,
                in_group: grouped && row.shelf != UnifiedShelf::Drafts,
                hide_project_icon: lanes_without_icons.contains(&row.lane),
                crew: row.crew.clone(),
                lines: Vec::new(),
                statuses_below: Vec::new(),
            })
        };
        let card = |row: &UnifiedRow| -> Option<UnifiedCard> {
            let mut top = base(row, row.card_nesting())?;
            top.lines = row
                .drawn_lines()
                .into_iter()
                .filter_map(|line| match line {
                    UnifiedTreeLine::Thread {
                        row: thread,
                        nesting,
                    } => {
                        let lane = lanes.get(&thread.lane)?;
                        let group_id = lane
                            .cached_session_groups
                            .get(&thread.session.row.sidebar_session_id)?;
                        Some(UnifiedCardLine::Thread {
                            card: Box::new(base(thread, nesting)?),
                            group: lane.cached_groups.get(group_id)?.clone(),
                        })
                    }
                    UnifiedTreeLine::Older {
                        coordinator,
                        nesting,
                    } => {
                        let crew = coordinator.crew.as_ref()?;
                        if !crew.older_row {
                            return None;
                        }
                        Some(UnifiedCardLine::Older(OlderThreadsRow {
                            coordinator: coordinator.session.row.sidebar_session_id.clone(),
                            unified_key: Some(crew.key.clone()),
                            depth: f32::from(nesting.depth),
                            count: u64::from(crew.older),
                            shown: crew.older_shown,
                            passing_lines: u64::from(nesting.passing_lines_below()),
                            finished: u64::from(crew.finished),
                            subworkers: crew.older_are_subworkers,
                        }))
                    }
                })
                .collect();
            top.statuses_below = row
                .rows_in_tree()
                .into_iter()
                .skip(1)
                .filter_map(|below| below.status)
                .collect();
            Some(top)
        };
        let shelves_of = |working: Vec<UnifiedRow>,
                          snoozed: Vec<UnifiedRow>,
                          parked: Vec<UnifiedRow>|
         -> Vec<UnifiedShelfView> {
            [
                (UnifiedShelf::Working, working),
                (UnifiedShelf::Snoozed, snoozed),
                (UnifiedShelf::Parked, parked),
            ]
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(shelf, rows)| UnifiedShelfView {
                shelf,
                cards: Arc::new(rows.iter().filter_map(card).collect()),
            })
            .collect()
        };
        let groups = project_groups
            .into_iter()
            .map(|group| {
                let count = group.count();
                // The computers whose projects make up the repository, in the tabs' order.
                let mut machines: Vec<MachineId> = view
                    .options
                    .repos
                    .iter()
                    .find(|option| option.key == group.repo_key)
                    .map(|option| {
                        option
                            .project_group_ids
                            .iter()
                            .filter_map(|id| ProjectKey::parse_sidebar_group_id(id))
                            .map(|project| project.machine)
                            .collect()
                    })
                    .unwrap_or_default();
                machines.sort_by_key(|machine| {
                    list_inputs.host.machines.iter().position(|tab| {
                        machine.remote_id().unwrap_or(LOCAL_MACHINE_ID) == tab.machine_id
                    })
                });
                machines.dedup();
                let named =
                    machines.len() > 1 || machines.iter().any(|machine| !machine.is_local());
                let machines = machines
                    .iter()
                    .filter(|_| named)
                    .filter_map(|machine| chips.get(machine).cloned())
                    .collect();
                let cards: Vec<UnifiedCard> = group
                    .pinned
                    .iter()
                    .chain(&group.active)
                    .filter_map(card)
                    .collect();
                let icon = icons
                    .get(&group.repo_key)
                    .filter(|_| group.passing)
                    .cloned();
                UnifiedGroupView {
                    machines,
                    swiped_to: view.passing.contains(&group.repo_key),
                    repo_key: group.repo_key,
                    label: group.label,
                    cards: Arc::new(cards),
                    shelves: shelves_of(group.working, group.snoozed, group.parked),
                    count,
                    passing: group.passing,
                    icon,
                }
            })
            .collect();
        let drafts = view.drafts.iter().filter_map(card).collect();
        let (pinned, status_groups, ungrouped) = if by_tags {
            let entries = unified_tag_entries(store, &list_inputs.settings);
            let nested = list_inputs.settings.unified_group_by_project;
            let by =
                group_unified_by_tags(&view.active, &entries, &view.options.repos, order, nested);
            let status_groups = by
                .groups
                .into_iter()
                .map(|group| {
                    let count = group.cards.len();
                    let mut cards = Vec::new();
                    let mut projects: Vec<UnifiedStatusProjectView> = Vec::new();
                    for row in group.cards {
                        let Some(mut drawn) = card(row) else {
                            continue;
                        };
                        if !nested {
                            cards.push(drawn);
                            continue;
                        }
                        // Under its project's heading, which names the project.
                        drawn.in_group = true;
                        match projects.last_mut() {
                            Some(project) if project.repo_key == row.repo.key => {
                                Arc::make_mut(&mut project.cards).push(drawn);
                            }
                            _ => projects.push(UnifiedStatusProjectView {
                                repo_key: row.repo.key.clone(),
                                label: row.repo.label.clone(),
                                cards: Arc::new(vec![drawn]),
                            }),
                        }
                    }
                    UnifiedStatusGroupView {
                        head: group.head,
                        count,
                        cards: Arc::new(cards),
                        projects,
                    }
                })
                .collect();
            (
                view.pinned.iter().filter_map(card).collect(),
                status_groups,
                by.fallback.into_iter().filter_map(card).collect(),
            )
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        let (list, shelves) = if grouped {
            (Vec::new(), Vec::new())
        } else if by_tags {
            // No Moving section while grouping (gx-core `unified_grouping_settings`).
            (
                Vec::new(),
                shelves_of(Vec::new(), view.snoozed, view.parked),
            )
        } else {
            (
                view.pinned
                    .iter()
                    .chain(&view.active)
                    .filter_map(card)
                    .collect(),
                shelves_of(view.working, view.snoozed, view.parked),
            )
        };
        UnifiedSidebarSnapshot {
            drafts: Arc::new(drafts),
            list: Arc::new(list),
            shelves,
            groups,
            pinned: Arc::new(pinned),
            status_groups,
            ungrouped: Arc::new(ungrouped),
            options: view.options,
            filter,
            total: view.total,
            has_projects,
            repo_icons,
            repo_menu_groups,
            space_menu_machine: list_inputs.ui.selected_machine_id.clone(),
            space: scope.map(|scope| scope.label),
            deadline_ms: view.deadline_ms,
        }
    }
}

/// This computer always, then every connected machine the host feeds into the store, under the
/// names their tabs carry.
pub(super) fn unified_machines(
    core: &Core,
    list_inputs: &SidebarInputs,
) -> Vec<(MachineId, String)> {
    // A computer that is not connected gives no cards.
    machines_that(list_inputs, |machine| {
        unified_shows_machine(core.presentation(), machine)
    })
}

/// The machines whose chats Ghostex Flow lists.
///
/// CDXC:Islands 2026-12-24 DECISION: User (Q98) picked "Keep them, faded, as in Classic" for the chats of a computer that is not connected. So Flow lists the last chats it knew there, faded, and nothing they said last counts as running or waiting. The Unified list leaves them out (CDXC:Sidebar 2026-11-05 in gx-core unified_sidebar/machines.rs), which Flow did too until then.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(super) fn flow_machines(core: &Core, list_inputs: &SidebarInputs) -> Vec<(MachineId, String)> {
    machines_that(list_inputs, |machine| {
        core.presentation().loaded(machine).is_some()
    })
}

fn machines_that(
    list_inputs: &SidebarInputs,
    shows: impl Fn(&MachineId) -> bool,
) -> Vec<(MachineId, String)> {
    let mut machines: Vec<(MachineId, String)> = vec![(MachineId::Local, "Local".to_string())];
    for tab in &list_inputs.host.machines {
        if tab.machine_id == LOCAL_MACHINE_ID {
            machines[0].1.clone_from(&tab.label);
            continue;
        }
        let machine = MachineId::Remote(tab.machine_id.clone());
        if tab.fed && !tab.this_computer && shows(&machine) {
            machines.push((machine, tab.label.clone()));
        }
    }
    machines
}

/// Where the drawn list has the card of `sidebar_session_id`: Drafts, the list, a shelf, or a
/// project group and a shelf inside it.
fn drawn_reveal_spot(
    snapshot: &UnifiedSidebarSnapshot,
    sidebar_session_id: &str,
) -> Option<UnifiedRevealSpot> {
    // A thread drawn under its card counts: its coordinators are open already.
    let holds = |cards: &[UnifiedCard]| {
        cards.iter().any(|card| {
            card.session.session_id == sidebar_session_id
                || card.lines.iter().any(|line| {
                    matches!(line, UnifiedCardLine::Thread { card, .. }
                        if card.session.session_id == sidebar_session_id)
                })
        })
    };
    let spot = |shelf, repo_key: &str| UnifiedRevealSpot {
        shelf,
        repo_key: repo_key.to_string(),
        ancestors: Vec::new(),
    };
    if holds(&snapshot.drafts) {
        return Some(spot(UnifiedShelf::Drafts, ""));
    }
    if holds(&snapshot.list)
        || holds(&snapshot.ungrouped)
        || snapshot.status_groups.iter().any(|group| {
            holds(&group.cards) || group.projects.iter().any(|project| holds(&project.cards))
        })
    {
        return Some(spot(UnifiedShelf::Active, ""));
    }
    if holds(&snapshot.pinned) {
        return Some(spot(UnifiedShelf::Pinned, ""));
    }
    if let Some(shelf) = snapshot.shelves.iter().find(|shelf| holds(&shelf.cards)) {
        return Some(spot(shelf.shelf, ""));
    }
    snapshot.groups.iter().find_map(|group| {
        if holds(&group.cards) {
            return Some(spot(UnifiedShelf::Active, &group.repo_key));
        }
        let shelf = group.shelves.iter().find(|shelf| holds(&shelf.cards))?;
        Some(spot(shelf.shelf, &group.repo_key))
    })
}

/// Whether the drawn list has the card of `sidebar_session_id`, or its row under a card.
pub(crate) fn unified_list_has(
    snapshot: &UnifiedSidebarSnapshot,
    sidebar_session_id: &str,
) -> bool {
    drawn_reveal_spot(snapshot, sidebar_session_id).is_some()
}

/// How long after its start a session is revealed as a new one (as `CREATED_ATTACH_WINDOW` in
/// create/focus_created.rs).
const NEW_SESSION_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);

/// The newest reveal's row (`UnifiedSidebarHost::reveal_watch`).
struct RevealWatch {
    row_id: String,
    /// Its coordinators, outermost first, as the newest build had them.
    ancestors: Vec<String>,
    /// A build found different coordinators above it: reveal it again.
    changed: bool,
}

/// What a reveal opens for a row the drawn list does not show.
struct HiddenReveal {
    spot: UnifiedRevealSpot,
    /// The filter that lets it through, when the current one leaves it out.
    filter: Option<UnifiedFilter>,
    /// The row waits behind its coordinator's older-threads row, so it is listed as the reveal's
    /// target rather than listing every older thread.
    older: bool,
}

impl UnifiedSidebarHost {
    /// The coordinators above `sidebar_session_id` in the list with nothing filtering, outermost
    /// first; empty for a card or a row the list does not hold.
    fn ancestry(
        &self,
        core: &Core,
        list_inputs: &SidebarInputs,
        sidebar_session_id: &str,
        now_ms: u64,
    ) -> Vec<String> {
        let machines = unified_machines(core, list_inputs);
        let inputs: Vec<UnifiedMachineInput<'_>> = machines
            .iter()
            .filter_map(|(machine, label)| {
                Some(UnifiedMachineInput {
                    machine: machine.clone(),
                    label: label.clone(),
                    view: self.lanes.get(machine)?.model.view(),
                    spaces: unified_machine_spaces(core.presentation(), list_inputs, machine),
                })
            })
            .collect();
        let view = build_unified_sidebar_folded(
            &inputs,
            unified_list_settings(list_inputs),
            &UnifiedFilter::default(),
            unified_space_scope(core.presentation(), list_inputs).as_ref(),
            &self.folds(list_inputs),
            now_ms,
        );
        find_unified_row(&view, sidebar_session_id)
            .map(|found| found.ancestors)
            .unwrap_or_default()
    }

    /// Where a row the drawn list does not show would sit: a thread inside a folded coordinator,
    /// behind an older-threads row, or a card or thread the filter leaves out (lifted with
    /// `UnifiedFilter::admitting`, or joined with `UnifiedFilter::joining` when it is new). It builds the list again with the current filter and, when
    /// that does not hold the row, with nothing filtering, which a reveal pays only when the drawn
    /// list does not draw the row.
    fn hidden_reveal(
        &self,
        core: &Core,
        list_inputs: &SidebarInputs,
        sidebar_session_id: &str,
        now_ms: u64,
    ) -> Option<HiddenReveal> {
        let machines = unified_machines(core, list_inputs);
        let inputs: Vec<UnifiedMachineInput<'_>> = machines
            .iter()
            .filter_map(|(machine, label)| {
                Some(UnifiedMachineInput {
                    machine: machine.clone(),
                    label: label.clone(),
                    view: self.lanes.get(machine)?.model.view(),
                    spaces: unified_machine_spaces(core.presentation(), list_inputs, machine),
                })
            })
            .collect();
        // Inside the active Space: a card of another Space is fetched by the Space switch, not by
        // lifting the filter.
        let scope = unified_space_scope(core.presentation(), list_inputs);
        let folds = self.folds(list_inputs);
        let build = |filter: &UnifiedFilter| {
            build_unified_sidebar_folded(
                &inputs,
                unified_list_settings(list_inputs),
                filter,
                scope.as_ref(),
                &folds,
                now_ms,
            )
        };
        let reveal = |view: &ghostex_gx_core::unified_sidebar::UnifiedSidebarView| {
            let found = find_unified_row(view, sidebar_session_id)?;
            // A thread the filter keeps only for a sibling's sake is shown once the filter lets
            // it through too.
            let filter = if self.is_new_session(sidebar_session_id) {
                self.filter.joining(found.row)
            } else {
                self.filter.admitting(found.row)
            };
            Some(HiddenReveal {
                spot: found.reveal_spot(),
                filter,
                older: !found.row.shown,
            })
        };
        reveal(&build(&self.filter)).or_else(|| {
            if self.filter.keeps_everything() {
                return None;
            }
            reveal(&build(&UnifiedFilter::default()))
        })
    }
}

impl UnifiedSidebarHost {
    /// The Space to switch the Space row to so a session just started in `project_id` on
    /// `machine_id` is in the scoped list, with the section key that selection is stored under;
    /// `None` when it already is or nothing scopes that machine.
    ///
    /// CDXC:Spaces 2026-11-05 DECISION:
    /// A session started from the New thread picker, or a draft moved with the tray's project chip, can land in a project of another Space, and a draft out of the scoped list is a draft you can't see. Its project's Space becomes the active one, as a new session in a filtered-out project adds its chip (`widen_filter_for_new_session`). It is a plain selection, not the Space switch's restore, which would focus that Space's last session over the new one.
    pub(crate) fn space_for_new_session(
        &self,
        core: &Core,
        list_inputs: &SidebarInputs,
        machine_id: &str,
        project_id: &str,
    ) -> Option<(String, String)> {
        let scope = unified_space_scope(core.presentation(), list_inputs)?;
        // Active projects lists a project the moment a session starts in it, so it stays.
        if scope.is_active_projects() {
            return None;
        }
        let machine = match machine_id {
            LOCAL_MACHINE_ID => MachineId::Local,
            remote => MachineId::Remote(remote.to_string()),
        };
        // In the one list the Space scopes every machine (gx-core `UnifiedSpaceScope::every_machine`).
        if !scope.every_machine && scope.machine != machine {
            return None;
        }
        let spaces = unified_machine_spaces(core.presentation(), list_inputs, &machine)?;
        let view = self.lanes.get(&machine)?.model.view();
        let space_id = unified_space_of_project(view, &spaces, project_id)?;
        (space_id != scope.space_id).then(|| (list_inputs.ui.section_key(), space_id))
    }
}

impl GhostexGpuiApp {
    /// The list moved: the Unified sidebar follows, and the strips of Ghostex Flow, which read the
    /// same list of every computer (flow_lanes.rs). `changes` is what the store changed since the
    /// previous call.
    pub(crate) fn gx_store_unified_sidebar_changed(
        &mut self,
        changes: &ChangeSummary,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store.unified_sidebar.moved = false;
        #[cfg(not(ghostex_web))]
        {
            self.gx_store.unified_sidebar.keeps_out_of_reach =
                self.islands_on() || self.gx_air_on();
        }
        self.gx_store_rebuild_unified_sidebar(changes, cx);
        #[cfg(not(ghostex_web))]
        {
            self.gx_store_read_machine_lists(changes, cx);
            let moved = self.gx_store.unified_sidebar.moved;
            self.gx_store_flow_strips_changed(moved, changes, cx);
            self.gx_air_list_changed(cx);
        }
    }

    /// Brings the lists of the computers up to date for Ghostex Flow and Gx Air while the Unified sidebar,
    /// which does that itself, is not the one selected.
    #[cfg(not(ghostex_web))]
    fn gx_store_read_machine_lists(
        &mut self,
        changes: &ChangeSummary,
        cx: &mut gpui::Context<Self>,
    ) {
        let settings = &self.gx_store.sidebar_list.last_inputs.settings;
        if settings.unified_sidebar {
            return;
        }
        if !(self.islands_on() || self.gx_air_on()) {
            // Nobody reads them now, so they would miss what changes until somebody does again.
            self.gx_store_clear_unified_lanes(cx);
            return;
        }
        let Some(hud) = self.gx_store_sidebar_hud() else {
            self.gx_store_clear_unified_lanes(cx);
            return;
        };
        let store = &mut self.gx_store;
        let inputs = &store.sidebar_list.last_inputs;
        let machines = flow_machines(&store.core, inputs);
        store.unified_sidebar.update_lanes(
            &store.core,
            inputs,
            &machines,
            changes,
            None,
            super::host::now_ms(),
        );
        // Preserve Flow strip updates when shared HUD values change without building Unified
        // snapshots.
        let hud_changed = store
            .unified_sidebar
            .last_lanes_hud
            .as_ref()
            .is_none_or(|previous| !Arc::ptr_eq(previous, &hud));
        if hud_changed {
            store.unified_sidebar.last_lanes_hud = Some(hud);
            store.unified_sidebar.moved = true;
        }
        self.gx_store_flush_unified_retired_drops(cx);
    }

    fn gx_store_clear_unified_lanes(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.gx_store.unified_sidebar.lanes.is_empty() {
            let old_lanes = std::mem::take(&mut self.gx_store.unified_sidebar.lanes);
            self.gx_store
                .unified_sidebar
                .retired_drops
                .lanes
                .extend(old_lanes.into_values());
        }
        #[cfg(not(ghostex_web))]
        {
            self.gx_store.unified_sidebar.last_lanes_hud = None;
        }
        self.gx_store.unified_sidebar.last_lane_machines.clear();
        self.gx_store.unified_sidebar.last_flow_flags = None;
        self.gx_store_flush_unified_retired_drops(cx);
    }

    fn gx_store_flush_unified_retired_drops(&mut self, cx: &mut gpui::Context<Self>) {
        if self.gx_store.unified_sidebar.retired_drops.is_empty() {
            return;
        }
        let retired = std::mem::take(&mut self.gx_store.unified_sidebar.retired_drops);
        cx.background_executor()
            .spawn(async move {
                drop(retired);
            })
            .detach();
    }

    /// Rebuilds the Unified sidebar when it is the one selected, or lets it go when it is not.
    fn gx_store_rebuild_unified_sidebar(
        &mut self,
        changes: &ChangeSummary,
        cx: &mut gpui::Context<Self>,
    ) {
        // Read with the Project sidebar selected too: the tray's project chip reads and writes it.
        self.gx_store.unified_sidebar.ensure_saved_read();
        if !self
            .gx_store
            .sidebar_list
            .last_inputs
            .settings
            .unified_sidebar
        {
            // The Project sidebar reveals its own rows.
            self.gx_store.unified_sidebar.pending_reveal = None;
            self.gx_store.unified_sidebar.pending_reveal_key = None;
            self.gx_store.unified_sidebar.reveal_watch = None;
            if self.native_sidebar.unified.is_some() {
                self.gx_store_clear_unified_lanes(cx);
                let old_snapshot = self.native_sidebar.unified.take();
                if let Some(old_snapshot) = old_snapshot {
                    cx.background_executor()
                        .spawn(async move {
                            drop(old_snapshot);
                        })
                        .detach();
                }
                cx.notify();
            }
            return;
        }
        // Without the HUD nothing can be drawn, and the lanes would miss this change: they start
        // over once it is back.
        let Some(hud) = self.gx_store_sidebar_hud() else {
            self.gx_store_clear_unified_lanes(cx);
            return;
        };
        let menu_host = self.gx_store_menu_host();
        let now_ms = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or_default();
        let store = &mut self.gx_store;
        let snapshot = store.unified_sidebar.update(
            &store.core,
            &store.sidebar_list.last_inputs,
            changes,
            &menu_host,
            &hud,
            now_ms,
        );
        self.gx_store_flush_unified_retired_drops(cx);
        let deadline = snapshot.deadline_ms;
        if let Some(old_snapshot) = self.native_sidebar.unified.replace(Arc::new(snapshot)) {
            cx.background_executor()
                .spawn(async move {
                    drop(old_snapshot);
                })
                .detach();
        }
        self.track_native_unified_folds();
        self.gx_store_book_unified_deadline(deadline, cx);
        self.gx_store_book_worker_resort(cx);
        if let Some(pending) = self.gx_store.unified_sidebar.pending_reveal.take() {
            self.gx_store_unified_reveal(&pending, cx);
        }
        let rerun = self
            .gx_store
            .unified_sidebar
            .reveal_watch
            .as_mut()
            .filter(|watch| watch.changed)
            .map(|watch| {
                watch.changed = false;
                watch.row_id.clone()
            });
        if let Some(row_id) = rerun {
            self.gx_store_unified_reveal(&row_id, cx);
        }
        let host = &mut self.gx_store.unified_sidebar;
        if let Some(row_id) = host
            .pending_reveal_key
            .as_ref()
            .and_then(|key| host.row_for_session_key(key))
        {
            host.pending_reveal_key = None;
            self.gx_store_unified_reveal(&row_id, cx);
        }
        cx.notify();
    }

    /// Books one rebuild for when a thread under a card stops being recent (it moves behind its
    /// coordinator's older-threads row) or a snoozed thread wakes (it nests again). A repaint
    /// would not do: the tree comes from the build.
    fn gx_store_book_unified_deadline(
        &mut self,
        deadline: Option<i64>,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = &mut self.gx_store.unified_sidebar;
        let Some(deadline) = deadline else {
            host.deadline_booked = None;
            return;
        };
        // A timer for an earlier or equal moment already covers this one.
        if host
            .deadline_booked
            .is_some_and(|booked| booked <= deadline)
        {
            return;
        }
        host.deadline_booked = Some(deadline);
        let now = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as i64)
            .unwrap_or_default();
        // Looked at again every day: a browser's timer fires at once past 24 days, and a Custom…
        // snooze can end later than that.
        let wait = std::time::Duration::from_millis(
            deadline.saturating_sub(now).clamp(250, 24 * 60 * 60 * 1000) as u64,
        );
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                if this.gx_store.unified_sidebar.deadline_booked != Some(deadline) {
                    return;
                }
                this.gx_store.unified_sidebar.deadline_booked = None;
                this.gx_store_unified_sidebar_changed(&ChangeSummary::default(), cx);
            });
        })
        .detach();
    }

    /// The crew count's click: folds or unfolds a coordinator's threads (`older` false), or lists
    /// or tucks its older threads (`older` true), saved per client (CDXC:Sidebar 2026-11-09 in
    /// gx-core unified_sidebar/tree.rs), and builds the list again.
    pub(crate) fn gx_store_toggle_unified_coordinator(
        &mut self,
        key: &str,
        older: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.note_native_sidebar_opening(false);
        let host = &mut self.gx_store.unified_sidebar;
        if older {
            host.saved.toggle_older_threads(key);
        } else {
            host.saved.toggle_coordinator(key);
        }
        host.persist();
        self.gx_store_unified_sidebar_changed(&ChangeSummary::default(), cx);
    }

    /// The Unified reveal of a session the web build opens by its key: now when a list holds its row,
    /// else once one does.
    #[cfg_attr(not(ghostex_web), allow(dead_code))]
    pub(crate) fn gx_store_unified_reveal_session(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let unified = self
            .gx_store
            .sidebar_list
            .last_inputs
            .settings
            .unified_sidebar;
        let host = &mut self.gx_store.unified_sidebar;
        match host.row_for_session_key(session) {
            Some(row_id) => {
                host.pending_reveal_key = None;
                self.gx_store_unified_reveal(&row_id, cx);
            }
            // Kept only while the Unified sidebar is on.
            None => host.pending_reveal_key = unified.then(|| session.clone()),
        }
    }

    /// The Unified half of a reveal: opens what folds the card away so the renderer draws it and
    /// scrolls to it (CDXC:Sidebar 2026-11-05 in gx-core `unified_sidebar/reveal.rs`). Nothing
    /// while the Project sidebar is selected, whose own reveal plan does this for its headings.
    pub(crate) fn gx_store_unified_reveal(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(snapshot) = self.native_sidebar.unified.clone() else {
            // Kept for the first build only while the Unified sidebar is on; the Project sidebar
            // reveals its own rows.
            if self
                .gx_store
                .sidebar_list
                .last_inputs
                .settings
                .unified_sidebar
            {
                self.gx_store.unified_sidebar.pending_reveal = Some(sidebar_session_id.to_string());
            }
            return;
        };
        self.gx_store.unified_sidebar.pending_reveal = None;
        let now_ms = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or_default();
        // A new row to watch starts from the coordinators it has now; the same row keeps what the
        // newest build saw.
        let store = &self.gx_store;
        if store
            .unified_sidebar
            .reveal_watch
            .as_ref()
            .is_none_or(|watch| watch.row_id != sidebar_session_id)
        {
            let ancestors = store.unified_sidebar.ancestry(
                &store.core,
                &store.sidebar_list.last_inputs,
                sidebar_session_id,
                now_ms,
            );
            self.gx_store.unified_sidebar.reveal_watch = Some(RevealWatch {
                row_id: sidebar_session_id.to_string(),
                ancestors,
                changed: false,
            });
        }
        // The older thread an earlier reveal listed goes back behind its row once another row is
        // revealed.
        let host = &mut self.gx_store.unified_sidebar;
        let dropped_target = host
            .reveal_target
            .take_if(|target| target.as_str() != sidebar_session_id)
            .is_some();
        // Project groups fold only while Group sessions by tags is off.
        let settings = &self.gx_store.sidebar_list.last_inputs.settings;
        let grouped = settings.unified_group_by_project && !settings.group_sessions_by_tags;
        // Rebuilt when a reveal unfolds a coordinator, lists its older threads or lifts the
        // filter, or an earlier reveal's older thread goes back: the snapshot's threads come from
        // the build.
        let mut rebuild = dropped_target;
        let spot = match drawn_reveal_spot(&snapshot, sidebar_session_id) {
            Some(spot) => spot,
            None => {
                let store = &self.gx_store;
                let Some(hidden) = store.unified_sidebar.hidden_reveal(
                    &store.core,
                    &store.sidebar_list.last_inputs,
                    sidebar_session_id,
                    now_ms,
                ) else {
                    // Its computer's rows have not arrived yet: try again once they have.
                    let host = &mut self.gx_store.unified_sidebar;
                    if host.session_key_for_row(sidebar_session_id).is_none() {
                        host.pending_reveal = Some(sidebar_session_id.to_string());
                    }
                    if rebuild {
                        self.gx_store_unified_sidebar_changed(&ChangeSummary::default(), cx);
                    }
                    return;
                };
                let host = &mut self.gx_store.unified_sidebar;
                if let Some(filter) = hidden.filter {
                    host.filter = filter;
                    host.pending_project_clear();
                    rebuild = true;
                }
                if hidden.older {
                    host.reveal_target = Some(sidebar_session_id.to_string());
                    rebuild = true;
                }
                rebuild |= !hidden.spot.ancestors.is_empty();
                hidden.spot
            }
        };
        let host = &mut self.gx_store.unified_sidebar;
        let opened = open_unified_reveal(&mut host.saved, &spot, grouped);
        if opened || rebuild {
            host.persist();
        }
        if rebuild {
            self.gx_store_unified_sidebar_changed(&ChangeSummary::default(), cx);
        } else if opened {
            cx.notify();
        }
    }

    /// The list an action on a session's row is planned against: the Project sidebar's, or the one
    /// Ghostex Flow and the Unified sidebar draw from when that one leaves the row out.
    ///
    /// CDXC:Sidebar 2026-12-24 WHY:
    /// Rename, Note, Snooze, Delayed Send and the Undo notice were planned against the Project sidebar's list alone, which holds the picked Space's rows. On a chat of another Space or of none, which Ghostex Flow and the Unified sidebar list too, they did nothing and said nothing.
    pub(crate) fn gx_store_view_for_row(
        &self,
        sidebar_session_id: Option<&str>,
    ) -> &ghostex_gx_core::SidebarView {
        let list = self.gx_store.sidebar_list.view();
        let Some(id) = sidebar_session_id else {
            return list;
        };
        let mut rows = list.groups.iter().flat_map(|group| &group.core.sessions);
        if rows.any(|session| session.row.sidebar_session_id == id) {
            return list;
        }
        let holding = self.gx_store.unified_sidebar.view_holding_row(id);
        holding.unwrap_or(list)
    }

    /// A filter row's project menu (`UnifiedSidebarHost::project_menu`).
    pub(crate) fn gx_store_unified_project_menu(&mut self, group_id: &str) -> Option<Value> {
        let menu_host = self.gx_store_menu_host();
        let now_ms = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or_default();
        self.gx_store
            .unified_sidebar
            .project_menu(&self.gx_store.core, &menu_host, group_id, now_ms)
            .map(Value::Array)
    }

    /// A project's context menu from its own computer's lane (Gx Air right-click).
    #[cfg(not(ghostex_web))]
    pub(crate) fn gx_store_machine_group_menu(&mut self, group_id: &str) -> Option<Value> {
        let menu_host = self.gx_store_menu_host();
        let now_ms = super::host::now_ms();
        self.gx_store.unified_sidebar.machine_group_menu(
            &self.gx_store.core,
            &menu_host,
            group_id,
            now_ms,
        )
    }

    /// A project picked in Quick Access › Projects: while the Unified sidebar is on, its filter
    /// shows that project's repository alone, on every machine. The Project sidebar ignores it.
    ///
    /// CDXC:Sidebar 2026-10-30 DECISION:
    /// User: "when i click on a project here and unified sidebar is active then we should filter by that project in the unified sidebar". Opening or reopening a project from Quick Access › Projects (click or Enter) sets the Unified filter to that project's repository, as picking it in the filter menu would, and replaces any machine or Space pick so every machine's copy shows; the pick still opens the project as before. A reopened project is matched once it is back in the list.
    pub(crate) fn gx_store_unified_filter_to_project(
        &mut self,
        project_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self
            .gx_store
            .sidebar_list
            .last_inputs
            .settings
            .unified_sidebar
        {
            return;
        }
        self.gx_store.unified_sidebar.pending_project = Some(project_id.to_string());
        self.gx_store_unified_sidebar_changed(&ChangeSummary::default(), cx);
    }

    /// The Unified header's filter menu and its shelves. Returns whether the command was one.
    pub(crate) fn gx_store_run_unified_sidebar_command(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match command["type"].as_str() {
            Some("unifiedFilter") => {
                self.gx_store.unified_sidebar.pending_project = None;
                let filter = &mut self.gx_store.unified_sidebar.filter;
                match (command["kind"].as_str(), command["key"].as_str()) {
                    // All sessions clears every chip, the text with them.
                    (Some("clear"), _) => *filter = UnifiedFilter::default(),
                    // The dropdown's Search sessions row, and the text chip's X with no text.
                    (Some("text"), _) => {
                        filter.query = command["text"].as_str().unwrap_or_default().to_string();
                    }
                    (Some(kind), Some(key)) => {
                        let set = match kind {
                            "repo" => &mut filter.repos,
                            "machine" => &mut filter.machines,
                            "space" => &mut filter.spaces,
                            _ => return true,
                        };
                        if !set.remove(key) {
                            set.insert(key.to_string());
                        }
                    }
                    _ => return true,
                }
                self.gx_store.unified_sidebar.persist();
                self.gx_store_unified_sidebar_changed(&ChangeSummary::default(), cx);
                true
            }
            Some("unifiedRemoveProject") => {
                if let Some(key) = command["key"].as_str() {
                    let key = key.to_string();
                    self.gx_store_unified_remove_project(&key, cx);
                }
                true
            }
            // CDXC:Sidebar 2026-10-31 DECISION: User (issue #359): Collapse All folds the groups the Unified sidebar draws, not the hidden Project list. It folds them all, or opens them all when every one is already folded.
            Some("sidebarAction")
                if command["action"] == ghostex_gx_core::NEW_COORDINATOR_ACTION =>
            {
                self.start_new_coordinator_draft(None, cx);
                true
            }
            Some("sidebarAction")
                if command["action"] == ghostex_gx_core::UNIFIED_TOGGLE_GROUPS_ACTION =>
            {
                let keys: Vec<String> = self
                    .native_sidebar
                    .unified
                    .as_ref()
                    .map(|unified| {
                        unified
                            .groups
                            .iter()
                            .map(|group| group.repo_key.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                let host = &mut self.gx_store.unified_sidebar;
                let all_folded = keys
                    .iter()
                    .all(|key| host.saved.folded_groups.contains(key));
                for key in keys {
                    if all_folded {
                        host.saved.folded_groups.remove(&key);
                    } else {
                        host.saved.folded_groups.insert(key);
                    }
                }
                host.persist();
                cx.notify();
                true
            }
            Some("unifiedHoverExpand") => {
                let host = &mut self.gx_store.unified_sidebar;
                host.saved.strip_expanded = !host.saved.strip_expanded;
                host.persist();
                cx.notify();
                true
            }
            Some("unifiedNewSessionInRepo") => {
                if let Some(key) = command["key"].as_str() {
                    let key = key.to_string();
                    self.open_new_session_in_repo(&key, cx);
                }
                true
            }
            Some("unifiedNewSession") => {
                if let (Some(machine_id), Some(project_id)) =
                    (command["machineId"].as_str(), command["projectId"].as_str())
                {
                    let (machine_id, project_id) = (machine_id.to_string(), project_id.to_string());
                    self.open_new_session_in(&machine_id, &project_id, cx);
                }
                true
            }
            _ => false,
        }
    }
}

impl GhostexGpuiApp {
    /// A filter row's Remove button, on its second click: takes the repository's projects off the
    /// list through Close Project, on every machine that has them.
    ///
    /// CDXC:Sidebar 2026-10-31 DECISION:
    /// User: "i don't understand how the user can remove a project that was added before, i think in the filter i want to be able to click on a button on the right side twice to remove a project". A filter row is a repository, so its Remove sends each of its projects (machines and worktrees alike) the message a project's own Close Project sends: each goes to its machine's Recent Projects, where Quick Access can reopen it, and its sessions keep their records and go on running out of sight. A pick of that repository leaves the filter, so reopening the project doesn't bring back a narrowed list. If the active session is among them, it moves to an awake session outside the repository.
    fn gx_store_unified_remove_project(&mut self, key: &str, cx: &mut gpui::Context<Self>) {
        let host = &mut self.gx_store.unified_sidebar;
        let mut group_ids = host
            .all_repos
            .iter()
            .find(|option| option.key == key)
            .map(|option| option.project_group_ids.clone())
            .unwrap_or_default();
        if host.filter.repos.remove(key) {
            host.persist();
        }
        let active_group = self.gx_store.core.focus().active_group.clone();
        // The active project first: its close moves the focus before anything else leaves.
        group_ids.sort_by_key(|group_id| {
            !ghostex_gx_core::close_project_group_is_active(active_group.as_ref(), group_id)
        });
        for group_id in &group_ids {
            let mut message = serde_json::json!({
                "type": "closeWorkspaceProjectForGroup",
                "groupId": group_id,
            });
            if ghostex_gx_core::close_project_group_is_active(active_group.as_ref(), group_id) {
                message["successorSessionId"] = Value::from(
                    self.gx_store
                        .sidebar_list
                        .close_projects_successor_session_id(group_id, &group_ids)
                        .unwrap_or_default(),
                );
            }
            self.dispatch_native_sidebar_ui(
                serde_json::json!({"type": "command", "message": message}),
                cx,
            );
        }
        self.gx_store_unified_sidebar_changed(&ChangeSummary::default(), cx);
    }

    /// A project group's header was dropped on another's. `after`: below it.
    ///
    /// CDXC:Sidebar 2026-10-31 DECISION: User (Q850, "drag"): the order is saved in the `unifiedProjectOrder` setting, by repository, so the machines and the phone read the same order; the whole order is written, so repositories the filter keeps off screen keep their place. The Project sidebar's drag code (native_sidebar/drag.rs, session_drop.rs) is not involved: this list has no collections and no per-machine order to keep.
    pub(in crate::app) fn gx_store_unified_move_group(
        &mut self,
        moved: &str,
        target: &str,
        after: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let host = &mut self.gx_store.unified_sidebar;
        let saved_order = &self
            .gx_store
            .sidebar_list
            .last_inputs
            .settings
            .unified_project_order;
        let current = host.order_override.as_ref().unwrap_or(saved_order);
        let order = move_unified_project(current, &host.all_repos, moved, target, after);
        host.order_override = Some(order.clone());
        self.gx_store_save_unified_project_order(order, cx);
        self.gx_store_unified_sidebar_changed(&ChangeSummary::default(), cx);
    }

    fn gx_store_save_unified_project_order(
        &mut self,
        order: Vec<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        #[cfg(not(ghostex_web))]
        self.handle_gpui_app_modal_update_settings_patch_message(
            &serde_json::json!({
                "type": "updateSettingsPatch",
                "source": "sidebar:unifiedProjectOrder",
                "patch": { "unifiedProjectOrder": order },
            }),
            cx,
        );
        #[cfg(ghostex_web)]
        let _ = (order, cx);
    }
}

/// The session's sidebar row with its place in the Unified tree in place of the Project
/// sidebar's (gx-core `UnifiedRow::drawn_lines`), and, on a row with threads, the key its fold
/// control toggles (`coordinatorThreads.unifiedKey`, read by native_sidebar/threads.rs).
fn with_unified_nesting(
    session: &Arc<NativeSidebarSession>,
    row: &UnifiedRow,
    nesting: &RowNesting,
) -> Arc<NativeSidebarSession> {
    let fold_key = row.crew.as_ref().map(|crew| crew.key.as_str());
    with_own_nesting(session, &row.session.row, nesting, fold_key)
}

/// The session's sidebar row with `nesting` in place of the Project sidebar's; its fold control
/// toggles `fold_key`.
pub(crate) fn with_own_nesting(
    session: &Arc<NativeSidebarSession>,
    row: &ghostex_gx_core::SessionRow,
    nesting: &RowNesting,
    fold_key: Option<&str>,
) -> Arc<NativeSidebarSession> {
    let mut drawn = (**session).clone();
    for key in [
        "threadDepth",
        "threadLast",
        "threadPassingLines",
        "coordinatorThreads",
    ] {
        drawn.details.remove(key);
    }
    super::sidebar_snapshot::insert_coordinator_nesting(&mut drawn.details, row, nesting);
    if let (Some(key), Some(threads)) = (
        fold_key,
        drawn
            .details
            .get_mut("coordinatorThreads")
            .and_then(Value::as_object_mut),
    ) {
        threads.insert("unifiedKey".to_string(), Value::from(key));
    }
    Arc::new(drawn)
}

/// The project whose menu each repository's filter row opens: the main checkout rather than a
/// worktree, on this computer when it has one there.
fn repo_menu_groups(
    repos: &[UnifiedFilterOption],
    lanes: &BTreeMap<MachineId, MachineLane>,
) -> HashMap<String, String> {
    repos
        .iter()
        .filter_map(|repo| {
            let group = repo
                .project_group_ids
                .iter()
                .filter_map(|group_id| {
                    let machine =
                        ghostex_gx_core::ProjectKey::parse_sidebar_group_id(group_id)?.machine;
                    lanes
                        .get(&machine)
                        .and_then(|lane| lane.cached_groups.get(group_id))
                        .map(|group| (machine, group))
                })
                .min_by_key(|(machine, group)| {
                    let worktree = group
                        .project_context
                        .as_ref()
                        .is_some_and(|project| !project["worktree"].is_null());
                    (!machine.is_local(), worktree)
                })?
                .1;
            Some((repo.key.clone(), group.group_id.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION;
    use ghostex_gx_core::{MACHINE_STATE_CONNECTED, MachineTabInput, SidebarHostInputs};
    use serde_json::json;

    const TEST_NOW_MS: u64 = 1_766_800_000_000;

    fn snapshot_frame(server_id: &str, project_id: &str, session_id: &str) -> String {
        let group_id = format!("{project_id}:active");
        json!({
            "type": "presentationSnapshot",
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "serverId": server_id,
            "revision": 1,
            "snapshot": {
                "revision": 1,
                "generatedAt": "2026-12-27T02:00:00.000Z",
                "projects": [{
                    "projectId": project_id, "title": project_id, "path": format!("/s/{project_id}"),
                    "pathState": "available", "groupIds": [group_id], "sortKey": project_id,
                    "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
                }],
                "groups": [{ "projectId": project_id, "groupId": group_id, "sessionIds": [session_id] }],
                "sessions": [{
                    "sessionId": session_id, "projectId": project_id, "groupId": group_id,
                    "kind": "agent", "surface": "workspace", "title": session_id, "activity": "idle",
                    "lifecycleState": "running", "sortKey": session_id, "visibleInSidebarByDefault": true,
                    "createdAt": "2026-12-27T01:00:00.000Z", "updatedAt": "2026-12-27T02:00:00.000Z",
                    "lastInteractionAt": "2026-12-27T02:00:00.000Z",
                }],
            }
        })
        .to_string()
    }

    #[test]
    fn flow_lanes_skip_snapshots_while_tracking_spaces_copy_settings_and_machine_order() {
        let mut core = Core::new();
        let remote = MachineId::Remote("rem1".into());
        let mut changes = core
            .handle_raw_frame(
                MachineId::Local,
                &snapshot_frame("Sloc", "p1", "s1"),
                TEST_NOW_MS,
            )
            .expect("local")
            .changes;
        changes.merge(
            core.handle_raw_frame(
                remote.clone(),
                &snapshot_frame("Srem", "p2", "s2"),
                TEST_NOW_MS,
            )
            .expect("remote")
            .changes,
        );
        let tab = |id: &str| MachineTabInput {
            machine_id: id.into(),
            label: id.into(),
            short_name: id.into(),
            picked_short_name: None,
            state: MACHINE_STATE_CONNECTED.into(),
            message: None,
            fed: true,
            this_computer: false,
        };
        let mut inputs = SidebarInputs::default();
        inputs.host = SidebarHostInputs {
            machines: vec![tab(LOCAL_MACHINE_ID), tab("rem1")],
            ..SidebarHostInputs::default()
        };
        let machines = vec![
            (MachineId::Local, "Local".into()),
            (remote.clone(), "Remote".into()),
        ];
        let mut host = UnifiedSidebarHost::default();

        // Initial Flow pass: skips snapshot caches, sets moved.
        host.update_lanes(&core, &inputs, &machines, &changes, None, TEST_NOW_MS);
        assert!(host.moved);
        assert!(
            host.lanes
                .values()
                .all(|l| !l.cached_populated && l.cached_groups.is_empty())
        );

        // No-op pass stays quiet.
        host.moved = false;
        host.update_lanes(
            &core,
            &inputs,
            &machines,
            &ChangeSummary::default(),
            None,
            TEST_NOW_MS,
        );
        assert!(!host.moved);

        // Spaces side-state change, Merge copies, Separate by machine, Spaces on/off, and machine
        // reorder must each mark `moved` so Flow strips rebuild without building snapshots.
        let mut space_change = ChangeSummary::default();
        space_change.side_state.spaces = true;
        host.moved = false;
        host.update_lanes(&core, &inputs, &machines, &space_change, None, TEST_NOW_MS);
        assert!(host.moved);

        inputs.settings.merge_repository_copies = !inputs.settings.merge_repository_copies;
        host.moved = false;
        host.update_lanes(
            &core,
            &inputs,
            &machines,
            &ChangeSummary::default(),
            None,
            TEST_NOW_MS,
        );
        assert!(host.moved);

        inputs.settings.separate_by_machine = !inputs.settings.separate_by_machine;
        host.moved = false;
        host.update_lanes(
            &core,
            &inputs,
            &machines,
            &ChangeSummary::default(),
            None,
            TEST_NOW_MS,
        );
        assert!(host.moved);

        inputs.settings.sidebar_spaces_enabled = !inputs.settings.sidebar_spaces_enabled;
        host.moved = false;
        host.update_lanes(
            &core,
            &inputs,
            &machines,
            &ChangeSummary::default(),
            None,
            TEST_NOW_MS,
        );
        assert!(host.moved);

        let reordered = vec![
            (remote.clone(), "Remote".into()),
            (MachineId::Local, "Local".into()),
        ];
        host.moved = false;
        host.update_lanes(
            &core,
            &inputs,
            &reordered,
            &ChangeSummary::default(),
            None,
            TEST_NOW_MS,
        );
        assert!(host.moved);
        assert!(
            host.lanes
                .values()
                .all(|l| !l.cached_populated && l.cached_groups.is_empty())
        );

        // Switching Unified on populates immediately; switching back off retires off-thread.
        let menu_host = MenuHost::default();
        let hud = Arc::new(json!({ "ready": true }));
        host.update_lanes(
            &core,
            &inputs,
            &reordered,
            &ChangeSummary::default(),
            Some((&menu_host, &hud)),
            TEST_NOW_MS,
        );
        assert!(
            host.lanes
                .values()
                .all(|l| l.cached_populated && l.cached_groups.len() == 1)
        );
        host.retired_drops = RetiredUnifiedDrops::default();
        host.update_lanes(
            &core,
            &inputs,
            &reordered,
            &ChangeSummary::default(),
            None,
            TEST_NOW_MS,
        );
        assert!(
            host.lanes
                .values()
                .all(|l| !l.cached_populated && l.cached_groups.is_empty())
        );
        #[cfg(not(ghostex_web))]
        assert_eq!(host.retired_drops.cached_groups.len(), 2);
    }
}
