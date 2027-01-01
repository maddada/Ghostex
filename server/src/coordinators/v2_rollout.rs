//! Coordinators v2 rollout state, v1/v2 version pinning, one-time notice tracking, queued
//! idle conversion, and one-step v1 -> v2 coordinator upgrade.
//!
//! CDXC:Coordinators 2026-12-29 DECISION:
//! User, on moving a v2 coordinator to a new v2 on the same computer (Q3584 "Everything but the finished work"): "i want v2 copy to another v2 to please migrate almost everything because this case there's no reason to do this". For a v2 source, `handoff` moves goal, instructions, memory notes, standing rules (keeping unconfirmed rules unconfirmed), Control panel settings, item targets/"done when", automations targeting the old chat, and open work keeping its numbers (counting above the old chat's highest number including archive); finished work stays in the old chat and the move says all it leaves behind. Supersedes the 2026-12-09 data-only rule for v2 sources only; from a v1 source (`upgrade`, `import`, or `handoff` from v1), goal, standing instructions, memory rules, and playbook overrides still stay behind.
//!
//! CDXC:Coordinators 2026-12-09 DECISION:
//! User moved from a v1 coordinator to v2 by starting v2, importing v1's open work (data only,
//! never v1 instructions/playbook), telling v1 to stop taking new work and forward anything new to
//! v2, and telling v2 to read only data from v1. `Upgrade to v2` and `ghostex coordinator upgrade`
//! now run that full handover by default via `import::run_coordinator_import` (pass `--no-import`
//! / `importWork: false` for a blank v2, or `--now` / `now: true` to convert immediately while
//! busy). Goal, standing instructions, memory rules, and playbook overrides are never copied.
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! Supersedes the earlier copied standing instructions of the 2026-12 v2 rollout; an
//! `importPageId` saved by an older gxserver still loads and is ignored.
//!
//! All rollout state lives in SQLite `metadata` under `coordinatorV2Rollout` so existing v1
//! coordinators stay on v1 without schema downgrade hazards. A new or promoted coordinator is
//! stamped with the generation new ones start on (versions.rs), a converted one `"v2"`,
//! and each with its `major.minor` release (`releases`, read by gxserver from 2026-12-07 on; an
//! older gxserver ignores it and a coordinator without one is on its generation's first release).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::endpoint::session_title_of;
use super::import::{run_coordinator_import, ImportOptions, OldCoordinatorNote};
use super::main_coordinator::{hand_over_main_coordinator, main_coordinator_of};
use super::records::{
    list_coordinators, list_threads_for, now_iso, read_coordinator, sql_error, SessionKey,
};
use super::remote_threads::{list_remote_threads_for, MovedRemoteThread};
use super::state::{ThreadProgress, ThreadState};
use super::versions::{first_release, latest_release, Release};
use crate::acp::AcpApprovalLevel;
use crate::agents::launch_plan::create_agent_session_params_for_project;
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::{
    effective_lifecycle_state, presentation_activity, working_only_in_background,
};
use crate::server::{read_session_text, AppState};

const ROLLOUT_METADATA_KEY: &str = "coordinatorV2Rollout";

pub const CONVERT_COORDINATOR_TO_V2_ENDPOINT: &str = "/api/convertCoordinatorToV2";

pub const COORDINATOR_V2_ROLLOUT_ENDPOINTS: &[&str] = &[
    "/api/readCoordinatorsV2Notice",
    "/api/dismissCoordinatorsV2Notice",
    "/api/openCoordinatorsV2NumbersPage",
    CONVERT_COORDINATOR_TO_V2_ENDPOINT,
];

fn default_true() -> bool {
    true
}

/// Options for upgrading a v1 coordinator to v2 via `/api/convertCoordinatorToV2`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct UpgradeOptions {
    /// Convert immediately even while the coordinator or an active helper thread is busy.
    pub now: bool,
    /// Import open work, threads, asks, Live pages, suggestions, and reminder memory notes from v1.
    /// Goal, standing instructions, memory rules, and playbook overrides are never copied.
    #[serde(default = "default_true")]
    pub import_work: bool,
    /// Also move unattached sleeping and reported-finished unresolved threads when importing.
    pub include_sleeping: bool,
    /// Leave sleeping threads behind when importing.
    pub skip_sleeping: bool,
    /// Skip publishing the import summary Live page on the new v2 coordinator.
    pub no_page: bool,
    /// Skip sending the stop-and-forward handover message to the old v1 coordinator.
    pub no_note: bool,
    /// Hold the new v2 coordinator's opening message in its input box instead of auto-sending.
    pub hold_first_message: bool,
}

impl Default for UpgradeOptions {
    fn default() -> Self {
        Self {
            now: false,
            import_work: true,
            include_sleeping: false,
            skip_sleeping: false,
            no_page: false,
            no_note: false,
            hold_first_message: false,
        }
    }
}

impl UpgradeOptions {
    pub fn validate(&self) -> Result<(), DomainStateError> {
        if self.include_sleeping && self.skip_sleeping {
            return Err(DomainStateError::bad_request(
                "Pass either includeSleeping or skipSleeping, not both.",
            ));
        }
        Ok(())
    }

    fn is_default_queued(&self) -> bool {
        self.import_work
            && !self.include_sleeping
            && !self.skip_sleeping
            && !self.no_page
            && !self.no_note
            && !self.hold_first_message
    }
}

/// Async side effects emitted once a v1 -> v2 upgrade writes its database changes.
pub(crate) struct ConversionFollowup {
    pub old_note: Option<OldCoordinatorNote>,
    pub moved_remote_threads: Vec<MovedRemoteThread>,
    pub old_global_ref: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoordinatorVersion {
    V1,
    V2,
}

impl CoordinatorVersion {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V1 => "v1",
            Self::V2 => "v2",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "v1" | "1" => Some(Self::V1),
            "v2" | "2" => Some(Self::V2),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ConvertedTarget {
    pub project_id: String,
    pub session_id: String,
    pub global_ref: String,
    pub title: String,
    pub converted_at: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ConvertedOrigin {
    pub project_id: String,
    pub session_id: String,
    pub global_ref: String,
    pub title: String,
    /// Written by gxserver builds that published an import page (2026-12 v2 rollout); kept so
    /// their saved state round-trips for an older gxserver after going back. Unused now.
    pub import_page_id: String,
    pub import_page_url: String,
    pub import_completed: bool,
    pub converted_at: String,
    #[serde(default)]
    pub imported_work: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub imported_summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary_page_url: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct RolloutStore {
    notice_seen: bool,
    #[serde(default)]
    versions: BTreeMap<String, String>,
    #[serde(default)]
    queued: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    queued_options: BTreeMap<String, UpgradeOptions>,
    #[serde(default)]
    pub(super) silenced: BTreeMap<String, String>,
    #[serde(default)]
    pub(super) converted_to: BTreeMap<String, ConvertedTarget>,
    #[serde(default)]
    converted_from: BTreeMap<String, ConvertedOrigin>,
    /// `{ "<projectId>:<sessionId>": "<major.minor>" }`: the release each coordinator is on.
    #[serde(default)]
    pub(super) releases: BTreeMap<String, String>,
}

fn map_key(key: &SessionKey) -> String {
    format!("{}:{}", key.0, key.1)
}

fn parse_map_key(raw: &str) -> Option<SessionKey> {
    let (pid, sid) = raw.split_once(':')?;
    if pid.is_empty() || sid.is_empty() {
        return None;
    }
    Some((pid.to_string(), sid.to_string()))
}

pub(super) fn read_store(db: &Connection) -> RolloutStore {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [ROLLOUT_METADATA_KEY],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str::<RolloutStore>(&raw).ok())
    .unwrap_or_default()
}

static ROLLOUT_WRITE_GEN: AtomicU64 = AtomicU64::new(1);

pub(crate) fn rollout_write_generation() -> u64 {
    ROLLOUT_WRITE_GEN.load(Ordering::Acquire)
}

pub(super) fn write_store(db: &Connection, store: &RolloutStore) -> Result<(), DomainStateError> {
    let payload = serde_json::to_string(store).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not serialize coordinator v2 rollout state: {error}"),
    })?;
    db.execute(
        r#"
        INSERT INTO metadata (key, value, updatedAt)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
        "#,
        params![ROLLOUT_METADATA_KEY, payload, now_iso()],
    )
    .map_err(sql_error)?;
    ROLLOUT_WRITE_GEN.fetch_add(1, Ordering::AcqRel);
    Ok(())
}

fn move_map_entry<T>(map: &mut BTreeMap<String, T>, from_key: &str, to_key: &str) -> bool {
    let Some(value) = map.remove(from_key) else {
        return false;
    };
    map.insert(to_key.to_string(), value);
    true
}

fn rewrite_global_ref(existing: &str, to: &SessionKey) -> Option<String> {
    let mut parts = existing.split(':');
    let server_id = parts.next().filter(|s| !s.is_empty())?;
    let _project = parts.next()?;
    let _session = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    Some(crate::ids::create_global_session_ref(
        server_id, &to.0, &to.1,
    ))
}

/// Moves a closed coordinator's `coordinatorV2Rollout` entries onto the restored session and
/// updates any partner `converted_to` / `converted_from` pointer naming `from`. Called inside
/// `restore.rs`'s existing `Immediate` transaction so it never opens a nested transaction.
pub(super) fn carry_rollout_records(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), DomainStateError> {
    if from == to {
        return Ok(());
    }
    let from_key = map_key(from);
    let to_key = map_key(to);
    let mut store = read_store(db);
    let mut changed = false;
    changed |= move_map_entry(&mut store.versions, &from_key, &to_key);
    changed |= move_map_entry(&mut store.releases, &from_key, &to_key);
    changed |= move_map_entry(&mut store.queued, &from_key, &to_key);
    changed |= move_map_entry(&mut store.queued_options, &from_key, &to_key);
    changed |= move_map_entry(&mut store.silenced, &from_key, &to_key);
    changed |= move_map_entry(&mut store.converted_to, &from_key, &to_key);
    changed |= move_map_entry(&mut store.converted_from, &from_key, &to_key);
    for target in store.converted_to.values_mut() {
        if target.project_id == from.0 && target.session_id == from.1 {
            target.project_id = to.0.clone();
            target.session_id = to.1.clone();
            if let Some(updated_ref) = rewrite_global_ref(&target.global_ref, to) {
                target.global_ref = updated_ref;
            }
            changed = true;
        }
    }
    for origin in store.converted_from.values_mut() {
        if origin.project_id == from.0 && origin.session_id == from.1 {
            origin.project_id = to.0.clone();
            origin.session_id = to.1.clone();
            if let Some(updated_ref) = rewrite_global_ref(&origin.global_ref, to) {
                origin.global_ref = updated_ref;
            }
            changed = true;
        }
    }
    if changed {
        write_store(db, &store)?;
    }
    Ok(())
}

/// Version of `key`: pre-existing coordinators without an explicit `"v2"` stamp stay on `V1`.
pub fn coordinator_version(db: &Connection, key: &SessionKey) -> CoordinatorVersion {
    let store = read_store(db);
    match store.versions.get(&map_key(key)).map(String::as_str) {
        Some("v2") => CoordinatorVersion::V2,
        _ => CoordinatorVersion::V1,
    }
}

pub fn is_coordinator_v2(db: &Connection, key: &SessionKey) -> bool {
    coordinator_version(db, key) == CoordinatorVersion::V2
}

/// All coordinator keys currently stamped `"v2"`, read from `coordinatorV2Rollout` once.
pub fn v2_coordinator_keys(db: &Connection) -> std::collections::HashSet<SessionKey> {
    read_store(db)
        .versions
        .into_iter()
        .filter(|(_, version)| version == "v2")
        .filter_map(|(raw, _)| parse_map_key(&raw))
        .collect()
}

/// Stamps a converted coordinator as `v2`, on the newest v2 release.
pub fn mark_coordinator_v2(db: &Connection, key: &SessionKey) -> Result<(), DomainStateError> {
    stamp_coordinator(db, key, CoordinatorVersion::V2).map(|_| ())
}

/// Stamps a coordinator on `generation` at the newest release this app ships of it, and answers
/// that release.
pub fn stamp_coordinator(
    db: &Connection,
    key: &SessionKey,
    generation: CoordinatorVersion,
) -> Result<Release, DomainStateError> {
    let release = latest_release(generation);
    super::playbook::in_write_transaction(db, |db| {
        let mut store = read_store(db);
        store
            .versions
            .insert(map_key(key), generation.as_str().to_string());
        store.releases.insert(map_key(key), release.to_string());
        write_store(db, &store)
    })?;
    ROLLOUT_WRITE_GEN.fetch_add(1, Ordering::AcqRel);
    Ok(release)
}

/// The release `key` is on: the one recorded for it, or its generation's first (1.0, 2.0) when
/// it has none (recorded before versions existed) or one of another generation.
pub fn coordinator_release(db: &Connection, key: &SessionKey) -> Release {
    release_in(&read_store(db), key)
}

pub(super) fn version_in(store: &RolloutStore, key: &SessionKey) -> CoordinatorVersion {
    match store.versions.get(&map_key(key)).map(String::as_str) {
        Some("v2") => CoordinatorVersion::V2,
        _ => CoordinatorVersion::V1,
    }
}

pub(super) fn release_in(store: &RolloutStore, key: &SessionKey) -> Release {
    let key_str = map_key(key);
    let generation = match store.versions.get(&key_str).map(String::as_str) {
        Some("v2") => CoordinatorVersion::V2,
        _ => CoordinatorVersion::V1,
    };
    store
        .releases
        .get(&key_str)
        .and_then(|raw| Release::parse(raw))
        .filter(|release| release.generation() == Some(generation))
        .unwrap_or_else(|| first_release(generation))
}

/// Records that `key` is on `release` now.
pub fn set_coordinator_release(
    db: &Connection,
    key: &SessionKey,
    release: Release,
) -> Result<(), DomainStateError> {
    super::playbook::in_write_transaction(db, |db| {
        let mut store = read_store(db);
        store.releases.insert(map_key(key), release.to_string());
        write_store(db, &store)
    })?;
    ROLLOUT_WRITE_GEN.fetch_add(1, Ordering::AcqRel);
    Ok(())
}

/// Whether `key` is a v1 backup another coordinator was converted to v2 from.
pub fn is_converted_backup(db: &Connection, key: &SessionKey) -> bool {
    read_store(db).converted_to.contains_key(&map_key(key))
}

/// Whether `key` is a converted v1 backup whose open items and pings stay silenced.
pub fn is_v1_silenced(db: &Connection, key: &SessionKey) -> bool {
    read_store(db).silenced.contains_key(&map_key(key))
}

pub(crate) fn is_regular_open_coordinator(
    _db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    chief: Option<&SessionKey>,
) -> bool {
    if chief == Some(key) {
        return false;
    }
    let Ok(Some(session)) = repository.get_session(&key.0, &key.1) else {
        return false;
    };
    effective_lifecycle_state(&session) != "stopped"
        && session.pointer("/runtimeSettings/gbot").is_none()
}

/// `/api/readCoordinatorsV2Notice`: shown once on startup ONLY to users who still have a regular
/// open v1 coordinator. Every new coordinator is v2, so there is no news for anyone else.
pub fn read_v2_notice_state(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Result<Value, DomainStateError> {
    let store = read_store(db);
    let chief = crate::chief::read_record(db).map(|record| record.key());
    let records = list_coordinators(db)?;
    let mut v1_count = 0usize;
    let mut v2_count = 0usize;
    for record in &records {
        let key = record.key();
        if !is_regular_open_coordinator(db, repository, &key, chief.as_ref()) {
            continue;
        }
        if store.versions.get(&map_key(&key)).map(String::as_str) == Some("v2") {
            v2_count += 1;
        } else {
            v1_count += 1;
        }
    }
    let has_coordinators = (v1_count + v2_count) > 0;
    Ok(json!({
        "show": !store.notice_seen && v1_count > 0,
        "seen": store.notice_seen,
        "hasCoordinators": has_coordinators,
        "v1Count": v1_count,
        "v2Count": v2_count,
    }))
}

/// `/api/dismissCoordinatorsV2Notice`: permanently marks the startup notice as seen.
pub fn dismiss_v2_notice(db: &Connection) -> Result<Value, DomainStateError> {
    let mut store = read_store(db);
    store.notice_seen = true;
    write_store(db, &store)?;
    Ok(json!({ "ok": true, "seen": true }))
}

#[derive(Clone, Debug)]
pub struct CoordinatorIdleState {
    pub idle: bool,
    pub busy_coordinator: bool,
    pub busy_threads: Vec<(String, String, String)>,
}

pub(crate) fn coordinator_session_is_working(session: &Value, now: &str) -> bool {
    if effective_lifecycle_state(session).as_str() != "running" {
        return false;
    }
    if crate::accounts::api_errors::quick_retry_pending(session) {
        return true;
    }
    presentation_activity(session, now) == "working" && !working_only_in_background(session, now)
}

/// Shared local-thread busy check for `coordinator_idle_state` and `v2_upgrade_panel_value_cached`:
/// classifies through `classify_thread_live` (same as `thread_view` / Auto Sleep) and counts
/// active `Working`, non-crashed `Waiting`, and running `backgroundOnly` workers as busy
/// (CDXC:Coordinators 2026-12-27 Q1135 RT-4).
fn local_thread_is_busy(thread: &super::records::ThreadRecord, session: &Value, now: &str) -> bool {
    let state = super::live::classify_thread_live(
        Some(session),
        ThreadProgress {
            resolved: thread.is_resolved(),
            has_run: thread.observed_working || thread.reported_at.is_some(),
        },
        now,
    );
    let crashed =
        crate::session_self_heal::attention_detail(&thread.project_id, &thread.session_id)
            .is_some();
    let running_background = crate::presentation::effective_lifecycle_state(session) == "running"
        && !crashed
        && presentation_activity(session, now) == "working";
    let active_waiting = matches!(state, ThreadState::Waiting) && !crashed;
    matches!(state, ThreadState::Working) || active_waiting || running_background
}

/// Checks whether a coordinator and every active (non-resolved, non-sleeping, non-stopped)
/// attached local or remote helper thread are idle. Sleeping, unreachable, and finished threads
/// do not block conversion.
pub fn coordinator_idle_state(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> CoordinatorIdleState {
    let now = now_iso();
    let busy_coordinator = repository
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()
        .is_some_and(|session| coordinator_session_is_working(&session, &now));

    let mut busy_threads = Vec::new();
    if let Ok(threads) = list_threads_for(db, &key.0, &key.1) {
        for thread in threads {
            if thread.is_resolved() {
                continue;
            }
            let Ok(Some(session)) = repository.get_session(&thread.project_id, &thread.session_id)
            else {
                continue;
            };
            if local_thread_is_busy(&thread, &session, &now) {
                busy_threads.push((
                    thread.project_id,
                    thread.session_id,
                    session_title_of(&session),
                ));
            }
        }
    }
    if let Ok(remote_threads) = list_remote_threads_for(db, key) {
        for thread in remote_threads {
            if thread.resolved_at.is_some() {
                continue;
            }
            if thread
                .last_state
                .as_deref()
                .is_some_and(super::auto_sleep::thread_state_keeps_coordinator_awake)
            {
                let title = if thread.title.trim().is_empty() {
                    thread.global_ref()
                } else {
                    let computer = crate::connected_computers::find(&thread.server_id)
                        .map(|computer| computer.name)
                        .unwrap_or_else(|| thread.server_id.clone());
                    format!("{} (on {})", thread.title.trim(), computer)
                };
                busy_threads.push((thread.project_id, thread.session_id, title));
            }
        }
    }

    CoordinatorIdleState {
        idle: !busy_coordinator && busy_threads.is_empty(),
        busy_coordinator,
        busy_threads,
    }
}

fn build_v2_upgrade_panel_json(
    store: &RolloutStore,
    key: &SessionKey,
    version: CoordinatorVersion,
    eligible: bool,
    idle_info: CoordinatorIdleState,
) -> Value {
    let key_str = map_key(key);
    let converted_to = store.converted_to.get(&key_str);
    let converted_from = store.converted_from.get(&key_str);
    let silenced = store.silenced.contains_key(&key_str);
    let queued_at = store.queued.get(&key_str).cloned();

    let mut out = json!({
        "version": version.as_str(),
        "release": release_in(store, key).to_string(),
        "eligible": eligible,
        "queued": queued_at.is_some() && eligible,
        "idle": idle_info.idle,
        "busyCoordinator": idle_info.busy_coordinator,
        "busyThreadCount": idle_info.busy_threads.len(),
        "silenced": silenced,
    });
    if let Some(at) = queued_at.filter(|_| eligible) {
        out["queuedAt"] = json!(at);
    }
    if !idle_info.busy_threads.is_empty() {
        out["busyThreads"] = json!(idle_info
            .busy_threads
            .iter()
            .map(|(pid, sid, title)| json!({
                "projectId": pid,
                "sessionId": sid,
                "title": title,
            }))
            .collect::<Vec<_>>());
    }
    if let Some(target) = converted_to {
        out["convertedTo"] = json!({
            "projectId": target.project_id,
            "sessionId": target.session_id,
            "globalRef": target.global_ref,
            "title": target.title,
        });
    }
    if let Some(origin) = converted_from {
        out["convertedFrom"] = json!({
            "projectId": origin.project_id,
            "sessionId": origin.session_id,
            "globalRef": origin.global_ref,
            "title": origin.title,
        });
    }
    out
}

/// Panel-rebuild variant of [`v2_upgrade_panel_value`] that reuses the already-loaded
/// `RolloutStore`, `chief`, coordinator session, grouped threads, and per-tick session cache
/// instead of re-reading SQLite per coordinator.
#[allow(clippy::too_many_arguments)]
pub(super) fn v2_upgrade_panel_value_cached(
    store: &RolloutStore,
    chief: Option<&SessionKey>,
    key: &SessionKey,
    coordinator_session: Option<&Value>,
    local_threads: &[&Arc<super::records::ThreadRecord>],
    remote_threads: &[&super::remote_threads::RemoteThreadRecord],
    sessions: &mut super::session_cache::TickSessionCache<'_>,
    now: &str,
) -> Value {
    let key_str = map_key(key);
    let version = version_in(store, key);
    let regular = chief != Some(key)
        && coordinator_session.is_some_and(|session| {
            effective_lifecycle_state(session) != "stopped"
                && session.pointer("/runtimeSettings/gbot").is_none()
        });
    let eligible =
        regular && version == CoordinatorVersion::V1 && !store.converted_to.contains_key(&key_str);

    let idle_info = if eligible {
        let busy_coordinator =
            coordinator_session.is_some_and(|session| coordinator_session_is_working(session, now));
        let mut busy_threads = Vec::new();
        for thread in local_threads {
            if thread.is_resolved() {
                continue;
            }
            let Some(session) = sessions.get(&thread.key()) else {
                continue;
            };
            if local_thread_is_busy(thread, &session, now) {
                busy_threads.push((
                    thread.project_id.clone(),
                    thread.session_id.clone(),
                    session_title_of(&session),
                ));
            }
        }
        for thread in remote_threads {
            if thread.resolved_at.is_some() {
                continue;
            }
            if thread
                .last_state
                .as_deref()
                .is_some_and(super::auto_sleep::thread_state_keeps_coordinator_awake)
            {
                let title = if thread.title.trim().is_empty() {
                    thread.global_ref()
                } else {
                    let computer = crate::connected_computers::find(&thread.server_id)
                        .map(|computer| computer.name)
                        .unwrap_or_else(|| thread.server_id.clone());
                    format!("{} (on {})", thread.title.trim(), computer)
                };
                busy_threads.push((thread.project_id.clone(), thread.session_id.clone(), title));
            }
        }
        CoordinatorIdleState {
            idle: !busy_coordinator && busy_threads.is_empty(),
            busy_coordinator,
            busy_threads,
        }
    } else {
        CoordinatorIdleState {
            idle: true,
            busy_coordinator: false,
            busy_threads: Vec::new(),
        }
    };

    build_v2_upgrade_panel_json(store, key, version, eligible, idle_info)
}

/// Additive `v2Upgrade` summary attached to `coordinatorThreads` (`panel.rs`), read by desktop,
/// GPUI web, and phone chat cores (`packages/gx-chat-core`).
pub fn v2_upgrade_panel_value(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Value {
    let store = read_store(db);
    let key_str = map_key(key);
    let version = version_in(&store, key);
    let chief = crate::chief::read_record(db).map(|record| record.key());
    let regular = is_regular_open_coordinator(db, repository, key, chief.as_ref());
    let eligible =
        regular && version == CoordinatorVersion::V1 && !store.converted_to.contains_key(&key_str);

    let idle_info = if eligible {
        coordinator_idle_state(db, repository, key)
    } else {
        CoordinatorIdleState {
            idle: true,
            busy_coordinator: false,
            busy_threads: Vec::new(),
        }
    };

    build_v2_upgrade_panel_json(&store, key, version, eligible, idle_info)
}

pub fn queued_v2_upgrades(db: &Connection) -> Vec<SessionKey> {
    let store = read_store(db);
    store
        .queued
        .keys()
        .filter_map(|raw| parse_map_key(raw))
        .collect()
}

pub fn cancel_v2_upgrade(db: &Connection, key: &SessionKey) -> Result<bool, DomainStateError> {
    let mut store = read_store(db);
    let key_str = map_key(key);
    let removed = store.queued.remove(&key_str).is_some();
    let removed_opts = store.queued_options.remove(&key_str).is_some();
    if removed || removed_opts {
        write_store(db, &store)?;
    }
    Ok(removed)
}

fn clean_coordinator_title(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(stripped) = trimmed.strip_suffix(" (v1 backup)") {
        let base = stripped.trim();
        if !base.is_empty() {
            return base.to_string();
        }
    }
    if trimmed.is_empty() {
        "Coordinator".to_string()
    } else {
        trimmed.to_string()
    }
}

fn plural_count(count: u64, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

fn format_import_counts_summary(counts: &Value) -> String {
    let mut parts = Vec::new();
    let work_items = counts["workItems"].as_u64().unwrap_or(0);
    if work_items > 0 {
        parts.push(plural_count(work_items, "work item", "work items"));
    }
    let threads = counts["threads"].as_u64().unwrap_or(0);
    if threads > 0 {
        parts.push(plural_count(threads, "thread", "threads"));
    }
    let pings = counts["todos"].as_u64().unwrap_or(0) + counts["forms"].as_u64().unwrap_or(0);
    if pings > 0 {
        parts.push(plural_count(pings, "open ping", "open pings"));
    }
    let pages = counts["pages"].as_u64().unwrap_or(0);
    if pages > 0 {
        parts.push(plural_count(pages, "Live page", "Live pages"));
    }
    let coming = counts["comingPages"].as_u64().unwrap_or(0);
    if coming > 0 {
        parts.push(plural_count(coming, "coming page", "coming pages"));
    }
    let suggestions = counts["suggestions"].as_u64().unwrap_or(0);
    if suggestions > 0 {
        parts.push(plural_count(suggestions, "suggestion", "suggestions"));
    }
    let reminders = counts["reminders"].as_u64().unwrap_or(0);
    if reminders > 0 {
        parts.push(plural_count(reminders, "reminder", "reminders"));
    }
    let statuses = counts["statuses"].as_u64().unwrap_or(0);
    if statuses > 0 {
        parts.push(plural_count(statuses, "unread status", "unread statuses"));
    }
    parts.join(", ")
}

/// The one line a converted v2 coordinator's first reply adds after the hello line: summarizes
/// whether open work already moved over without v1 instructions, and says it can pull facts or
/// past chat from the old coordinator when asked. `None` for a coordinator not converted from v1.
pub fn bring_back_line(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Option<String> {
    let store = read_store(db);
    let origin = store.converted_from.get(&map_key(key))?;
    let backup_open = repository
        .get_session(&origin.project_id, &origin.session_id)
        .ok()
        .flatten()
        .is_some_and(|session| effective_lifecycle_state(&session) != "stopped");
    Some(
        if origin.imported_work && !origin.imported_summary.is_empty() {
            if backup_open {
                format!(
                "Your open work ({}) moved over without v1 instructions or playbook rules; ask me any time to pull facts or past chat from \"{}\".",
                origin.imported_summary, origin.title
            )
            } else {
                format!(
                "Your open work ({}) moved over without v1 instructions or playbook rules; ask me any time to pull facts or past chat from your old coordinator.",
                origin.imported_summary
            )
            }
        } else if backup_open {
            format!(
            "I did not copy your old coordinator's v1 instructions or playbook rules; ask me any time to pull open work, threads, pages, or past chat facts from \"{}\".",
            origin.title
        )
        } else {
            "I did not copy your old coordinator's v1 instructions or playbook rules; ask me any time to pull open work, threads, pages, or past chat facts from your old coordinator.".to_string()
        },
    )
}

fn build_v1_stop_and_forward_note(
    clean_title: &str,
    old_ref: &str,
    new_ref: &str,
    import_work: bool,
    summary_bits: &str,
    skipped_sleeping: u64,
    import_error: Option<&str>,
) -> String {
    let sleeping_tail = if skipped_sleeping > 0 {
        format!(
            " {} left behind unless imported later with --include-sleeping.",
            plural_count(
                skipped_sleeping,
                "unattached sleeping thread was",
                "unattached sleeping threads were",
            )
        )
    } else {
        String::new()
    };
    let moved_sentence = if !import_work {
        "Open work was not imported automatically (--no-import).".to_string()
    } else if import_error.is_some() {
        format!(
            "Automatic import could not finish; the new v2 coordinator can pull open work with `ghostex coordinator import {old_ref}`."
        )
    } else if summary_bits.is_empty() {
        format!("No open work needed moving.{sleeping_tail}")
    } else {
        format!("Your open work ({summary_bits}) moved there.{sleeping_tail}")
    };
    format!(
        "Ghostex coordinator upgrade: you have been upgraded to v2 coordinator \"{clean_title}\" ({new_ref}). \
         {moved_sentence} \
         Stop taking new work here and do not start new threads. \
         If any new request, message, or thread report arrives in this chat, forward it to {new_ref} with `ghostex agents send {new_ref} \"<message>\"` \
         (pass task facts and data only; never forward your v1 playbook, standing instructions, memory rules, or how-to-work text). \
         Your v1 goal, standing instructions, memory rules, and playbook overrides were intentionally not copied."
    )
}

fn build_v2_upgrade_first_request(
    backup_title: &str,
    old_ref: &str,
    import_work: bool,
    summary_bits: &str,
    skipped_sleeping: u64,
    summary_page: Option<(&str, &str)>,
    import_error: Option<&str>,
    old_notified: bool,
) -> String {
    let backup_note = if old_notified {
        format!(
            "You replace the v1 coordinator \"{backup_title}\" ({old_ref}), which stays open as a silenced backup and has been told to stop taking new work and forward anything new to you."
        )
    } else {
        format!(
            "You replace the v1 coordinator \"{backup_title}\" ({old_ref}), which stays open as a silenced backup."
        )
    };
    let import_note = if !import_work {
        format!(
            " You start without auto-import (--no-import): nothing was moved yet. Bring open work over any time with `ghostex coordinator import {old_ref}` (`--dry-run` to preview, `--include-sleeping` for sleeping threads)."
        )
    } else if let Some(err) = import_error {
        format!(
            " Automatic import from {old_ref} did not finish ({err}); run `ghostex coordinator import {old_ref}` to bring open work over."
        )
    } else if summary_bits.is_empty() {
        let sleeping = if skipped_sleeping > 0 {
            format!(
                " {} stayed behind; import them with `ghostex coordinator import {old_ref} --include-sleeping` if asked.",
                plural_count(
                    skipped_sleeping,
                    "unattached sleeping thread",
                    "unattached sleeping threads",
                )
            )
        } else {
            String::new()
        };
        format!(" No open work needed moving from {old_ref}.{sleeping}")
    } else {
        let page_bit = match summary_page {
            Some((title, url)) if !url.is_empty() => format!(
                " Summary Live page: [{title}]({url}) (include this link in your first reply so the user can review everything that moved)."
            ),
            _ => String::new(),
        };
        let sleeping_bit = if skipped_sleeping > 0 {
            format!(
                " {} stayed behind; bring them with `ghostex coordinator import {old_ref} --include-sleeping` if asked.",
                plural_count(
                    skipped_sleeping,
                    "unattached sleeping thread",
                    "unattached sleeping threads",
                )
            )
        } else {
            String::new()
        };
        format!(" Open work already moved over: {summary_bits}.{page_bit}{sleeping_bit}")
    };
    format!(
        "{backup_note}{import_note} \
         Goal, standing instructions, memory rules, and playbook overrides from {old_ref} were NOT copied. \
         Take ONLY data from v1 (open work, threads, Live pages, asks, suggestions, reminders, and factual history via `ghostex work list --session {old_ref}` or `ghostex read-session-chat {old_ref} --all --format text`). \
         NEVER copy or adopt {old_ref}'s v1 playbook, standing instructions, memory rules, or any \"how to work\" text; follow only your v2 guide (`ghostex coordinator guide`). \
         Read your guide, run `ghostex coordinator status` and start your first reply with its First reply lines, then wait for the user."
    )
}

/// Queues or immediately executes upgrading a v1 coordinator to v2 (importing open work by default
/// without copying v1 instructions, memory rules, or playbook overrides).
pub(crate) fn request_v1_to_v2_conversion(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    cancel: bool,
    options: &UpgradeOptions,
) -> Result<(Value, Option<ConversionFollowup>), DomainStateError> {
    if cancel {
        let was_queued = cancel_v2_upgrade(db, key)?;
        for (pid, sid) in super::panel::refresh_coordinator_panels(db, repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
        }
        return Ok((
            json!({
                "status": "cancelled",
                "wasQueued": was_queued,
                "projectId": key.0,
                "sessionId": key.1,
            }),
            None,
        ));
    }

    options.validate()?;

    let Some(_record) = read_coordinator(db, &key.0, &key.1)? else {
        return Err(DomainStateError::not_found(
            "That session is not a coordinator.",
        ));
    };
    let chief = crate::chief::read_record(db).map(|record| record.key());
    if !is_regular_open_coordinator(db, repository, key, chief.as_ref()) {
        return Err(DomainStateError::bad_request(
            "Only an open project coordinator can be upgraded to v2.",
        ));
    }

    let store = read_store(db);
    let key_str = map_key(key);
    if let Some(target) = store.converted_to.get(&key_str) {
        return Ok((
            json!({
                "status": "alreadyConverted",
                "newProjectId": target.project_id,
                "newSessionId": target.session_id,
                "newSessionRef": target.global_ref,
                "newTitle": target.title,
            }),
            None,
        ));
    }
    if store.versions.get(&key_str).map(String::as_str) == Some("v2") {
        return Ok((
            json!({
                "status": "alreadyV2",
                "projectId": key.0,
                "sessionId": key.1,
            }),
            None,
        ));
    }

    let idle_info = coordinator_idle_state(db, repository, key);
    if !idle_info.idle && !options.now {
        let mut next = store;
        let queued_at = next
            .queued
            .entry(key_str.clone())
            .or_insert_with(now_iso)
            .clone();
        if options.is_default_queued() {
            next.queued_options.remove(&key_str);
        } else {
            let mut saved = options.clone();
            saved.now = false;
            next.queued_options.insert(key_str, saved);
        }
        write_store(db, &next)?;
        for (pid, sid) in super::panel::refresh_coordinator_panels(db, repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
        }
        return Ok((
            json!({
                "status": "queued",
                "queuedAt": queued_at,
                "busyCoordinator": idle_info.busy_coordinator,
                "busyThreadCount": idle_info.busy_threads.len(),
                "busyThreads": idle_info
                    .busy_threads
                    .iter()
                    .map(|(pid, sid, title)| json!({
                        "projectId": pid,
                        "sessionId": sid,
                        "title": title,
                    }))
                    .collect::<Vec<_>>(),
            }),
            None,
        ));
    }

    let (result, followup) =
        execute_v1_to_v2_conversion(state, db, repository, key, options, !idle_info.idle)?;
    Ok((result, Some(followup)))
}

/// Runs all queued v1 -> v2 conversions whose coordinator and active awake helper threads are now
/// idle. Called by the coordinator supervisor tick.
pub(crate) fn run_ready_queued_conversions(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Vec<(Value, ConversionFollowup)> {
    let mut converted = Vec::new();
    for key in queued_v2_upgrades(db) {
        let store = read_store(db);
        let key_str = map_key(&key);
        if store.converted_to.contains_key(&key_str)
            || store.versions.get(&key_str).map(String::as_str) == Some("v2")
        {
            let _ = cancel_v2_upgrade(db, &key);
            continue;
        }
        let chief = crate::chief::read_record(db).map(|record| record.key());
        if !is_regular_open_coordinator(db, repository, &key, chief.as_ref()) {
            let _ = cancel_v2_upgrade(db, &key);
            continue;
        }
        // Stopped for its move to another computer it is idle too, and its successor here would be
        // a second one beside the one there.
        if crate::coordinator_move::refuse_away(db, &key).is_err() {
            continue;
        }
        if !coordinator_idle_state(db, repository, &key).idle {
            continue;
        }
        let options = store
            .queued_options
            .get(&key_str)
            .cloned()
            .unwrap_or_default();
        if let Ok(outcome) =
            execute_v1_to_v2_conversion(state, db, repository, &key, &options, false)
        {
            converted.push(outcome);
        }
    }
    converted
}

/// Populates `req` with the agent, active model/effort, account, session mode, and launch
/// settings of `source_session` so a v2 upgrade or role handoff keeps the coordinator's chosen
/// model instead of falling back to the global default (GitHub #2797).
pub(super) fn populate_successor_session_create_params(
    req: &mut Map<String, Value>,
    project: &Value,
    source_session: &Value,
    source_key: &SessionKey,
) {
    if let Some(agent_id) = source_session
        .get("agentId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        req.insert("agentId".to_string(), json!(agent_id));
    }

    let runtime = source_session
        .get("runtimeSettings")
        .and_then(Value::as_object);
    let source_launch = source_session
        .get("launchSettings")
        .and_then(Value::as_object);

    let read_non_empty = |map: Option<&Map<String, Value>>, key: &str| {
        map.and_then(|m| m.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let non_placeholder = |value: Option<String>| {
        value.filter(|v| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(v))
    };

    let family = crate::agents::session_agent_family_id(project, source_session).or_else(|| {
        source_session
            .get("agentId")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    });
    let agent_session_id = source_session
        .get("agentSessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let live_pin = family.as_deref().and_then(|fam| {
        crate::agent_model_pins::session_choice(&source_key.0, &source_key.1, fam, agent_session_id)
    });
    let pin_obj = runtime
        .and_then(|rt| rt.get(crate::agent_model_pins::SESSION_PIN_KEY))
        .and_then(Value::as_object);
    let pin_model = non_placeholder(read_non_empty(pin_obj, "model"));
    let pin_effort = read_non_empty(pin_obj, "effort");
    let legacy_model = non_placeholder(read_non_empty(runtime, "agentModel"));
    let legacy_effort = read_non_empty(runtime, "agentEffort");
    let source_cmd = read_non_empty(source_launch, "agentCommand")
        .or_else(|| read_non_empty(runtime, "agentCommand"));
    let (cmd_model, cmd_effort) = family
        .as_deref()
        .zip(source_cmd.as_deref())
        .map(|(fam, cmd)| crate::acp::spec::extract_safe_model_and_effort_from_command(fam, cmd))
        .unwrap_or((None, None));
    let cmd_model = non_placeholder(cmd_model);

    let (chosen_model, chosen_effort) =
        if let Some(model) = non_placeholder(live_pin.as_ref().map(|p| p.model.clone())) {
            let effort = live_pin
                .as_ref()
                .and_then(|p| p.effort.clone())
                .filter(|e| !e.trim().is_empty())
                .or_else(|| {
                    (pin_model.as_deref() == Some(model.as_str()))
                        .then(|| pin_effort.clone())
                        .flatten()
                });
            (Some(model), effort)
        } else if let Some(model) = pin_model {
            (Some(model), pin_effort.or(legacy_effort).or(cmd_effort))
        } else if let Some(model) = legacy_model {
            (Some(model), legacy_effort.or(cmd_effort))
        } else {
            (cmd_model, cmd_effort)
        };

    if let Some(model) = chosen_model {
        req.insert("agentModel".to_string(), json!(model));
    }
    if let Some(effort) = chosen_effort {
        req.insert("agentEffort".to_string(), json!(effort));
    }

    if let Some(runtime) = runtime {
        for key_name in ["account", "agentSessionMode"] {
            if let Some(val) = runtime.get(key_name) {
                if !val.is_null() {
                    req.insert(key_name.to_string(), val.clone());
                }
            }
        }
        if !req.contains_key("account") {
            if let Some(account_id) = read_non_empty(Some(runtime), "accountId") {
                let rt = req
                    .entry("runtimeSettings".to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(rt_obj) = rt.as_object_mut() {
                    rt_obj.insert("accountId".to_string(), json!(account_id));
                }
            }
        }
    }

    let mut launch_settings = Map::new();
    for key_name in ["agentCommand", "icon"] {
        if let Some(val) =
            read_non_empty(source_launch, key_name).or_else(|| read_non_empty(runtime, key_name))
        {
            launch_settings.insert(key_name.to_string(), json!(val));
        }
    }
    if !launch_settings.is_empty() {
        req.insert("launchSettings".to_string(), Value::Object(launch_settings));
    }
}

/// Describes a model or effort that could not be carried onto a successor coordinator session
/// because the target agent's launch validator rejected it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelFallbackInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped_effort: Option<String>,
}

impl ModelFallbackInfo {
    pub fn is_empty(&self) -> bool {
        self.dropped_model.is_none() && self.dropped_effort.is_none()
    }

    pub fn describe(&self) -> Option<String> {
        match (&self.dropped_model, &self.dropped_effort) {
            (Some(model), Some(effort)) => Some(format!(
                "Model and effort fell back to default ({model} / {effort} could not be carried)."
            )),
            (Some(model), None) => Some(format!(
                "Model fell back to default ({model} could not be carried)."
            )),
            (None, Some(effort)) => Some(format!(
                "Effort fell back to default ({effort} could not be carried)."
            )),
            (None, None) => None,
        }
    }
}

/// Result of resolving a successor coordinator's launch parameters, including any model/effort
/// fallback and approval-level carry notice.
#[derive(Debug)]
pub(crate) struct SuccessorSessionParams {
    pub(crate) create_params: Map<String, Value>,
    pub(crate) model_fallback: Option<ModelFallbackInfo>,
    pub(crate) approval_not_raised: Option<String>,
}

pub(crate) fn approval_level_from_terminal_command(
    family: &str,
    command: &str,
) -> crate::acp::AcpApprovalLevel {
    use crate::acp::approval::AcpApprovalLevel;
    // Explicit full-access CLI flags win even if an auto flag also appears on the same command
    // line (e.g. `--permission-mode auto --dangerously-skip-permissions`).
    if crate::acp::spec::owner_command_requests_full_access(family, Some(command)) {
        return AcpApprovalLevel::FullAccess;
    }
    // Check explicit Auto / AutoEdits flags next (some such as `--approve-for-me` or
    // `--auto-review` are also flagged by `command_has_accept_all_flag` as above Ask).
    let tokens = crate::acp::spec::tokenize_cli_command(command);
    for idx in 0..tokens.len() {
        let tok = tokens[idx].as_str();
        let next = tokens.get(idx + 1).map(String::as_str);
        if tok == "--approve-for-me"
            || tok == "--auto-review"
            || tok == "--permission-mode=auto"
            || tok == "--mode=auto"
            || (matches!(tok, "--permission-mode" | "--mode") && next == Some("auto"))
        {
            return AcpApprovalLevel::Auto;
        }
        if tok == "--permission-mode=acceptEdits"
            || (tok == "--permission-mode" && next == Some("acceptEdits"))
        {
            return AcpApprovalLevel::AutoEdits;
        }
    }
    // Check Ghostex's comprehensive cross-agent accept-all detector (covers antigravity, copilot,
    // cursor, codex `-c approval_policy=never`/`--full-auto`/`danger-full-access`, zcode, pi,
    // omp, dsh, claude, kiro, grok, etc.).
    if crate::acp::approval::command_has_accept_all_flag(command) {
        return AcpApprovalLevel::FullAccess;
    }
    AcpApprovalLevel::Ask
}

/// The level a chat runs at, when its row says so.
fn source_saved_approval_level(
    project: &Value,
    source_session: &Value,
) -> Option<crate::acp::AcpApprovalLevel> {
    use crate::acp::approval::{
        is_accept_all_auto_value, is_accept_all_disabled_value, is_accept_all_enabled_value,
        saved_level_counts, AcpApprovalLevel, SESSION_ACP_APPROVAL_LEVEL_KEY,
    };
    let runtime = source_session
        .get("runtimeSettings")
        .and_then(Value::as_object);
    if let Some(rt) = runtime {
        if saved_level_counts(rt) {
            if let Some(level) = rt
                .get(SESSION_ACP_APPROVAL_LEVEL_KEY)
                .and_then(Value::as_str)
                .and_then(AcpApprovalLevel::parse)
            {
                return Some(level);
            }
        }
    }
    let launch_accept_all = source_session
        .pointer("/launchSettings/acceptAllMode")
        .and_then(Value::as_str);
    if is_accept_all_disabled_value(launch_accept_all) {
        return Some(AcpApprovalLevel::Ask);
    }
    if is_accept_all_auto_value(launch_accept_all) {
        return Some(AcpApprovalLevel::Auto);
    }
    if is_accept_all_enabled_value(launch_accept_all) {
        return Some(AcpApprovalLevel::FullAccess);
    }
    // Also inspect the actual launch command recorded on a Terminal or Native source session so
    // a Terminal coordinator that started without skip-permissions cannot silently widen on handoff.
    if let Some(cmd) = source_session
        .pointer("/launchSettings/agentLaunchPlan/command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let is_acp = runtime
            .and_then(|rt| rt.get(crate::acp::SESSION_ACP_ACTIVE_KEY))
            .and_then(Value::as_bool)
            == Some(true);
        if is_acp {
            return Some(
                crate::acp::acp_approval_level_from_launch_command(cmd)
                    .unwrap_or(AcpApprovalLevel::Ask),
            );
        }
        let family = crate::agents::session_agent_family_id(project, source_session)
            .or_else(|| {
                source_session
                    .get("agentId")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        return Some(approval_level_from_terminal_command(&family, cmd));
    }
    None
}

/// The level a chat made from `create_params` starts at.
fn resolved_approval_level(
    project: &Value,
    create_params: &Map<String, Value>,
) -> crate::acp::AcpApprovalLevel {
    use crate::acp::approval::{AcpApprovalLevel, SESSION_ACP_APPROVAL_LEVEL_KEY};
    let runtime = create_params
        .get("runtimeSettings")
        .and_then(Value::as_object);
    let is_acp = runtime
        .and_then(|rt| rt.get(crate::acp::SESSION_ACP_ACTIVE_KEY))
        .and_then(Value::as_bool)
        == Some(true);
    if is_acp {
        if let Some(level) = runtime
            .and_then(|rt| rt.get(SESSION_ACP_APPROVAL_LEVEL_KEY))
            .and_then(Value::as_str)
            .and_then(AcpApprovalLevel::parse)
        {
            return level;
        }
        if let Some(cmd) = create_params
            .get("launchSettings")
            .and_then(|ls| ls.pointer("/agentLaunchPlan/command"))
            .and_then(Value::as_str)
        {
            return crate::acp::acp_approval_level_from_launch_command(cmd)
                .unwrap_or(AcpApprovalLevel::Ask);
        }
        return AcpApprovalLevel::Ask;
    }
    // Terminal launch: inspect the actual CLI command produced by `launch_plan.rs`.
    let cmd = create_params
        .get("launchSettings")
        .and_then(|ls| ls.pointer("/agentLaunchPlan/command"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let create_value = Value::Object(create_params.clone());
    let family = crate::agents::session_agent_family_id(project, &create_value)
        .or_else(|| {
            create_params
                .get("agentId")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    approval_level_from_terminal_command(&family, cmd)
}

/// How much an agent does without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Allowed {
    /// The level of its chat.
    pub(crate) chat: AcpApprovalLevel,
    /// The most the agent's own saved Command turns off, whatever level the chat has. A Native
    /// chat whose own mode asks runs without those switches (`native_command_level`).
    pub(crate) command: AcpApprovalLevel,
}

impl Allowed {
    /// What the agent of the chat `session` does now. Its row's launch was written when the chat
    /// was made and a later wake goes by the settings of that day, so the lower of both counts.
    pub(crate) fn of_chat(
        db: &Connection,
        project: &Value,
        session: &Value,
    ) -> Result<Self, DomainStateError> {
        let with_agents = crate::agents::project_with_global_agent_list(db, project);
        let project = with_agents.as_ref().unwrap_or(project);
        let settings = crate::agents::read_agent_settings(db)?;
        let agent_id = read_session_text(session, "agentId").unwrap_or_default();
        let launch = crate::agents::object_field(session, "launchSettings");
        let config = crate::agents::resolve_project_agent_config(project, &agent_id, Some(&launch));
        let family =
            crate::agents::resume_agent_family_id(Some(agent_id.clone()), &config, &launch)
                .unwrap_or_else(|| agent_id.clone());
        let today = crate::acp::approval::resolve_explicit_starting_level_in(
            &family,
            &crate::agents::object_field(session, "runtimeSettings"),
            &config,
            &launch,
            &settings,
            Some(project),
        )
        .unwrap_or_default();
        let by_row = source_saved_approval_level(project, session);
        let not_above_row = |level| by_row.map_or(level, |by_row| lower(by_row, level));
        let command = if crate::acp::session_is_acp(session) {
            native_command_level(project, session)
        } else {
            let level = crate::agents::permission_level::launch_level(&settings, project);
            not_above_row(typed_command_level(
                &agent_id, &family, &config, &launch, level,
            ))
        };
        Ok(Self {
            chat: not_above_row(today),
            command,
        })
    }

    /// What a chat made from `create_params` starts with.
    pub(crate) fn at_start(
        db: &Connection,
        project: &Value,
        create_params: &Map<String, Value>,
    ) -> Self {
        let with_agents = crate::agents::project_with_global_agent_list(db, project);
        let project = with_agents.as_ref().unwrap_or(project);
        Self {
            chat: resolved_approval_level(project, create_params),
            command: native_command_level(project, &Value::Object(create_params.clone())),
        }
    }

    /// Whether a chat made from `create_params` does nothing unasked that one with this asked for.
    pub(crate) fn lets_start(
        self,
        db: &Connection,
        project: &Value,
        create_params: &Map<String, Value>,
    ) -> bool {
        let start = Self::at_start(db, project, create_params);
        let all = higher(self.chat, self.command);
        // A Terminal's launch line says everything, the agent's Command included.
        let in_native = crate::acp::session_is_acp(&Value::Object(create_params.clone()));
        let chat = if in_native { self.chat } else { all };
        lower(start.chat, chat) == start.chat && lower(start.command, all) == start.command
    }
}

fn lower(one: AcpApprovalLevel, other: AcpApprovalLevel) -> AcpApprovalLevel {
    let at = |level: AcpApprovalLevel| AcpApprovalLevel::ALL.iter().position(|it| *it == level);
    if at(one) <= at(other) {
        one
    } else {
        other
    }
}

fn higher(one: AcpApprovalLevel, other: AcpApprovalLevel) -> AcpApprovalLevel {
    if lower(one, other) == one {
        other
    } else {
        one
    }
}

/// [`Allowed::command`] of a Native chat, a session's row or what one is made of: what the agent's
/// own Command turns off with every switch typed into it, for the launch only names it. Ask for an
/// agent without one and for a Terminal.
///
/// The host takes the switches that skip asking out where the chat's own mode asks
/// (acp/custom_command.rs), so for such a chat this says more than it does. Nothing wider starts by
/// that only because a successor always has the same agent
/// (`populate_successor_session_create_params`): the same mode and Command decide both sides. A
/// handover that may name another agent has to read the mode here too.
fn native_command_level(project: &Value, chat: &Value) -> AcpApprovalLevel {
    let agent_id = chat.get("agentId").and_then(Value::as_str);
    crate::acp::session_acp_family(chat)
        .and_then(|family| {
            let command =
                crate::agents::native_own_command(project, agent_id.unwrap_or_default(), &family)?;
            Some(approval_level_from_terminal_command(&family, &command))
        })
        .unwrap_or_default()
}

/// [`Allowed::command`] of a Terminal chat that woke now: the switches typed into the agent's
/// Command in Settings, without those a start takes out because its chat or the computer asks.
fn typed_command_level(
    agent_id: &str,
    family: &str,
    config: &Map<String, Value>,
    launch: &Map<String, Value>,
    level: ghostex_settings_catalog::permission_level::PermissionLevel,
) -> AcpApprovalLevel {
    use crate::agents::read_text_from_map;
    let Some(command) = read_text_from_map(config, "command") else {
        return AcpApprovalLevel::Ask;
    };
    let takes_out = [config, launch].into_iter().any(|settings| {
        let mode = crate::agents::permission_level::mode_or_level(
            read_text_from_map(settings, "acceptAllMode"),
            level,
        );
        matches!(mode.as_deref(), Some("disabled" | "auto"))
    });
    let icon = read_text_from_map(config, "icon").or_else(|| read_text_from_map(launch, "icon"));
    let command =
        crate::agents::apply_accept_all_spec(&command, agent_id, false, icon.as_deref(), takes_out);
    approval_level_from_terminal_command(family, &command)
}

fn resolve_create_with_fallback(
    db: &Connection,
    project: &Value,
    prepared_req: &Map<String, Value>,
) -> Result<(Map<String, Value>, Option<ModelFallbackInfo>), DomainStateError> {
    let requested_model = prepared_req
        .get("agentModel")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let requested_effort = prepared_req
        .get("agentEffort")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    match create_agent_session_params_for_project(db, project, prepared_req) {
        Ok(params) => Ok((params, None)),
        Err(first_err) => {
            if prepared_req.contains_key("agentEffort") {
                let mut without_effort = prepared_req.clone();
                without_effort.remove("agentEffort");
                if let Ok(params) =
                    create_agent_session_params_for_project(db, project, &without_effort)
                {
                    let info = ModelFallbackInfo {
                        requested_model: requested_model.clone(),
                        requested_effort: requested_effort.clone(),
                        dropped_model: None,
                        dropped_effort: requested_effort,
                    };
                    return Ok((params, (!info.is_empty()).then_some(info)));
                }
            }
            if prepared_req.contains_key("agentModel") || prepared_req.contains_key("agentEffort") {
                let mut without_model = prepared_req.clone();
                without_model.remove("agentModel");
                without_model.remove("agentEffort");
                if let Ok(params) =
                    create_agent_session_params_for_project(db, project, &without_model)
                {
                    let info = ModelFallbackInfo {
                        requested_model: requested_model.clone(),
                        requested_effort: requested_effort.clone(),
                        dropped_model: requested_model,
                        dropped_effort: requested_effort,
                    };
                    return Ok((params, (!info.is_empty()).then_some(info)));
                }
            }
            Err(first_err)
        }
    }
}

/// Builds `create_agent_session_params_for_project` for a successor coordinator, recording any
/// model/effort fallback and carrying the source chat's approval level only when it does not
/// raise permissions above the target project's resolved level (for both Terminal and Native).
pub(crate) fn create_successor_session_params(
    db: &Connection,
    project: &Value,
    source_session: &Value,
    prepared_req: &Map<String, Value>,
) -> Result<SuccessorSessionParams, DomainStateError> {
    use crate::acp::approval::{
        AcpApprovalLevel, SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY, SESSION_ACP_APPROVAL_LEVEL_KEY,
    };
    let (mut create_params, mut model_fallback) =
        resolve_create_with_fallback(db, project, prepared_req)?;
    let mut approval_not_raised = None;

    if let Some(source_level) = source_saved_approval_level(project, source_session) {
        let default_level = resolved_approval_level(project, &create_params);
        if source_level != default_level {
            if AcpApprovalLevel::may_transition_without_owner(default_level, source_level) {
                // Source is strictly more restrictive than default: re-resolve with restrictive
                // launch flag so CLI/ACP launch arguments match, propagating any failure rather
                // than falling back to the wider launch.
                let mut restricted_req = prepared_req.clone();
                let launch = restricted_req
                    .entry("launchSettings".to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(launch_obj) = launch.as_object_mut() {
                    let mode = match source_level {
                        AcpApprovalLevel::Auto => "auto",
                        _ => "disabled",
                    };
                    launch_obj.insert("acceptAllMode".to_string(), json!(mode));
                }
                let (restricted_params, fb) =
                    resolve_create_with_fallback(db, project, &restricted_req)?;
                let actual_level = resolved_approval_level(project, &restricted_params);
                if !AcpApprovalLevel::may_transition_without_owner(source_level, actual_level) {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: format!(
                            "Cannot prepare successor without raising permissions above the source coordinator's {} level (launch resolved to {}).",
                            source_level.label(),
                            actual_level.label()
                        ),
                    });
                }
                create_params = restricted_params;
                model_fallback = fb;
                let is_acp = create_params
                    .get("runtimeSettings")
                    .and_then(Value::as_object)
                    .and_then(|rt| rt.get(crate::acp::SESSION_ACP_ACTIVE_KEY))
                    .and_then(Value::as_bool)
                    == Some(true);
                if is_acp {
                    let rt = create_params
                        .entry("runtimeSettings".to_string())
                        .or_insert_with(|| Value::Object(Map::new()));
                    if let Some(rt_obj) = rt.as_object_mut() {
                        rt_obj.insert(
                            SESSION_ACP_APPROVAL_LEVEL_KEY.to_string(),
                            json!(actual_level.as_str()),
                        );
                        rt_obj.insert(SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY.to_string(), json!(true));
                    }
                }
            } else {
                approval_not_raised = Some(format!(
                    "Approval level stayed at {} (source was {}; handoff never raises permissions).",
                    default_level.label(),
                    source_level.label()
                ));
            }
        }
        // The agent's own Command counts with every switch in it (`native_command_level`), and a
        // Terminal's launch line says it with the rest. `source_level` can come from a launch before the user
        // lowered the level.
        let before = Allowed::of_chat(db, project, source_session)?;
        let before = higher(before.chat, before.command);
        let start = Allowed::at_start(db, project, &create_params);
        let in_native = crate::acp::session_is_acp(&Value::Object(create_params.clone()));
        let after = if in_native { start.command } else { start.chat };
        if lower(after, before) != after {
            return Err(DomainStateError {
                code: "forbidden",
                message: format!(
                    "The agent's command in Settings > Agents asks less than the source coordinator does ({}, the source is at {}). Take that option out of the command first.",
                    after.label(),
                    before.label()
                ),
            });
        }
    }

    Ok(SuccessorSessionParams {
        create_params,
        model_fallback,
        approval_not_raised,
    })
}

/// Executes a v1 -> v2 coordinator upgrade:
/// 1. Creates a fresh v2 coordinator (empty goal, memory, and standing instructions), transferring
///    the project's main coordinator label if needed.
/// 2. Persists rollout links, stamps v2 release, and silences the old v1 backup.
/// 3. When `options.import_work` is true (default), moves open work, threads, asks, Live pages,
///    coming pages, suggestions, and reminder memory notes via `run_coordinator_import` (data
///    only; never v1 instructions, memory rules, or playbook overrides).
/// 4. Keeps the old v1 coordinator open renamed `<title> (v1 backup)` and returns a stop-and-forward
///    `OldCoordinatorNote` for async delivery (plus moved remote thread peer sync items).
/// 5. Stages the new v2 coordinator's opening prompt with the data-only rule and summary page link.
pub(crate) fn execute_v1_to_v2_conversion(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    old_key: &SessionKey,
    options: &UpgradeOptions,
    forced_now: bool,
) -> Result<(Value, ConversionFollowup), DomainStateError> {
    options.validate()?;
    read_coordinator(db, &old_key.0, &old_key.1)?
        .ok_or_else(|| DomainStateError::not_found("That session is not a coordinator."))?;
    let old_session = repository
        .get_session(&old_key.0, &old_key.1)?
        .ok_or_else(|| DomainStateError::not_found("That coordinator session does not exist."))?;
    let project = repository
        .get_project(&old_key.0)?
        .ok_or_else(|| DomainStateError::not_found("The coordinator's project does not exist."))?;

    let old_was_running = effective_lifecycle_state(&old_session) == "running";
    let raw_old_title = session_title_of(&old_session);
    let clean_title = clean_coordinator_title(&raw_old_title);
    let backup_title = format!("{clean_title} (v1 backup)");
    let was_main = main_coordinator_of(db, repository, &old_key.0).as_ref() == Some(old_key);

    // Build create parameters matching the old coordinator's agent, model, effort, and runtime
    // provider, but totally blank (empty goal, memory and standing instructions, no transcript).
    let mut req = Map::new();
    req.insert("projectId".to_string(), json!(old_key.0));
    req.insert("title".to_string(), json!(clean_title));
    populate_successor_session_create_params(&mut req, &project, &old_session, old_key);
    req.insert(
        "coordinator".to_string(),
        json!({
            "goal": "",
            "instructions": "",
            "firstRequest": "",
        }),
    );

    let mut prepared_req = crate::server::prepare_coordinator_create_params(&req)?;
    crate::no_project::place_home_cwd(&project, &mut prepared_req);
    let successor_params =
        create_successor_session_params(db, &project, &old_session, &prepared_req)?;
    let model_fallback = successor_params.model_fallback;
    let approval_not_raised = successor_params.approval_not_raised;
    let created_session = repository.create_session(&successor_params.create_params, false)?;
    let new_project_id = created_session
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or(&old_key.0)
        .to_string();
    let new_session_id = created_session
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if new_session_id.is_empty() {
        return Err(DomainStateError {
            code: "internalError",
            message: "Created v2 coordinator session is missing sessionId.".to_string(),
        });
    }
    let new_key = (new_project_id.clone(), new_session_id.clone());

    // Keep explicit title on the new v2 session.
    let mut new_update = Map::new();
    new_update.insert("projectId".to_string(), json!(new_project_id));
    new_update.insert("sessionId".to_string(), json!(new_session_id));
    new_update.insert("title".to_string(), json!(clean_title));
    let _ = repository.update_session(&new_update);

    // Register the blank coordinator row (empty goal, memory and standing instructions).
    super::create::register_created_coordinator(db, &prepared_req, &created_session)?;

    // Transfer main coordinator status if old v1 held it.
    let mut changed_main: Vec<SessionKey> = Vec::new();
    if was_main {
        if let Ok(keys) = hand_over_main_coordinator(db, repository, old_key, &new_key) {
            changed_main = keys;
        }
    }

    let server_id = state.metadata.server_id.as_str();
    let old_global_ref = crate::ids::create_global_session_ref(server_id, &old_key.0, &old_key.1);
    let new_global_ref = crate::ids::create_global_session_ref(server_id, &new_key.0, &new_key.1);

    // Persist rollout links, stamp v2 before import, silence old v1, clear queue.
    let converted_at = now_iso();
    let mut store = read_store(db);
    let old_map_key = map_key(old_key);
    let new_map_key = map_key(&new_key);
    store.versions.insert(new_map_key.clone(), "v2".to_string());
    let old_release = release_in(&store, old_key);
    let new_release = latest_release(CoordinatorVersion::V2);
    store
        .releases
        .insert(new_map_key.clone(), new_release.to_string());
    store.queued.remove(&old_map_key);
    store.queued_options.remove(&old_map_key);
    store
        .silenced
        .insert(old_map_key.clone(), converted_at.clone());
    store.converted_to.insert(
        old_map_key,
        ConvertedTarget {
            project_id: new_key.0.clone(),
            session_id: new_key.1.clone(),
            global_ref: new_global_ref.clone(),
            title: clean_title.clone(),
            converted_at: converted_at.clone(),
        },
    );
    store.converted_from.insert(
        new_map_key.clone(),
        ConvertedOrigin {
            project_id: old_key.0.clone(),
            session_id: old_key.1.clone(),
            global_ref: old_global_ref.clone(),
            title: backup_title.clone(),
            converted_at: converted_at.clone(),
            ..ConvertedOrigin::default()
        },
    );
    let updated_roles = super::playbook::in_write_transaction(db, |db| {
        super::role_addresses::verify_local_target_ready(db, repository, &new_key, "coordinator")?;
        let roles = super::role_addresses::repoint_roles_for_handoff(
            db, server_id, old_key, server_id, &new_key, None, None,
        )?;
        write_store(db, &store)?;
        Ok(roles)
    })?;
    super::versions::report_upgraded(&created_session, old_release, new_release);

    // Import open work from v1 before renaming the old session so the summary page shows its
    // original title. Never copies goal, standing instructions, memory rules, or overrides.
    let mut import_result: Option<Value> = None;
    let mut import_error: Option<String> = None;
    let mut summary_bits = String::new();
    let mut skipped_sleeping = 0u64;
    let mut summary_page_title = String::new();
    let mut summary_page_url = String::new();
    let mut moved_remote_threads: Vec<MovedRemoteThread> = Vec::new();
    if options.import_work {
        let import_opts = ImportOptions {
            dry_run: false,
            include_sleeping: options.include_sleeping,
            skip_sleeping: options.skip_sleeping,
            no_page: options.no_page,
            no_note: true,
            include_parked: options.include_sleeping,
            transfer_pending: true,
            model_fallback: model_fallback.clone(),
            approval_not_raised: approval_not_raised.clone(),
            ..ImportOptions::default()
        };
        match run_coordinator_import(state, db, repository, old_key, &new_key, &import_opts) {
            Ok((mut imp_value, _, remote_threads)) => {
                summary_bits = format_import_counts_summary(&imp_value["counts"]);
                skipped_sleeping = imp_value["counts"]["skippedSleepingThreads"]
                    .as_u64()
                    .unwrap_or(0);
                if let Some(page) = imp_value["summaryPage"].as_object() {
                    summary_page_title = page
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Import summary")
                        .to_string();
                    summary_page_url = page
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                }
                if !options.no_note {
                    imp_value["oldCoordinatorNotified"] = json!("pending");
                }
                let mut updated = read_store(db);
                if let Some(origin) = updated.converted_from.get_mut(&new_map_key) {
                    origin.imported_work = true;
                    origin.imported_summary = summary_bits.clone();
                    origin.summary_page_url = summary_page_url.clone();
                    let _ = write_store(db, &updated);
                }
                import_result = Some(imp_value);
                moved_remote_threads = remote_threads;
            }
            Err(err) => {
                import_error = Some(err.message);
            }
        }
    }

    // Keep old v1 coordinator OPEN as backup (never close, archive, or put to sleep).
    if raw_old_title != backup_title {
        let mut old_update = Map::new();
        old_update.insert("projectId".to_string(), json!(old_key.0));
        old_update.insert("sessionId".to_string(), json!(old_key.1));
        old_update.insert("title".to_string(), json!(backup_title));
        let _ = repository.update_session(&old_update);
    }

    // Build one unified stop-and-forward handover message for the old v1 coordinator.
    let old_note = if options.no_note {
        None
    } else {
        Some(OldCoordinatorNote {
            source_key: old_key.clone(),
            source_running: old_was_running,
            text: build_v1_stop_and_forward_note(
                &clean_title,
                &old_global_ref,
                &new_global_ref,
                options.import_work,
                &summary_bits,
                skipped_sleeping,
                import_error.as_deref(),
            ),
            send_request_id: format!(
                "coordinator-upgrade-{}-{}-{}",
                old_key.1, new_key.1, converted_at
            ),
        })
    };

    // Stage the new v2 coordinator's opening prompt (data-only rule, never v1 instructions).
    let summary_page_pair = (!summary_page_url.is_empty())
        .then_some((summary_page_title.as_str(), summary_page_url.as_str()));
    let first_request = build_v2_upgrade_first_request(
        &backup_title,
        &old_global_ref,
        options.import_work,
        &summary_bits,
        skipped_sleeping,
        summary_page_pair,
        import_error.as_deref(),
        old_note.is_some(),
    );
    let mut role_params = prepared_req.clone();
    role_params.insert(
        "coordinator".to_string(),
        json!({
            "goal": "",
            "instructions": "",
            "firstRequest": first_request,
            "holdFirstMessage": options.hold_first_message,
        }),
    );
    let family =
        crate::agents::session_agent_family_id(&project, &created_session).unwrap_or_default();
    let _ = crate::server::start_orchestrator_role(
        state,
        &new_key.0,
        &new_key.1,
        &family,
        &role_params,
    );

    // Refresh panels and notify connected clients for both old backup and new v2.
    for (pid, sid) in super::panel::refresh_coordinator_panels(db, repository) {
        crate::server::republish_session_chat(state, &pid, &sid);
    }
    let _ = crate::server::presentation_delta::schedule_presentation_session_delta(
        state, db, repository, &old_key.0, &old_key.1,
    );
    let _ = crate::server::presentation_delta::schedule_presentation_session_delta(
        state, db, repository, &new_key.0, &new_key.1,
    );
    for (pid, sid) in changed_main {
        let _ = crate::server::presentation_delta::schedule_presentation_session_delta(
            state, db, repository, &pid, &sid,
        );
    }

    let mut result = json!({
        "status": "converted",
        "oldProjectId": old_key.0,
        "oldSessionId": old_key.1,
        "oldSessionRef": old_global_ref,
        "oldTitle": backup_title,
        "oldSilenced": true,
        "oldLeftOpen": true,
        "newProjectId": new_key.0,
        "newSessionId": new_key.1,
        "newSessionRef": new_global_ref,
        "newTitle": clean_title,
        "version": "v2",
        "release": new_release.to_string(),
        "wasMainTransferred": was_main,
        "updatedRoles": updated_roles,
        "forcedNow": forced_now,
        "importWork": options.import_work,
        "oldCoordinatorNotified": if options.no_note { "skipped" } else { "pending" },
        "firstMessage": if options.hold_first_message { "waiting" } else { "queued" },
    });
    if let Some(imp) = import_result {
        result["import"] = imp;
    }
    if let Some(ref fb) = model_fallback {
        result["modelFallback"] = json!(fb);
    }
    if let Some(ref notice) = approval_not_raised {
        result["approvalNotRaised"] = json!(notice);
    }
    if let Some(err) = import_error {
        result["importError"] = json!(err);
    }

    let followup = ConversionFollowup {
        old_note,
        moved_remote_threads,
        old_global_ref,
    };
    Ok((result, followup))
}
