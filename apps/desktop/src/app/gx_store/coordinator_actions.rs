//! An orchestrator's and a thread's rows in the session context menu: Goal & Instructions,
//! Memory, View playbook, Playbook overrides, Mark Thread Done and Reopen Thread (`coordinatorSessionAction`), on
//! this computer or a remote one.
//!
//! Opens Goal & Instructions, Memory, View Playbook, and Playbook Overrides in the same frame as
//! the click, seeded from a bounded per-coordinator / per-computer cache (or prefetched when the
//! coordinator's sidebar menu opens) and quietly refreshed in place without clobbering active
//! user edits.
//!
//! SEE-ALSO: packages/gx-core/src/sidebar_menu/session.rs (`coordinator_rows`), server/src/server/coordinator_resolve.rs (`/api/resolveCoordinatorThread`), apps/desktop/src/app/coordinator_details_modal_lifecycle.rs.

use std::collections::HashMap;
use std::time::Duration;

use ghostex_gx_core::{LOCAL_MACHINE_ID, MachineId, SessionKey};
use serde_json::{Value, json};
use web_time::Instant;

use super::{gx_rpc, gx_rpc_with_timeout};
use crate::GhostexGpuiApp;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::window::{
    CoordinatorDetailsModalHandle, CoordinatorDetailsMode, CoordinatorDetailsRefresh,
    CoordinatorPlaybookRefresh, old_copies_note_elsewhere, old_copy_places,
};

const MAX_CACHED_COORDINATORS: usize = 64;
const MAX_CACHED_PLAYBOOKS: usize = 32;
const MAX_CACHED_CONTROL_PANELS: usize = 32;
const MAX_CONCURRENT_PREFETCHES: usize = 4;
const DETAILS_PREFETCH_FRESH_WINDOW: Duration = Duration::from_secs(5);
const PLAYBOOK_PREFETCH_FRESH_WINDOW: Duration = Duration::from_secs(10);
const PREFETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// Cache key for a single coordinator's details or Control panel: `(machine_id, project_id, session_id)`.
pub(crate) type CoordinatorCacheKey = (String, String, String);
/// Cache key for a computer/project playbook overrides & guide view: `(machine_id, project_id)`.
pub(crate) type PlaybookCacheKey = (String, String);

#[derive(Clone, Debug)]
pub(crate) struct CachedCoordinatorDetails {
    pub(crate) title: String,
    pub(crate) goal: String,
    pub(crate) instructions: String,
    pub(crate) notes: Vec<String>,
    pub(crate) fetched_at: Instant,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedCoordinatorPlaybook {
    pub(crate) supported: bool,
    pub(crate) overrides: String,
    pub(crate) old_copies_note: Option<String>,
    pub(crate) guide: Option<Result<String, String>>,
    pub(crate) fetched_at: Instant,
}

#[derive(Clone, Debug)]
pub(crate) struct CachedControlPanel {
    pub(crate) data: Value,
    pub(crate) fetched_at: Instant,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ActiveDetailsTarget {
    Details(CoordinatorCacheKey),
    Playbook(PlaybookCacheKey),
}

pub(crate) struct ActiveDetailsModal {
    pub(crate) open_id: u64,
    pub(crate) target: ActiveDetailsTarget,
    pub(crate) handle: CoordinatorDetailsModalHandle,
}

#[derive(Default)]
pub(crate) struct CoordinatorModalCache {
    details: HashMap<CoordinatorCacheKey, CachedCoordinatorDetails>,
    playbooks: HashMap<PlaybookCacheKey, CachedCoordinatorPlaybook>,
    control_panels: HashMap<CoordinatorCacheKey, CachedControlPanel>,
    /// Monotonic local-mutation generation per key so an older in-flight read/prefetch that
    /// started before a save can never overwrite newer saved data. Playbook overrides are
    /// machine-wide, so `playbook_mutation_gen` is keyed by `machine_key` to invalidate every
    /// cached and in-flight project on that machine at once.
    details_mutation_gen: HashMap<CoordinatorCacheKey, u64>,
    playbook_mutation_gen: HashMap<String, u64>,
    /// Active in-flight RPCs keyed by target to deduplicate prefetch + explicit clicks.
    in_flight_details: HashMap<CoordinatorCacheKey, u64>,
    in_flight_playbooks: HashMap<PlaybookCacheKey, u64>,
    next_id: u64,
    pub(crate) active_details_modal: Option<ActiveDetailsModal>,
}

impl CoordinatorModalCache {
    pub(crate) fn next_id(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.next_id
    }

    pub(crate) fn get_details(
        &self,
        key: &CoordinatorCacheKey,
    ) -> Option<&CachedCoordinatorDetails> {
        self.details.get(key)
    }

    pub(crate) fn get_playbook(
        &self,
        key: &PlaybookCacheKey,
    ) -> Option<&CachedCoordinatorPlaybook> {
        self.playbooks.get(key)
    }

    pub(crate) fn get_control_panel(&self, key: &CoordinatorCacheKey) -> Option<&Value> {
        self.control_panels.get(key).map(|entry| &entry.data)
    }

    pub(crate) fn details_mutation_gen(&self, key: &CoordinatorCacheKey) -> u64 {
        self.details_mutation_gen.get(key).copied().unwrap_or(0)
    }

    pub(crate) fn playbook_mutation_gen(&self, machine_key: &str) -> u64 {
        self.playbook_mutation_gen
            .get(machine_key)
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn bump_details_mutation(&mut self, key: &CoordinatorCacheKey) -> u64 {
        let entry = self.details_mutation_gen.entry(key.clone()).or_insert(0);
        *entry = entry.wrapping_add(1);
        *entry
    }

    pub(crate) fn bump_playbook_mutation(&mut self, machine_key: &str) -> u64 {
        let entry = self
            .playbook_mutation_gen
            .entry(machine_key.to_string())
            .or_insert(0);
        *entry = entry.wrapping_add(1);
        *entry
    }

    pub(crate) fn store_details(
        &mut self,
        key: CoordinatorCacheKey,
        entry: CachedCoordinatorDetails,
    ) {
        if !self.details.contains_key(&key) && self.details.len() >= MAX_CACHED_COORDINATORS {
            if let Some(oldest) = self
                .details
                .iter()
                .min_by_key(|(_, value)| value.fetched_at)
                .map(|(k, _)| k.clone())
            {
                self.details.remove(&oldest);
            }
        }
        self.details.insert(key, entry);
    }

    pub(crate) fn store_playbook(
        &mut self,
        key: PlaybookCacheKey,
        entry: CachedCoordinatorPlaybook,
    ) {
        if !self.playbooks.contains_key(&key) && self.playbooks.len() >= MAX_CACHED_PLAYBOOKS {
            if let Some(oldest) = self
                .playbooks
                .iter()
                .min_by_key(|(_, value)| value.fetched_at)
                .map(|(k, _)| k.clone())
            {
                self.playbooks.remove(&oldest);
            }
        }
        self.playbooks.insert(key, entry);
    }

    pub(crate) fn store_control_panel(&mut self, key: CoordinatorCacheKey, data: Value) {
        if !data.is_object() {
            return;
        }
        if !self.control_panels.contains_key(&key)
            && self.control_panels.len() >= MAX_CACHED_CONTROL_PANELS
        {
            if let Some(oldest) = self
                .control_panels
                .iter()
                .min_by_key(|(_, value)| value.fetched_at)
                .map(|(k, _)| k.clone())
            {
                self.control_panels.remove(&oldest);
            }
        }
        self.control_panels.insert(
            key,
            CachedControlPanel {
                data,
                fetched_at: Instant::now(),
            },
        );
    }

    /// Updates cached goal/instructions after a confirmed save and keeps any cached Control panel
    /// draft for the same coordinator in sync.
    pub(crate) fn record_saved_goal(
        &mut self,
        key: &CoordinatorCacheKey,
        title: &str,
        goal: Option<String>,
        instructions: Option<String>,
    ) {
        self.bump_details_mutation(key);
        let now = Instant::now();
        if let Some(existing) = self.details.get_mut(key) {
            if !title.trim().is_empty() {
                existing.title = title.to_string();
            }
            if let Some(goal) = goal.as_ref() {
                existing.goal = goal.clone();
            }
            if let Some(instructions) = instructions.as_ref() {
                existing.instructions = instructions.clone();
            }
            existing.fetched_at = now;
        }
        if let Some(panel) = self.control_panels.get_mut(key) {
            if let Some(draft) = panel.data.get_mut("draft").and_then(Value::as_object_mut) {
                if let Some(goal) = goal {
                    draft.insert("goal".to_string(), json!(goal));
                }
                if let Some(instructions) = instructions {
                    draft.insert("instructions".to_string(), json!(instructions));
                }
            }
            // Clear revision/stamp so the next Control panel open refreshes them before saving.
            if let Some(obj) = panel.data.as_object_mut() {
                obj.insert("revision".to_string(), Value::Null);
                obj.insert("stamp".to_string(), Value::Null);
            }
            panel.fetched_at = now;
        }
    }

    /// Updates cached memory notes after a confirmed save and keeps any cached Control panel
    /// draft for the same coordinator in sync.
    pub(crate) fn record_saved_memory(
        &mut self,
        key: &CoordinatorCacheKey,
        title: &str,
        notes: Vec<String>,
    ) {
        self.bump_details_mutation(key);
        let now = Instant::now();
        if let Some(existing) = self.details.get_mut(key) {
            if !title.trim().is_empty() {
                existing.title = title.to_string();
            }
            existing.notes = notes.clone();
            existing.fetched_at = now;
        }
        if let Some(panel) = self.control_panels.get_mut(key) {
            if let Some(draft) = panel.data.get_mut("draft").and_then(Value::as_object_mut) {
                draft.insert("memory".to_string(), json!(notes));
            }
            // Clear revision/stamp so the next Control panel open refreshes them before saving.
            if let Some(obj) = panel.data.as_object_mut() {
                obj.insert("revision".to_string(), Value::Null);
                obj.insert("stamp".to_string(), Value::Null);
            }
            panel.fetched_at = now;
        }
    }

    /// Updates cached playbook overrides for every cached project on the same machine (overrides
    /// are machine-wide) and advances the machine-wide mutation generation so any uncached
    /// in-flight playbook fetches for other projects on the same machine cannot cache stale values.
    pub(crate) fn record_saved_overrides(&mut self, machine_key: &str, overrides: String) {
        self.bump_playbook_mutation(machine_key);
        let now = Instant::now();
        let keys: Vec<PlaybookCacheKey> = self
            .playbooks
            .keys()
            .filter(|(m, _)| m == machine_key)
            .cloned()
            .collect();
        for key in keys {
            if let Some(entry) = self.playbooks.get_mut(&key) {
                entry.overrides = overrides.clone();
                entry.fetched_at = now;
            }
        }
    }

    /// Updates cached Control panel snapshot and cross-syncs goal/instructions/memory into the
    /// details cache when a Control panel save succeeds or refreshes. Drops non-save snapshots
    /// whose read started before a newer Goal/Memory save (`started_details_gen`).
    pub(crate) fn record_control_panel_snapshot(
        &mut self,
        key: &CoordinatorCacheKey,
        data: Value,
        from_save: bool,
        started_details_gen: Option<u64>,
    ) {
        if !from_save
            && started_details_gen
                .is_some_and(|started_gen| started_gen != self.details_mutation_gen(key))
        {
            return;
        }
        if from_save {
            self.bump_details_mutation(key);
            if !data.is_object() {
                self.control_panels.remove(key);
                self.details.remove(key);
                return;
            }
        }
        if let Some(draft) = data.get("draft").and_then(Value::as_object) {
            let goal = draft
                .get("goal")
                .and_then(Value::as_str)
                .map(str::to_string);
            let instructions = draft
                .get("instructions")
                .and_then(Value::as_str)
                .map(str::to_string);
            let notes = draft.get("memory").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            });
            if let Some(existing) = self.details.get_mut(key) {
                if let Some(goal) = goal {
                    existing.goal = goal;
                }
                if let Some(instructions) = instructions {
                    existing.instructions = instructions;
                }
                if let Some(notes) = notes {
                    existing.notes = notes;
                }
                if from_save {
                    existing.fetched_at = Instant::now();
                }
            } else if from_save
                && let (Some(goal), Some(instructions), Some(notes)) = (goal, instructions, notes)
            {
                self.store_details(
                    key.clone(),
                    CachedCoordinatorDetails {
                        title: String::new(),
                        goal,
                        instructions,
                        notes,
                        fetched_at: Instant::now(),
                    },
                );
            }
        }
        self.store_control_panel(key.clone(), data);
    }

    pub(crate) fn clear_active_details_modal(&mut self, open_id: u64) {
        if self
            .active_details_modal
            .as_ref()
            .is_some_and(|active| active.open_id == open_id)
        {
            self.active_details_modal = None;
        }
    }
}

pub(crate) fn coordinator_machine_key(machine: &MachineId) -> String {
    match machine {
        MachineId::Local => LOCAL_MACHINE_ID.to_string(),
        MachineId::Remote(id) => id.clone(),
    }
}

pub(crate) fn parse_coordinator_details(coordinator: &Value) -> CachedCoordinatorDetails {
    let text = |key: &str| {
        coordinator
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let notes = coordinator
        .get("memory")
        .and_then(Value::as_array)
        .map(|notes| {
            notes
                .iter()
                .filter_map(|note| note.get("text").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    CachedCoordinatorDetails {
        title: text("title"),
        goal: text("goal"),
        instructions: text("instructions"),
        notes,
        fetched_at: Instant::now(),
    }
}

fn parse_coordinator_playbook(
    playbook: &Value,
    guide: Option<Result<String, String>>,
) -> CachedCoordinatorPlaybook {
    let supported = playbook.get("overrides").is_some();
    let overrides = playbook["overrides"]["text"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    let old_copies_note = old_copies_note_elsewhere(&old_copy_places(playbook));
    CachedCoordinatorPlaybook {
        supported,
        overrides,
        old_copies_note,
        guide,
        fetched_at: Instant::now(),
    }
}

impl GhostexGpuiApp {
    /// Display title already known in the sidebar store for `session`, so even a cold Frame-0
    /// modal open renders the coordinator's real title immediately.
    pub(crate) fn coordinator_known_title(&self, session: &SessionKey) -> String {
        self.gx_store
            .core
            .presentation()
            .loaded(&session.machine)
            .and_then(|loaded| loaded.server_session(&session.project_id, &session.session_id))
            .map(|row| {
                row.display_title
                    .as_deref()
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or(row.title.as_str())
                    .to_string()
            })
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| "this coordinator".to_string())
    }

    /// Friendly computer name for a remote coordinator's slow-connect status copy.
    pub(crate) fn coordinator_remote_computer_name(&self, machine: &MachineId) -> Option<String> {
        #[cfg(ghostex_web)]
        {
            let _ = machine;
            None
        }
        #[cfg(not(ghostex_web))]
        {
            let machine_id = machine.remote_id()?;
            self.gx_store
                .remote
                .tabs()
                .iter()
                .find(|tab| tab.machine_id == machine_id)
                .map(|tab| tab.label.clone())
                .filter(|label| !label.trim().is_empty())
                .or_else(|| {
                    self.gx_store
                        .remote
                        .links
                        .get(machine_id)
                        .map(|link| link.name.clone())
                        .filter(|name| !name.trim().is_empty())
                })
        }
    }

    /// Strict reachability check for background prefetches so an offline or backing-off peer is
    /// never probed on menu open and can never cause polling or reconnect storms.
    fn coordinator_machine_reachable_for_prefetch(&self, machine: &MachineId) -> bool {
        match machine {
            MachineId::Local => self.gx_store_sidebar_list_ready(),
            MachineId::Remote(machine_id) => {
                #[cfg(ghostex_web)]
                {
                    let _ = machine_id;
                    false
                }
                #[cfg(not(ghostex_web))]
                {
                    if super::linked::server(machine_id).is_some() {
                        return self
                            .gx_store
                            .remote
                            .links
                            .get(machine_id)
                            .is_some_and(super::linked::Link::is_healthy)
                            && (super::linked::link_only(machine_id).is_none()
                                || self
                                    .remote_machine_connect_states
                                    .get(machine_id)
                                    .map(String::as_str)
                                    == Some(ghostex_gx_core::MACHINE_STATE_CONNECTED));
                    }
                    self.gpui_remote_gxserver_chat_target(machine_id).is_some()
                        && (self
                            .remote_machine_connect_states
                            .get(machine_id)
                            .map(String::as_str)
                            == Some(ghostex_gx_core::MACHINE_STATE_CONNECTED)
                            || super::cloud_boxes::cloud_box_request_target(machine_id).is_some())
                }
            }
        }
    }

    fn coordinator_remote_target_for_prefetch(
        &self,
        machine: &MachineId,
    ) -> Option<Option<GpuiRemoteGxserverRequestTarget>> {
        if !self.coordinator_machine_reachable_for_prefetch(machine) {
            return None;
        }
        match machine {
            MachineId::Local => Some(None),
            MachineId::Remote(machine_id) => {
                self.gpui_remote_gxserver_chat_target(machine_id).map(Some)
            }
        }
    }

    /// Bounded, deduplicated, reachability-guarded prefetch of Goal & Instructions and Memory
    /// when a coordinator's (or Chief of Staff's) sidebar context menu opens.
    pub(crate) fn gx_store_prefetch_coordinator_details_for_row(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(session) = SessionKey::parse_sidebar_session_id(sidebar_session_id) else {
            return;
        };
        let is_coordinator = self
            .gx_store
            .core
            .presentation()
            .loaded(&session.machine)
            .and_then(|loaded| loaded.server_session(&session.project_id, &session.session_id))
            .is_some_and(|row| {
                row.is_chief || row.coordinator_role.as_deref() == Some("coordinator")
            });
        if !is_coordinator {
            return;
        }
        let Some(remote) = self.coordinator_remote_target_for_prefetch(&session.machine) else {
            return;
        };
        self.gx_store_fetch_coordinator_details(session, remote, false, cx);
    }

    /// Bounded, deduplicated, reachability-guarded prefetch of Playbook overrides and View
    /// Playbook when the Coordinator submenu opens.
    pub(crate) fn gx_store_prefetch_coordinator_playbook_for_row(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(session) = SessionKey::parse_sidebar_session_id(sidebar_session_id) else {
            return;
        };
        let Some(remote) = self.coordinator_remote_target_for_prefetch(&session.machine) else {
            return;
        };
        self.gx_store_fetch_coordinator_playbook(session, remote, false, cx);
    }

    /// Fetches `/api/readCoordinator` (`detailsOnly: true`), deduplicated by coordinator key, and
    /// delivers fresh data to the cache and any open details modal for that coordinator.
    pub(crate) fn gx_store_fetch_coordinator_details(
        &mut self,
        session: SessionKey,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        explicit: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let key: CoordinatorCacheKey = (
            coordinator_machine_key(&session.machine),
            session.project_id.clone(),
            session.session_id.clone(),
        );
        if self
            .gx_store
            .coordinator_cache
            .in_flight_details
            .contains_key(&key)
        {
            return;
        }
        if !explicit {
            if self.gx_store.coordinator_cache.in_flight_details.len() >= MAX_CONCURRENT_PREFETCHES
            {
                return;
            }
            if self
                .gx_store
                .coordinator_cache
                .get_details(&key)
                .is_some_and(|entry| entry.fetched_at.elapsed() < DETAILS_PREFETCH_FRESH_WINDOW)
            {
                return;
            }
        }
        let req_id = self.gx_store.coordinator_cache.next_id();
        let started_gen = self.gx_store.coordinator_cache.details_mutation_gen(&key);
        self.gx_store
            .coordinator_cache
            .in_flight_details
            .insert(key.clone(), req_id);
        let params = json!({
            "projectId": session.project_id,
            "sessionId": session.session_id,
            "detailsOnly": true,
        });
        cx.spawn(async move |this, cx| {
            let answer = if explicit {
                gx_rpc(remote, "/api/readCoordinator", params).await
            } else {
                gx_rpc_with_timeout(remote, "/api/readCoordinator", params, PREFETCH_TIMEOUT).await
            };
            let _ = this.update(cx, |app, cx| {
                if app
                    .gx_store
                    .coordinator_cache
                    .in_flight_details
                    .get(&key)
                    .copied()
                    == Some(req_id)
                {
                    app.gx_store
                        .coordinator_cache
                        .in_flight_details
                        .remove(&key);
                }
                // Drop stale responses that started before a local save mutated this coordinator.
                // If an active modal still targets this coordinator, restart the read so the modal
                // is never left unsynchronized with Save disabled.
                if app.gx_store.coordinator_cache.details_mutation_gen(&key) != started_gen {
                    if let Some(handle) = app
                        .gx_store
                        .coordinator_cache
                        .active_details_modal
                        .as_ref()
                        .filter(|active| active.target == ActiveDetailsTarget::Details(key.clone()))
                        .map(|active| active.handle.clone())
                    {
                        let current_remote = match &session.machine {
                            MachineId::Local => Some(None),
                            MachineId::Remote(machine_id) => app
                                .gpui_remote_gxserver_request_target(machine_id)
                                .map(Some),
                        };
                        if let Some(current_remote) = current_remote {
                            app.gx_store_fetch_coordinator_details(
                                session.clone(),
                                current_remote,
                                true,
                                cx,
                            );
                        } else {
                            handle.apply_load_error(
                                "That computer is not connected.".to_string(),
                                cx,
                            );
                        }
                    }
                    return;
                }
                match answer {
                    Ok(read) => {
                        let parsed = parse_coordinator_details(&read["coordinator"]);
                        let refresh = CoordinatorDetailsRefresh {
                            title: parsed.title.clone(),
                            goal: parsed.goal.clone(),
                            instructions: parsed.instructions.clone(),
                            notes: parsed.notes.clone(),
                        };
                        app.gx_store
                            .coordinator_cache
                            .store_details(key.clone(), parsed);
                        if let Some(handle) = app
                            .gx_store
                            .coordinator_cache
                            .active_details_modal
                            .as_ref()
                            .filter(|active| {
                                active.target == ActiveDetailsTarget::Details(key.clone())
                            })
                            .map(|active| active.handle.clone())
                        {
                            handle.apply_details(refresh, cx);
                        }
                    }
                    Err(error) => {
                        if let Some(handle) = app
                            .gx_store
                            .coordinator_cache
                            .active_details_modal
                            .as_ref()
                            .filter(|active| {
                                active.target == ActiveDetailsTarget::Details(key.clone())
                            })
                            .map(|active| active.handle.clone())
                        {
                            handle.apply_load_error(error.message, cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// Fetches `/api/readCoordinatorPlaybook` (`overridesOnly: true`) and
    /// `/api/readCoordinatorGuide` in parallel (no unused `/api/readCoordinator` round-trip),
    /// deduplicated by `(machine, projectId)`, and delivers updates to the cache and open modal.
    pub(crate) fn gx_store_fetch_coordinator_playbook(
        &mut self,
        session: SessionKey,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        explicit: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let key: PlaybookCacheKey = (
            coordinator_machine_key(&session.machine),
            session.project_id.clone(),
        );
        if self
            .gx_store
            .coordinator_cache
            .in_flight_playbooks
            .contains_key(&key)
        {
            return;
        }
        if !explicit {
            if self.gx_store.coordinator_cache.in_flight_playbooks.len()
                >= MAX_CONCURRENT_PREFETCHES
            {
                return;
            }
            if self
                .gx_store
                .coordinator_cache
                .get_playbook(&key)
                .is_some_and(|entry| entry.fetched_at.elapsed() < PLAYBOOK_PREFETCH_FRESH_WINDOW)
            {
                return;
            }
        }
        let req_id = self.gx_store.coordinator_cache.next_id();
        let started_gen = self
            .gx_store
            .coordinator_cache
            .playbook_mutation_gen(&key.0);
        self.gx_store
            .coordinator_cache
            .in_flight_playbooks
            .insert(key.clone(), req_id);
        let playbook_params = json!({
            "projectId": session.project_id,
            "overridesOnly": true,
        });
        let guide_params = json!({
            "projectId": session.project_id,
        });
        cx.spawn(async move |this, cx| {
            let (playbook, guide) = if explicit {
                futures::join!(
                    gx_rpc(
                        remote.clone(),
                        "/api/readCoordinatorPlaybook",
                        playbook_params
                    ),
                    gx_rpc(remote, "/api/readCoordinatorGuide", guide_params),
                )
            } else {
                futures::join!(
                    gx_rpc_with_timeout(
                        remote.clone(),
                        "/api/readCoordinatorPlaybook",
                        playbook_params,
                        PREFETCH_TIMEOUT
                    ),
                    gx_rpc_with_timeout(
                        remote,
                        "/api/readCoordinatorGuide",
                        guide_params,
                        PREFETCH_TIMEOUT
                    ),
                )
            };
            let guide_result = guide.map_err(|error| error.message).and_then(|view| {
                view["guide"].as_str().map(str::to_string).ok_or_else(|| {
                    "That computer's Ghostex could not show its playbook.".to_string()
                })
            });
            let _ = this.update(cx, |app, cx| {
                if app
                    .gx_store
                    .coordinator_cache
                    .in_flight_playbooks
                    .get(&key)
                    .copied()
                    == Some(req_id)
                {
                    app.gx_store
                        .coordinator_cache
                        .in_flight_playbooks
                        .remove(&key);
                }
                if app.gx_store.coordinator_cache.playbook_mutation_gen(&key.0) != started_gen {
                    if let Some(handle) = app
                        .gx_store
                        .coordinator_cache
                        .active_details_modal
                        .as_ref()
                        .filter(|active| {
                            active.target == ActiveDetailsTarget::Playbook(key.clone())
                        })
                        .map(|active| active.handle.clone())
                    {
                        let current_remote = match &session.machine {
                            MachineId::Local => Some(None),
                            MachineId::Remote(machine_id) => app
                                .gpui_remote_gxserver_request_target(machine_id)
                                .map(Some),
                        };
                        if let Some(current_remote) = current_remote {
                            app.gx_store_fetch_coordinator_playbook(
                                session.clone(),
                                current_remote,
                                true,
                                cx,
                            );
                        } else {
                            handle.apply_load_error(
                                "That computer is not connected.".to_string(),
                                cx,
                            );
                        }
                    }
                    return;
                }
                match playbook {
                    Ok(view) => {
                        // Preserve any previously cached successful guide if only the guide
                        // refresh failed; continue showing the error when no prior guide exists.
                        let guide_for_cache = match guide_result {
                            Ok(text) => Some(Ok(text)),
                            Err(err) => app
                                .gx_store
                                .coordinator_cache
                                .get_playbook(&key)
                                .and_then(|existing| existing.guide.clone())
                                .filter(Result::is_ok)
                                .or(Some(Err(err))),
                        };
                        let parsed = parse_coordinator_playbook(&view, guide_for_cache);
                        let refresh = CoordinatorPlaybookRefresh {
                            supported: parsed.supported,
                            overrides: parsed.overrides.clone(),
                            old_copies_note: parsed.old_copies_note.clone(),
                            guide: parsed.guide.clone(),
                        };
                        app.gx_store
                            .coordinator_cache
                            .store_playbook(key.clone(), parsed);
                        if let Some(handle) = app
                            .gx_store
                            .coordinator_cache
                            .active_details_modal
                            .as_ref()
                            .filter(|active| {
                                active.target == ActiveDetailsTarget::Playbook(key.clone())
                            })
                            .map(|active| active.handle.clone())
                        {
                            handle.apply_playbook(refresh, cx);
                        }
                    }
                    Err(error) => {
                        if let Some(handle) = app
                            .gx_store
                            .coordinator_cache
                            .active_details_modal
                            .as_ref()
                            .filter(|active| {
                                active.target == ActiveDetailsTarget::Playbook(key.clone())
                            })
                            .map(|active| active.handle.clone())
                        {
                            handle.apply_load_error(error.message, cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// Runs `{ type: 'coordinatorSessionAction', sessionId, action }`; false for any other command.
    pub(crate) fn gx_store_run_coordinator_action(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if command.get("type").and_then(Value::as_str) != Some("coordinatorSessionAction") {
            return false;
        }
        let Some(session) = command
            .get("sessionId")
            .and_then(Value::as_str)
            .and_then(SessionKey::parse_sidebar_session_id)
        else {
            return true;
        };
        let remote = match &session.machine {
            MachineId::Local => None,
            MachineId::Remote(machine_id) => {
                match self.gpui_remote_gxserver_request_target(machine_id) {
                    Some(target) => Some(target),
                    None => {
                        self.dispatch_gpui_app_modal_toast(
                            "warning",
                            "That computer is not connected",
                            "",
                            cx,
                        );
                        return true;
                    }
                }
            }
        };
        let ids = json!({ "projectId": session.project_id, "sessionId": session.session_id });
        match command.get("action").and_then(Value::as_str) {
            Some(action @ ("markDone" | "reopen")) => {
                let resolved = action == "markDone";
                let mut params = ids;
                params["resolved"] = json!(resolved);
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc(remote, "/api/resolveCoordinatorThread", params).await;
                    let _ = this.update(cx, |this, cx| match answer {
                        Ok(_) if !resolved => this.dispatch_gpui_app_modal_toast(
                            "info",
                            "Thread reopened",
                            "It is back under its coordinator, which hears from it again.",
                            cx,
                        ),
                        Ok(_) => {}
                        Err(error) => this.dispatch_gpui_app_modal_toast(
                            "warning",
                            match (resolved, error.code.as_deref()) {
                                // gxserver marked it done; only closing its session failed.
                                (true, Some("sessionNotClosed")) => "Session not closed",
                                (true, _) => "Thread not marked done",
                                (false, _) => "Thread not reopened",
                            },
                            &error.message,
                            cx,
                        ),
                    });
                })
                .detach();
            }
            // Whether the worker goes along when its coordinator moves to another computer.
            Some(action @ ("staysHere" | "movesAlong")) => {
                let mut params = ids;
                params["stays"] = json!(action == "staysHere");
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc(remote, "/api/keepCoordinatorThreadHere", params).await;
                    let Err(error) = answer else {
                        return;
                    };
                    let _ = this.update(cx, |this, cx| {
                        this.dispatch_gpui_app_modal_toast(
                            "warning",
                            "That couldn't be saved",
                            &error.message,
                            cx,
                        )
                    });
                })
                .detach();
            }
            Some(action @ ("goal" | "memory")) => {
                let mode = if action == "goal" {
                    CoordinatorDetailsMode::Goal
                } else {
                    CoordinatorDetailsMode::Memory
                };
                let key: CoordinatorCacheKey = (
                    coordinator_machine_key(&session.machine),
                    session.project_id.clone(),
                    session.session_id.clone(),
                );
                let cached = self.gx_store.coordinator_cache.get_details(&key).cloned();
                // Open the window in the SAME frame as the click, seeded from cache/prefetch if
                // known, then refresh quietly in place.
                self.open_gpui_coordinator_details_modal_instant(
                    mode,
                    session.clone(),
                    cached.as_ref(),
                    None,
                    false,
                    cx,
                );
                self.gx_store_fetch_coordinator_details(session, remote, true, cx);
            }
            // The user's playbook overrides, kept by the gxserver that runs this orchestrator;
            // View playbook opens the same window on its read-only playbook page.
            Some(action @ ("playbookOverrides" | "viewPlaybook")) => {
                let on_playbook = action == "viewPlaybook";
                let key: PlaybookCacheKey = (
                    coordinator_machine_key(&session.machine),
                    session.project_id.clone(),
                );
                let cached = self.gx_store.coordinator_cache.get_playbook(&key).cloned();
                // Open the window in the SAME frame as the click, seeded from cache/prefetch if
                // known, then refresh overrides + guide in parallel quietly in place.
                self.open_gpui_coordinator_details_modal_instant(
                    CoordinatorDetailsMode::Overrides,
                    session.clone(),
                    None,
                    cached.as_ref(),
                    on_playbook,
                    cx,
                );
                self.gx_store_fetch_coordinator_playbook(session, remote, true, cx);
            }
            // Coordinator > Make Main Coordinator: takes the label from the project's main one (server/src/coordinators/main_coordinator.rs); both rows redraw from
            // the presentation deltas gxserver sends.
            Some("makeMain") => {
                // The pick made last leads a project that is on several computers, also when this
                // one's clock is behind.
                let mut params = ids;
                let project = ghostex_gx_core::ProjectKey {
                    machine: session.machine.clone(),
                    project_id: session.project_id.clone(),
                };
                let presentation = self.gx_store.core.presentation();
                if let Some(at) = presentation.main_coordinator_picked_at(&project) {
                    params["pickedAfter"] = json!(at);
                }
                let is_joined = presentation.has_main_on_another_computer(&project);
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc(remote, "/api/setMainCoordinator", params).await;
                    let _ = this.update(cx, |this, cx| {
                        let (title, problem) = match &answer {
                            Err(error) => ("Not made main coordinator", error.message.as_str()),
                            // A gxserver from before 15.1 keeps no pick time, so its pick can't
                            // lead a project that is on several computers.
                            Ok(answer) if is_joined && !answer["pickedAt"].is_string() => {
                                (
                                    "Main only on its own computer",
                                    "This project is on several computers. Update Ghostex on that one, then make it main again.",
                                )
                            }
                            Ok(_) => return,
                        };
                        this.dispatch_gpui_app_modal_toast(
                            "warning",
                            title,
                            problem,
                            cx,
                        );
                    });
                })
                .detach();
            }
            #[cfg(not(ghostex_web))]
            Some("moveCoordinator") => self.open_move_coordinator(session, cx),
            // Lead links (server/src/agents/lead_links): Unlink from Lead on a linked session. Its row
            // and its lead's redraw from gxserver's presentation deltas.
            Some("unlinkLead") => {
                let params = json!({ "op": "unlink", "projectId": session.project_id, "sessionId": session.session_id });
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc(remote, "/api/leadLinks", params).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Err(error) = answer {
                            this.dispatch_gpui_app_modal_toast(
                                "warning",
                                "Not unlinked",
                                &error.message,
                                cx,
                            );
                        }
                    });
                })
                .detach();
            }
            _ => {}
        }
        true
    }
}
