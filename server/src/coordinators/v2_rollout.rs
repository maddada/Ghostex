//! Coordinators v2 rollout state, v1/v2 version pinning, one-time notice tracking, queued
//! idle conversion, and blank v1 -> v2 coordinator creation.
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
use super::state::{classify_thread_session, ThreadProgress, ThreadState};
use super::v2_import_page::{publish_import_page, IMPORT_PAGE_TITLE};
use super::versions::{first_release, latest_release, Release};
use crate::agents::launch_plan::create_agent_session_params_for_project;
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::{
    effective_lifecycle_state, presentation_activity, working_only_in_background,
};
use crate::server::AppState;

const ROLLOUT_METADATA_KEY: &str = "coordinatorV2Rollout";

pub const GREETING_TEXT: &str = "What would you like me to import from the v1 coordinator?";
pub const SILENCED_V1_REMINDER: &str =
    "Open items left on your v1 backup stay silenced there. Send all new work to this v2 coordinator once those are done.";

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

/// Marks a new v2 coordinator's import page completed. Returns `true` the first time only.
pub fn mark_import_completed(
    db: &Connection,
    new_key: &SessionKey,
    page_id: &str,
) -> Result<bool, DomainStateError> {
    let mut store = read_store(db);
    let key_str = map_key(new_key);
    let Some(origin) = store.converted_from.get_mut(&key_str) else {
        return Ok(false);
    };
    if origin.import_completed {
        return Ok(false);
    }
    if !origin.import_page_id.is_empty() && origin.import_page_id != page_id {
        return Ok(false);
    }
    origin.import_completed = true;
    write_store(db, &store)?;
    Ok(true)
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
/// attached helper thread are idle. Sleeping and finished threads do not block conversion.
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
        if !origin.import_completed && !origin.import_page_id.is_empty() {
            out["importBanner"] = json!({
                "greeting": GREETING_TEXT,
                "reminder": SILENCED_V1_REMINDER,
                "pageId": origin.import_page_id,
                "pageUrl": origin.import_page_url,
                "pageTitle": IMPORT_PAGE_TITLE,
                "fromTitle": origin.title,
            });
        }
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

fn build_blank_v2_first_request(old_title: &str, import_page_id: &str) -> String {
    format!(
        "This is a brand-new blank Coordinators v2 chat created from \"{old_title}\" with zero chat handover. \
         The user's standing instructions have already been kept automatically, and their old v1 coordinator stays open as a silenced backup. \
         First, read your v2 guide (`ghostex coordinator guide`). \
         Then open your very first reply with this exact sentence: \"{GREETING_TEXT}\" \
         Point the user to the interactive import Live page already waiting in their Inbox (/visual/{import_page_id}), \
         note that standing instructions are already kept and old chat history is not imported, \
         and remind them: \"{SILENCED_V1_REMINDER}\" \
         When the user submits that page, Ghostex applies their checked selections automatically."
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
/// 2. Creates a brand-new blank v2 coordinator (no chat handover, empty goal/memory, standing
///    instructions copied verbatim), transferring the project's main coordinator label if needed.
/// 3. Publishes the interactive Import Live page directly onto the new v2 coordinator's Inbox.
/// 4. Stages the new v2 coordinator's opening prompt with `GREETING_TEXT`.
pub(crate) fn execute_v1_to_v2_conversion(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    old_key: &SessionKey,
) -> Result<Value, DomainStateError> {
    let old_record = read_coordinator(db, &old_key.0, &old_key.1)?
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
    // provider, but totally blank (empty goal, empty memory, no transcript, standing instructions
    // copied verbatim).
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
            "instructions": old_record.instructions,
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

    // Register coordinator row (copies standing instructions verbatim, empty goal & memory,
    // stamps version = "v2" via `register_created_coordinator`).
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

    // Publish interactive Import Live page directly onto the new v2 coordinator.
    let (import_page_id, suggested_count, skipped_count) = publish_import_page(
        state,
        db,
        old_key,
        &backup_title,
        &old_session,
        &old_record,
        &new_key,
        &new_global_ref,
    )?;
    let port = state.config.listeners.local.port;
    let import_page_url = format!("http://127.0.0.1:{port}/visual/{import_page_id}");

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
            import_page_id: import_page_id.clone(),
            import_page_url: import_page_url.clone(),
            import_completed: false,
            converted_at: converted_at.clone(),
        },
    );
    write_store(db, &store)?;
    super::versions::report_upgraded(&created_session, old_release, new_release);

    // Stage the new v2 coordinator's first role prompt (zero chat handover; asks greeting).
    let mut role_params = prepared_req.clone();
    role_params.insert(
        "coordinator".to_string(),
        json!({
            "goal": "",
            "instructions": old_record.instructions,
            "firstRequest": build_blank_v2_first_request(&backup_title, &import_page_id),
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

    // Refresh open questions on new v2 so Import Live page shows immediately at 0 ms.
    crate::session_chat_open_questions::refresh(state, &new_key.0, &new_key.1, None);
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
        "standingInstructionsKept": !old_record.instructions.trim().is_empty(),
        "greeting": GREETING_TEXT,
        "reminder": SILENCED_V1_REMINDER,
        "importPageId": import_page_id,
        "importPageUrl": import_page_url,
        "suggestedCount": suggested_count,
        "skippedCount": skipped_count,
    }))
}
