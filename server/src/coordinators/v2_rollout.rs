//! Coordinators v2 rollout state, v1/v2 version pinning, one-time notice tracking, queued
//! idle conversion, and blank v1 -> v2 coordinator creation.
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User: "no need for this: 'What would you like me to import from the v1 coordinator?' we just say a line in the short intro ... that tells the user he can ask for any aspect of the old session to be brought back", and "i don't know about importing the standing instructions, that seems excessive and might bring workarounds implemented for v1 to the v2 thread". A converted v2 coordinator starts fully blank (no goal, memory or standing instructions), there is no import page or import card, and its first reply line (`bring_back_line`, added by settings.rs `take_first_reply_line`) says it can bring back anything from the old one on request. Supersedes the import Live page and copied standing instructions of the 2026-12 v2 rollout. An `importPageId` saved by an older gxserver still loads and is ignored.
//!
//! All rollout state lives in SQLite `metadata` under `coordinatorV2Rollout` so existing v1
//! coordinators stay on v1 without schema downgrade hazards. A new or promoted coordinator is
//! stamped with the generation "Use Coordinator v2" picks (versions.rs), a converted one `"v2"`,
//! and each with its `major.minor` release (`releases`, read by gxserver from 2026-12-07 on; an
//! older gxserver ignores it and a coordinator without one is on its generation's first release).

use std::collections::BTreeMap;
use std::sync::Arc;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::endpoint::session_title_of;
use super::main_coordinator::{main_coordinator_of, set_main_coordinator};
use super::records::{
    list_coordinators, list_threads_for, now_iso, read_coordinator, sql_error, SessionKey,
};
use super::remote_threads::list_remote_threads_for;
use super::state::{classify_thread_session, ThreadProgress, ThreadState};
use super::versions::{first_release, latest_release, Release};
use crate::agents::launch_plan::create_agent_session_params_for_project;
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::{
    effective_lifecycle_state, presentation_activity, working_only_in_background,
};
use crate::server::AppState;

const ROLLOUT_METADATA_KEY: &str = "coordinatorV2Rollout";

pub const COORDINATOR_V2_ROLLOUT_ENDPOINTS: &[&str] = &[
    "/api/readCoordinatorsV2Notice",
    "/api/dismissCoordinatorsV2Notice",
    "/api/openCoordinatorsV2NumbersPage",
    "/api/convertCoordinatorToV2",
];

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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RolloutStore {
    notice_seen: bool,
    #[serde(default)]
    versions: BTreeMap<String, String>,
    #[serde(default)]
    queued: BTreeMap<String, String>,
    #[serde(default)]
    silenced: BTreeMap<String, String>,
    #[serde(default)]
    converted_to: BTreeMap<String, ConvertedTarget>,
    #[serde(default)]
    converted_from: BTreeMap<String, ConvertedOrigin>,
    /// `{ "<projectId>:<sessionId>": "<major.minor>" }`: the release each coordinator is on.
    #[serde(default)]
    releases: BTreeMap<String, String>,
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

fn read_store(db: &Connection) -> RolloutStore {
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

fn write_store(db: &Connection, store: &RolloutStore) -> Result<(), DomainStateError> {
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
    Ok(())
}

fn move_map_entry<T>(map: &mut BTreeMap<String, T>, from_key: &str, to_key: &str) -> bool {
    let Some(value) = map.remove(from_key) else {
        return false;
    };
    map.entry(to_key.to_string()).or_insert(value);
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
    Ok(release)
}

/// The release `key` is on: the one recorded for it, or its generation's first (1.0, 2.0) when
/// it has none (recorded before versions existed) or one of another generation.
pub fn coordinator_release(db: &Connection, key: &SessionKey) -> Release {
    release_in(&read_store(db), key)
}

fn release_in(store: &RolloutStore, key: &SessionKey) -> Release {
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
    })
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

/// Whether v1 coordinators are offered the move to v2 (the startup notice and the Upgrade button).
///
/// CDXC:Coordinators 2026-12-07 WHY:
/// "Use Coordinator v2" is off by default so customers stay on v1 until the user has tested v2 (versions.rs). Offering every v1 coordinator an Upgrade to v2 while new ones still start on v1 would undo that, so the offer follows the switch; a conversion already queued still runs.
pub fn upgrade_to_v2_offered() -> bool {
    super::versions::new_coordinator_generation() == CoordinatorVersion::V2
}

/// `/api/readCoordinatorsV2Notice`: shown once on startup ONLY to users who already have at least
/// one regular open coordinator.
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
    let offered = upgrade_to_v2_offered();
    Ok(json!({
        "show": !store.notice_seen && has_coordinators && offered,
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
            let state = classify_thread_session(
                Some(&session),
                ThreadProgress {
                    resolved: thread.is_resolved(),
                    has_run: thread.observed_working || thread.reported_at.is_some(),
                },
                &now,
                false,
            );
            if matches!(state, ThreadState::Working) {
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
                .is_some_and(|state| state.trim().eq_ignore_ascii_case("working"))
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

/// Additive `v2Upgrade` summary attached to `coordinatorThreads` (`panel.rs`), read by desktop,
/// GPUI web, and phone chat cores (`packages/gx-chat-core`).
pub fn v2_upgrade_panel_value(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Value {
    let store = read_store(db);
    let key_str = map_key(key);
    let version = if store.versions.get(&key_str).map(String::as_str) == Some("v2") {
        CoordinatorVersion::V2
    } else {
        CoordinatorVersion::V1
    };
    let chief = crate::chief::read_record(db).map(|record| record.key());
    let regular = is_regular_open_coordinator(db, repository, key, chief.as_ref());
    let converted_to = store.converted_to.get(&key_str);
    let converted_from = store.converted_from.get(&key_str);
    let silenced = store.silenced.contains_key(&key_str);
    let queued_at = store.queued.get(&key_str).cloned();
    let eligible = regular
        && version == CoordinatorVersion::V1
        && converted_to.is_none()
        && upgrade_to_v2_offered();

    let idle_info = if eligible {
        coordinator_idle_state(db, repository, key)
    } else {
        CoordinatorIdleState {
            idle: true,
            busy_coordinator: false,
            busy_threads: Vec::new(),
        }
    };

    let mut out = json!({
        "version": version.as_str(),
        "release": release_in(&store, key).to_string(),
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
    let removed = store.queued.remove(&map_key(key)).is_some();
    if removed {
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

/// The one line a converted v2 coordinator's first reply adds after the hello line: it can bring
/// back anything from the old coordinator when asked, which is still open as a backup while it is.
/// `None` for a coordinator that was not converted from v1.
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
    Some(if backup_open {
        format!(
            "Ask me any time to bring back anything from your old coordinator (its goal, memory, standing instructions, open work or chat); it is still open as \"{}\".",
            origin.title
        )
    } else {
        "Ask me any time to bring back anything from your old coordinator (its goal, memory, standing instructions, open work or chat).".to_string()
    })
}

fn build_blank_v2_first_request(old_title: &str, old_ref: &str) -> String {
    format!(
        "You replace the v1 coordinator \"{old_title}\" ({old_ref}), which stays open as a silenced backup. \
         You start blank: nothing was copied from it, standing instructions included. \
         Read your guide, run `ghostex coordinator status` and start your first reply with its First reply lines, then wait for the user. \
         Bring something back from the old coordinator only when the user asks, and only what they name: \
         its goal, memory and standing instructions are in `ghostex coordinator status memory --coordinator {old_ref}`, \
         its open work in `ghostex work list --session {old_ref}`, and its chat in `ghostex read-session-chat {old_ref} --all --format text`."
    )
}

/// Queues or immediately executes conversion of a v1 coordinator to a fresh blank v2 coordinator.
pub(crate) fn request_v1_to_v2_conversion(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    cancel: bool,
) -> Result<Value, DomainStateError> {
    if cancel {
        let was_queued = cancel_v2_upgrade(db, key)?;
        for (pid, sid) in super::panel::refresh_coordinator_panels(db, repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
        }
        return Ok(json!({
            "status": "cancelled",
            "wasQueued": was_queued,
            "projectId": key.0,
            "sessionId": key.1,
        }));
    }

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
        return Ok(json!({
            "status": "alreadyConverted",
            "newProjectId": target.project_id,
            "newSessionId": target.session_id,
            "newSessionRef": target.global_ref,
            "newTitle": target.title,
        }));
    }
    if store.versions.get(&key_str).map(String::as_str) == Some("v2") {
        return Ok(json!({
            "status": "alreadyV2",
            "projectId": key.0,
            "sessionId": key.1,
        }));
    }

    let idle_info = coordinator_idle_state(db, repository, key);
    if !idle_info.idle {
        let mut next = store;
        let queued_at = next.queued.entry(key_str).or_insert_with(now_iso).clone();
        write_store(db, &next)?;
        for (pid, sid) in super::panel::refresh_coordinator_panels(db, repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
        }
        return Ok(json!({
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
        }));
    }

    execute_v1_to_v2_conversion(state, db, repository, key)
}

/// Runs all queued v1 -> v2 conversions whose coordinator and active awake helper threads are now
/// idle. Called by the coordinator supervisor tick.
pub(crate) fn run_ready_queued_conversions(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Vec<Value> {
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
        if !coordinator_idle_state(db, repository, &key).idle {
            continue;
        }
        if let Ok(result) = execute_v1_to_v2_conversion(state, db, repository, &key) {
            converted.push(result);
        }
    }
    converted
}

/// Executes an idle v1 -> v2 conversion:
/// 1. Keeps the old v1 coordinator open as a backup, renames it with ` (v1 backup)`, silences it.
/// 2. Creates a brand-new blank v2 coordinator (no chat handover, empty goal, memory and standing
///    instructions), transferring the project's main coordinator label if needed.
/// 3. Stages the new v2 coordinator's opening prompt, whose first reply offers to bring back
///    anything from the old one (`bring_back_line`).
pub(crate) fn execute_v1_to_v2_conversion(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    old_key: &SessionKey,
) -> Result<Value, DomainStateError> {
    read_coordinator(db, &old_key.0, &old_key.1)?
        .ok_or_else(|| DomainStateError::not_found("That session is not a coordinator."))?;
    let old_session = repository
        .get_session(&old_key.0, &old_key.1)?
        .ok_or_else(|| DomainStateError::not_found("That coordinator session does not exist."))?;
    let project = repository
        .get_project(&old_key.0)?
        .ok_or_else(|| DomainStateError::not_found("The coordinator's project does not exist."))?;

    let raw_old_title = session_title_of(&old_session);
    let clean_title = clean_coordinator_title(&raw_old_title);
    let backup_title = format!("{clean_title} (v1 backup)");
    let was_main = main_coordinator_of(db, repository, &old_key.0).as_ref() == Some(old_key);

    // Build create parameters matching the old coordinator's agent, model, effort, and runtime
    // provider, but totally blank (empty goal, memory and standing instructions, no transcript).
    let mut req = Map::new();
    req.insert("projectId".to_string(), json!(old_key.0));
    req.insert("title".to_string(), json!(clean_title));
    if let Some(agent_id) = old_session
        .get("agentId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        req.insert("agentId".to_string(), json!(agent_id));
    }
    if let Some(runtime) = old_session
        .get("runtimeSettings")
        .and_then(Value::as_object)
    {
        for key_name in ["agentModel", "agentEffort", "account", "agentSessionMode"] {
            if let Some(val) = runtime.get(key_name) {
                if !val.is_null() {
                    req.insert(key_name.to_string(), val.clone());
                }
            }
        }
        let mut launch_settings = Map::new();
        for key_name in ["agentCommand", "icon"] {
            if let Some(val) = runtime.get(key_name).and_then(Value::as_str) {
                if !val.trim().is_empty() {
                    launch_settings.insert(key_name.to_string(), json!(val));
                }
            }
        }
        if !launch_settings.is_empty() {
            req.insert("launchSettings".to_string(), Value::Object(launch_settings));
        }
    }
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
    let create_params = create_agent_session_params_for_project(db, &project, &prepared_req)?;
    let created_session = repository.create_session(&create_params, false)?;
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

    // Keep old v1 coordinator OPEN as backup (never close, archive, or put to sleep).
    if raw_old_title != backup_title {
        let mut old_update = Map::new();
        old_update.insert("projectId".to_string(), json!(old_key.0));
        old_update.insert("sessionId".to_string(), json!(old_key.1));
        old_update.insert("title".to_string(), json!(backup_title));
        let _ = repository.update_session(&old_update);
    }

    // Transfer main coordinator status if old v1 held it.
    let mut changed_main: Vec<SessionKey> = Vec::new();
    if was_main {
        if let Ok(keys) = set_main_coordinator(db, repository, &new_key) {
            changed_main = keys;
        }
    }

    let server_id = state.metadata.server_id.as_str();
    let old_global_ref = crate::ids::create_global_session_ref(server_id, &old_key.0, &old_key.1);
    let new_global_ref = crate::ids::create_global_session_ref(server_id, &new_key.0, &new_key.1);

    // Persist rollout links, silence old v1, clear queue.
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
        new_map_key,
        ConvertedOrigin {
            project_id: old_key.0.clone(),
            session_id: old_key.1.clone(),
            global_ref: old_global_ref.clone(),
            title: backup_title.clone(),
            converted_at: converted_at.clone(),
            ..ConvertedOrigin::default()
        },
    );
    write_store(db, &store)?;
    super::versions::report_upgraded(&created_session, old_release, new_release);

    // Stage the new v2 coordinator's first role prompt (zero chat handover).
    let mut role_params = prepared_req.clone();
    role_params.insert(
        "coordinator".to_string(),
        json!({
            "goal": "",
            "instructions": "",
            "firstRequest": build_blank_v2_first_request(&backup_title, &old_global_ref),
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

    Ok(json!({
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
        "wasMainTransferred": was_main,
    }))
}
