//! Restarts agent sessions whose terminal daemon died under a running agent. Every few seconds it
//! reads which daemons are alive, hands the sightings to the book in session_self_heal.rs, and runs
//! the restarts it asks for: the wake half of `ghostex agents reload` (the sleep half only writes
//! `sleeping` for a daemon that is already gone), then "carry on" for a coordinator's thread or a
//! coordinator, and a report for the thread's coordinator.
//!
//! SEE-ALSO: server/src/session_self_heal.rs (the rules and the CDXC:SessionSleep decision),
//! server/src/session_chat_agent_restart.rs (`reload`).

use super::*;

use crate::coordinators::{self, QuietOwner, SessionKey, SessionQuiet};
use crate::session_self_heal::{
    self as heal, GiveUpReason, HealDue, HealOutcome, HealReportKind, Sighting,
};

const TICK: Duration = Duration::from_secs(3);

struct CachedHealCandidate {
    key: SessionKey,
    zmx_name: String,
    session: Value,
}

struct SelfHealTickCache {
    db_path: String,
    server_id: String,
    db_stamp: crate::presentation::DbFileStamp,
    presentation_changes: u64,
    sessions_write_gen: u64,
    presentation_rev_gen: u64,
    presentation_revision: i64,
    running_index_stamp: (i64, Option<String>),
    candidates: Vec<CachedHealCandidate>,
    by_key: HashMap<SessionKey, usize>,
    pending_gave_up: HashMap<SessionKey, (i64, GiveUpReason)>,
    /// Native sessions never seen alive by this gxserver whose `acp-host` looked absent on the
    /// previous tick; requiring two consecutive ticks avoids marking a brand-new session mid-start.
    unseen_dead_acp: HashSet<SessionKey>,
    had_active_heal_notice: bool,
    initialized: bool,
}

impl SelfHealTickCache {
    fn new() -> Self {
        Self {
            db_path: String::new(),
            server_id: String::new(),
            db_stamp: crate::presentation::DbFileStamp::read(""),
            presentation_changes: 0,
            sessions_write_gen: 0,
            presentation_rev_gen: 0,
            presentation_revision: -1,
            running_index_stamp: (0, None),
            candidates: Vec::new(),
            by_key: HashMap::new(),
            pending_gave_up: HashMap::new(),
            unseen_dead_acp: HashSet::new(),
            had_active_heal_notice: false,
            initialized: false,
        }
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct HealProviderFields {
    provider: Option<String>,
    lifecycle_state: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct HealLaunchFields {
    icon: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct HealRuntimeFields {
    quit_all_agents: bool,
    session_persistence_provider: Option<String>,
    draft_status: Option<String>,
    agentbox: Option<Value>,
    non_cli_mode: Option<bool>,
    acp_mode: Option<bool>,
    acp_family: Option<String>,
    account_switch: Option<Value>,
    agent_name: Option<String>,
    agent_activity: Option<Value>,
    session_chat_fleet_detected_at: Option<String>,
    session_chat_compacting_detected_at: Option<String>,
    session_chat_screen_approval_detected_at: Option<String>,
    session_chat_prompt: Option<Value>,
}

fn load_heal_candidates(
    db: &rusqlite::Connection,
) -> std::result::Result<(Vec<CachedHealCandidate>, HashMap<SessionKey, usize>), DomainStateError> {
    let mut statement = db
        .prepare_cached(
            "SELECT projectId, sessionId, kind, zmxName, agentId, lifecycleState, \
                    providerStateJson, launchSettingsJson, runtimeSettingsJson \
             FROM sessions \
             WHERE lifecycleState = 'running' AND kind = 'agent' \
             ORDER BY updatedAt DESC, projectId ASC, sessionId ASC",
        )
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite self-heal query error: {error}"),
        })?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
            ))
        })
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite self-heal query error: {error}"),
        })?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite self-heal row error: {error}"),
        })?;

    let mut candidates = Vec::with_capacity(rows.len());
    let mut by_key = HashMap::with_capacity(rows.len());
    for (
        project_id,
        session_id,
        kind,
        zmx_name,
        agent_id,
        lifecycle_state,
        provider_json,
        launch_json,
        runtime_json,
    ) in rows
    {
        let provider = provider_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<HealProviderFields>(raw).ok())
            .unwrap_or_default();
        let launch = launch_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<HealLaunchFields>(raw).ok())
            .unwrap_or_default();
        let runtime = runtime_json
            .as_deref()
            .and_then(|raw| serde_json::from_str::<HealRuntimeFields>(raw).ok())
            .unwrap_or_default();

        if runtime.quit_all_agents {
            continue;
        }
        let mut provider_map = Map::new();
        if let Some(v) = provider.provider {
            provider_map.insert("provider".to_string(), Value::String(v));
        }
        if let Some(v) = provider.lifecycle_state {
            provider_map.insert("lifecycleState".to_string(), Value::String(v));
        }

        let mut launch_map = Map::new();
        if let Some(v) = launch.icon {
            launch_map.insert("icon".to_string(), Value::String(v));
        }

        let mut runtime_map = Map::new();
        if let Some(v) = runtime.session_persistence_provider {
            runtime_map.insert("sessionPersistenceProvider".to_string(), Value::String(v));
        }
        if let Some(v) = runtime.draft_status {
            runtime_map.insert("draftStatus".to_string(), Value::String(v));
        }
        if let Some(v) = runtime.agentbox {
            runtime_map.insert("agentbox".to_string(), v);
        }
        if let Some(v) = runtime.non_cli_mode {
            runtime_map.insert("nonCliMode".to_string(), Value::Bool(v));
        }
        if let Some(v) = runtime.acp_mode {
            runtime_map.insert("acpMode".to_string(), Value::Bool(v));
        }
        if let Some(v) = runtime.acp_family {
            runtime_map.insert("acpFamily".to_string(), Value::String(v));
        }
        if let Some(v) = runtime.account_switch {
            runtime_map.insert("accountSwitch".to_string(), v);
        }
        if let Some(v) = runtime.agent_name {
            runtime_map.insert("agentName".to_string(), Value::String(v));
        }
        if let Some(v) = runtime.agent_activity {
            runtime_map.insert("agentActivity".to_string(), v);
        }
        if let Some(v) = runtime.session_chat_fleet_detected_at {
            runtime_map.insert("sessionChatFleetDetectedAt".to_string(), Value::String(v));
        }
        if let Some(v) = runtime.session_chat_compacting_detected_at {
            runtime_map.insert(
                "sessionChatCompactingDetectedAt".to_string(),
                Value::String(v),
            );
        }
        if let Some(v) = runtime.session_chat_screen_approval_detected_at {
            runtime_map.insert(
                "sessionChatScreenApprovalDetectedAt".to_string(),
                Value::String(v),
            );
        }
        if let Some(v) = runtime.session_chat_prompt {
            runtime_map.insert("sessionChatPrompt".to_string(), v);
        }

        let mut row = Map::new();
        row.insert("projectId".to_string(), Value::String(project_id));
        row.insert("sessionId".to_string(), Value::String(session_id));
        if let Some(v) = kind {
            row.insert("kind".to_string(), Value::String(v));
        }
        if let Some(v) = zmx_name {
            row.insert("zmxName".to_string(), Value::String(v));
        }
        if let Some(v) = agent_id {
            row.insert("agentId".to_string(), Value::String(v));
        }
        row.insert("lifecycleState".to_string(), Value::String(lifecycle_state));
        if !provider_map.is_empty() {
            row.insert("providerState".to_string(), Value::Object(provider_map));
        }
        row.insert("launchSettings".to_string(), Value::Object(launch_map));
        row.insert("runtimeSettings".to_string(), Value::Object(runtime_map));
        let session = Value::Object(row);
        let Some((key, zmx_name)) = heal_candidate_static(&session) else {
            continue;
        };
        let index = candidates.len();
        by_key.insert(key.clone(), index);
        candidates.push(CachedHealCandidate {
            key,
            zmx_name,
            session,
        });
    }
    Ok((candidates, by_key))
}

pub(crate) fn start_session_self_heal_runtime(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let mut cache = SelfHealTickCache::new();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => {
                    heal::note_server_stopping();
                    break;
                }
                _ = clock.tick() => {}
            }
            if heal::server_stopping() {
                break;
            }
            let ticking = state.clone();
            let (due, returned_cache) = match tokio::task::spawn_blocking(move || {
                let due = tick(&ticking, &mut cache);
                (due, cache)
            })
            .await
            {
                Ok(pair) => pair,
                // A tick that panicked loses its cache, not self-heal for every session until
                // gxserver restarts.
                Err(error) if error.is_panic() => (Vec::new(), SelfHealTickCache::new()),
                Err(_) => break,
            };
            cache = returned_cache;
            for due in due {
                tokio::spawn(heal_session(state.clone(), due));
            }
        }
    });
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn text_field(session: &Value, key: &str) -> Option<String> {
    session
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Static (DB-derived) portion of `heal_candidate`, cacheable across unchanged revisions.
fn heal_candidate_static(session: &Value) -> Option<(SessionKey, String)> {
    if session.get("kind").and_then(Value::as_str) != Some("agent")
        || super::stop_all_agents::held(session)
        || session_state_sync::read_session_persistence_provider(session).as_deref() != Some("zmx")
        || crate::agents::session_is_draft(session)
        || crate::agentbox::is_agentbox_session(session)
    {
        return None;
    }
    let project_id = text_field(session, "projectId")?;
    let session_id = text_field(session, "sessionId")?;
    let zmx_name = crate::zmx::provider_zmx_session_name(session).ok()?;
    Some(((project_id, session_id), zmx_name))
}

/// A running agent session in a zmx daemon of this computer that a restart can bring back; drafts
/// (nothing to resume, and an agent switch kills their daemon on purpose) and box sessions are not.
fn heal_candidate(session: &Value) -> Option<(SessionKey, String)> {
    let (key, zmx_name) = heal_candidate_static(session)?;
    if crate::agents::draft_agent_switch_in_progress(&key.0, &key.1) {
        return None;
    }
    Some((key, zmx_name))
}

struct LiveHostEvidence {
    reason: &'static str,
    source: &'static str,
    pid: Option<i64>,
}

/// Checks whether a live `acp-host` is still running for `(key, zmx_name)` via its channel,
/// kernel lock file, or OS process list.
fn live_acp_host_evidence(
    state: &AppState,
    key: &SessionKey,
    zmx_name: &str,
) -> Option<LiveHostEvidence> {
    if crate::acp::channel::live(&key.0, &key.1, "send").is_some() {
        return Some(LiveHostEvidence {
            reason: "acpChannel",
            source: "channel",
            pid: None,
        });
    }
    if let Some(pid) = crate::acp::host_lock::is_host_lock_held(&state.paths, zmx_name) {
        return Some(LiveHostEvidence {
            reason: "acpHostLock",
            source: "lock",
            pid: (pid > 0).then_some(i64::from(pid)),
        });
    }
    match crate::acp::find_running_host_pid(
        &state.paths,
        state.metadata.server_id.as_str(),
        &key.0,
        &key.1,
        zmx_name,
    ) {
        Ok(Some(pid)) => Some(LiveHostEvidence {
            reason: "acpHostProcess",
            source: "processList",
            pid: (pid > 0).then_some(i64::from(pid)),
        }),
        Ok(None) => None,
        Err(()) => Some(LiveHostEvidence {
            reason: "processTableUnreadable",
            source: "processList",
            pid: None,
        }),
    }
}

/// Checks whether any host for `(key, zmx_name)` (`zmx`/`wmx` daemon or `acp-host`) is still alive
/// in the process list, socket, or lock file even when `zmx list --short` dropped the session.
fn live_session_host_evidence(
    state: &AppState,
    session: &Value,
    key: &SessionKey,
    zmx_name: &str,
) -> Option<LiveHostEvidence> {
    // Settled, so the daemon `run_heal` just stopped for a restart does not cancel that restart.
    match crate::zmx::settled_session_daemon_process_id(zmx_name) {
        Ok(Some(pid)) => {
            return Some(LiveHostEvidence {
                reason: "daemonProcess",
                source: "processList",
                pid: Some(pid),
            });
        }
        Ok(None) => {}
        Err(()) => {
            return Some(LiveHostEvidence {
                reason: "processTableUnreadable",
                source: "processList",
                pid: None,
            });
        }
    }
    #[cfg(unix)]
    if crate::zmx::zmx_session_daemon_socket_present(zmx_name) == Some(true)
        && crate::zmx::zmx_socket_accepts_connection(zmx_name)
    {
        return Some(LiveHostEvidence {
            reason: "zmxSocket",
            source: "socket",
            pid: None,
        });
    }
    #[cfg(windows)]
    {
        if crate::zmx::wmx_lock_held(zmx_name) {
            return Some(LiveHostEvidence {
                reason: "wmxLock",
                source: "lock",
                pid: None,
            });
        }
        if let Some(pid) = crate::zmx::wmx_endpoint_owner_pid(zmx_name) {
            return Some(LiveHostEvidence {
                reason: "wmxEndpoint",
                source: "endpoint",
                pid: Some(i64::from(pid)),
            });
        }
    }
    if crate::acp::session_is_acp(session) {
        return live_acp_host_evidence(state, key, zmx_name);
    }
    None
}

fn log_skipped_live_host(
    state: &AppState,
    key: &SessionKey,
    zmx_name: &str,
    stage: &str,
    in_zmx_list: bool,
    evidence: &LiveHostEvidence,
) {
    let Some(repeats) = skipped_live_host_log_due(key, evidence.reason, now_ms()) else {
        return;
    };
    log(
        state,
        "sessionSelfHealSkippedLiveHost",
        LogLevel::Warn,
        key,
        json!({
            "providerSessionId": zmx_name,
            "stage": stage,
            "inZmxList": in_zmx_list,
            "reason": evidence.reason,
            "source": evidence.source,
            "hostPid": evidence.pid,
            "skippedSinceLastLog": repeats,
        }),
    );
}

/// How often one session's `sessionSelfHealSkippedLiveHost` is written while it repeats.
const SKIPPED_LIVE_HOST_LOG_EVERY_MS: i64 = 5 * 60_000;

/// Per session: when the skip was last logged, for which reason, and how many skips since.
static SKIPPED_LIVE_HOST_LOGGED: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<SessionKey, (i64, &'static str, u64)>>,
> = std::sync::LazyLock::new(Default::default);

/// Whether this skip should be logged now, with the number of skips left unlogged since the last.
///
/// CDXC:SessionSelfHeal 2026-11-27 WHY (GitHub #786 follow-up): a session whose daemon lost its
/// socket stays "gone" to `zmx list` while its daemon lives, so self-heal finds it due and skips it
/// again about every 9 seconds for as long as that daemon runs; one warning per skip buried the log.
/// The first skip, a changed reason, and then one line per 5 minutes (with the count) remain.
fn skipped_live_host_log_due(key: &SessionKey, reason: &'static str, now: i64) -> Option<u64> {
    let mut logged = SKIPPED_LIVE_HOST_LOGGED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    logged.retain(|_, (at, _, _)| now - *at < 2 * SKIPPED_LIVE_HOST_LOG_EVERY_MS);
    match logged.get_mut(key) {
        Some((at, last_reason, repeats))
            if *last_reason == reason && now - *at < SKIPPED_LIVE_HOST_LOG_EVERY_MS =>
        {
            *repeats += 1;
            None
        }
        Some(entry) => {
            let repeats = entry.2;
            *entry = (now, reason, 0);
            Some(repeats)
        }
        None => {
            logged.insert(key.clone(), (now, reason, 0));
            Some(0)
        }
    }
}

/// Whether a running Native (`acp-host`) session's host process exited inside a still-live zmx
/// daemon (not during an intentional account switch or Native<->Terminal mode switch).
fn acp_host_exited_in_live_daemon(
    state: &AppState,
    session: &Value,
    key: &SessionKey,
    zmx_name: &str,
) -> bool {
    if !crate::acp::session_is_acp(session) {
        return false;
    }
    if matches!(
        session
            .pointer("/runtimeSettings/accountSwitch/phase")
            .and_then(Value::as_str),
        Some("switching" | "resuming" | "continuing")
    ) {
        return false;
    }
    if crate::acp::pending_switch::is_in_flight(&key.0, &key.1) {
        return false;
    }
    live_acp_host_evidence(state, key, zmx_name).is_none()
}

static DEAD_ACP_CLEARING: std::sync::LazyLock<Mutex<HashSet<SessionKey>>> =
    std::sync::LazyLock::new(Default::default);

struct DeadAcpClearGuard(SessionKey);

impl Drop for DeadAcpClearGuard {
    fn drop(&mut self) {
        DEAD_ACP_CLEARING
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.0);
    }
}

/// Immediately clears a stale `"working"` activity claim when a Native host died mid-turn so the
/// sidebar, coordinators, and interrupt button never sit stuck on `"working"` while self-heal
/// confirms and restarts the host. When this gxserver never saw the host alive (it died while
/// gxserver was down, so self-heal will not restart it and record its own mark), also records an
/// interrupted-turn mark so the chat shows "Agent was interrupted" instead of an open turn.
fn clear_dead_acp_working_activity(state: &AppState, session: &Value, key: &SessionKey) {
    if !crate::agents::stored_activity_is_working(session) {
        return;
    }
    if !DEAD_ACP_CLEARING
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(key.clone())
    {
        return;
    }
    let clear_guard = DeadAcpClearGuard(key.clone());
    let record_interrupted = !crate::session_self_heal::was_seen_alive(key)
        && !crate::session_status::is_background_only_working(
            session.pointer("/runtimeSettings/agentActivity"),
        );
    let agent_name = session
        .pointer("/runtimeSettings/acpFamily")
        .or_else(|| session.get("agentId"))
        .and_then(Value::as_str)
        .unwrap_or("antigravity")
        .to_string();
    let state = state.clone();
    let project_id = key.0.clone();
    let session_id = key.1.clone();
    tokio::task::spawn_blocking(move || {
        let _clear_guard = clear_guard;
        // Re-check SQLite so concurrent ticks never double-record an interruption mark.
        let still_working = open_gxserver_database(&state.paths)
            .ok()
            .and_then(|db| {
                DomainRepository::new(&db, state.metadata.server_id.as_str())
                    .get_session(&project_id, &session_id)
                    .ok()
                    .flatten()
            })
            .is_some_and(|current| crate::agents::stored_activity_is_working(&current));
        if !still_working {
            return;
        }
        let at_ms = now_ms();
        if record_interrupted {
            if let Ok(db) = open_gxserver_database(&state.paths) {
                let _ = crate::session_chat_agent_restarts::record_agent_restarted_mid_turn(
                    &db,
                    &project_id,
                    &session_id,
                    at_ms,
                );
            }
        }
        let mut params = Map::new();
        params.insert("projectId".to_string(), json!(project_id));
        params.insert("sessionId".to_string(), json!(session_id));
        params.insert("agentName".to_string(), json!(agent_name));
        params.insert("eventName".to_string(), json!("Interrupt"));
        params.insert("status".to_string(), json!("idle"));
        params.insert("timestamp".to_string(), json!(at_ms));
        let _ = crate::server::dispatch_agent_http_blocking(
            &state,
            "/api/ingestAgentHookEvent".to_string(),
            format!("acp-host-exited-{project_id}-{session_id}"),
            params,
        );
        if record_interrupted {
            crate::session_chat_agent_restart::note_agent_restarted(
                &state,
                &project_id,
                &session_id,
            );
        }
    });
}

/// BLOCKING (one `zmx list` when candidates exist, a process scan every `AGENT_CHECK_EVERY_MS`,
/// SQLite only when presentation revision / running rows change or heal attention updates).
fn tick(state: &AppState, cache: &mut SelfHealTickCache) -> Vec<HealDue> {
    if heal::server_stopping() {
        return Vec::new();
    }
    let db_path = state.paths.state_db_file.to_string_lossy().to_string();
    let db_stamp = crate::presentation::DbFileStamp::read(&db_path);
    let presentation_changes = state.event_hub.presentation_change_count();
    let sessions_write_gen = crate::domain::sessions_write_generation();
    let presentation_rev_gen = crate::presentation::presentation_revision_write_generation();

    let mut db = None;
    let fast_hit = cache.initialized
        && cache.db_path == db_path
        && cache.server_id == state.metadata.server_id
        && cache.db_stamp == db_stamp
        && cache.presentation_changes == presentation_changes
        && cache.sessions_write_gen == sessions_write_gen
        && cache.presentation_rev_gen == presentation_rev_gen;

    if !fast_hit {
        let Ok(conn) = open_gxserver_database(&state.paths) else {
            return Vec::new();
        };
        let Ok(presentation_revision) = crate::presentation::read_presentation_revision(&conn)
        else {
            return Vec::new();
        };
        let running_index_stamp = crate::domain::running_sessions_index_stamp(&conn);
        let revision_hit = cache.initialized
            && cache.db_path == db_path
            && cache.server_id == state.metadata.server_id
            && cache.presentation_revision == presentation_revision
            && cache.sessions_write_gen == sessions_write_gen
            && cache.running_index_stamp == running_index_stamp;
        if revision_hit {
            cache.db_stamp = db_stamp;
            cache.presentation_changes = presentation_changes;
            cache.presentation_rev_gen = presentation_rev_gen;
        } else {
            let Ok((candidates, by_key)) = load_heal_candidates(&conn) else {
                return Vec::new();
            };
            cache.db_path = db_path;
            cache.server_id = state.metadata.server_id.clone();
            cache.db_stamp = db_stamp;
            cache.presentation_changes = presentation_changes;
            cache.sessions_write_gen = sessions_write_gen;
            cache.presentation_rev_gen = presentation_rev_gen;
            cache.presentation_revision = presentation_revision;
            cache.running_index_stamp = running_index_stamp;
            cache.candidates = candidates;
            cache.by_key = by_key;
            cache.initialized = true;
        }
        db = Some(conn);
    }

    let now = now_ms();
    let now_iso = crate::presentation::now_iso();
    let candidates = cache
        .candidates
        .iter()
        .filter(|candidate| {
            !crate::agents::draft_agent_switch_in_progress(&candidate.key.0, &candidate.key.1)
        })
        .map(|candidate| {
            let working = matches!(
                crate::presentation::presentation_activity(&candidate.session, &now_iso).as_str(),
                "working" | "attention"
            );
            (candidate.key.clone(), candidate.zmx_name.clone(), working)
        })
        .collect::<Vec<_>>();

    let sightings = if candidates.is_empty() {
        Vec::new()
    } else {
        // No reading, no judgment: a failed `zmx list` must never read as every daemon gone.
        let Ok(live) = read_cached_zmx_existing_session_names() else {
            return Vec::new();
        };
        let alive = candidates
            .iter()
            .filter(|(_, zmx_name, _)| live.contains(zmx_name))
            .map(|(key, _, _)| key.clone())
            .collect::<Vec<_>>();
        let check = heal::agent_check_due(&alive, now);
        let check_set: HashSet<&SessionKey> = check.iter().collect();
        let agents = if check.is_empty() {
            None
        } else {
            let names = candidates
                .iter()
                .filter(|(key, _, _)| check_set.contains(key))
                .map(|(_, zmx_name, _)| zmx_name.clone())
                .collect::<Vec<_>>();
            read_cached_zmx_session_process_identities(&names, &state.paths.home_dir).ok()
        };
        probe_working_sessions_without_agent(
            state,
            &cache.candidates,
            &cache.by_key,
            &candidates,
            &live,
            &check_set,
            agents.as_ref(),
        );
        let mut next_unseen_dead_acp = HashSet::new();
        let sightings: Vec<Sighting> = candidates
            .into_iter()
            .map(|(key, zmx_name, working)| {
                let session = cache
                    .by_key
                    .get(&key)
                    .map(|&idx| &cache.candidates[idx].session);
                let zmx_alive = live.contains(&zmx_name);
                if zmx_alive && session.is_some_and(crate::acp::session_is_acp) {
                    let session = session.expect("checked is_some_and");
                    // A Native turn held on an approval is still a turn: if its host dies there, the
                    // turn is cut off like a running one (`record_agent_restarted_mid_turn`).
                    let working = working
                        || crate::session_approval::session_awaits_approval(session, &now_iso);
                    if crate::acp::channel::live(&key.0, &key.1, "send").is_some() {
                        return Sighting {
                            daemon_alive: true,
                            agent_running: Some(true),
                            working,
                            key,
                        };
                    }
                    if acp_host_exited_in_live_daemon(state, session, &key, &zmx_name) {
                        if crate::session_self_heal::was_seen_alive(&key)
                            || cache.unseen_dead_acp.contains(&key)
                        {
                            clear_dead_acp_working_activity(state, session, &key);
                        } else {
                            // Confirm on a second consecutive tick before settling an unseen host,
                            // so a brand-new session whose host is still starting is never marked.
                            next_unseen_dead_acp.insert(key.clone());
                        }
                        return Sighting {
                            daemon_alive: false,
                            agent_running: Some(false),
                            working,
                            key,
                        };
                    }
                    // Host is still booting or undergoing an intentional account/mode switch.
                    return Sighting {
                        daemon_alive: true,
                        agent_running: Some(true),
                        working,
                        key,
                    };
                }
                Sighting {
                    daemon_alive: zmx_alive,
                    agent_running: agents
                        .as_ref()
                        .filter(|_| check_set.contains(&key))
                        .map(|agents| agents.contains_key(&zmx_name)),
                    working,
                    key,
                }
            })
            .collect();
        cache.unseen_dead_acp = next_unseen_dead_acp;
        sightings
    };

    let outcome = heal::observe(sightings, now);
    let gave_up_now = heal::gave_up_sessions();
    for (key, reason) in outcome.gave_up {
        cache.pending_gave_up.insert(key, (now, reason));
    }
    // Discard any deferred give-up whose episode ended (e.g. session recovered or left `running`)
    // or was superseded by a newer give-up episode before SQLite became available.
    cache
        .pending_gave_up
        .retain(|key, (gave_up_at, _)| gave_up_now.get(key) == Some(gave_up_at));
    if !cache.pending_gave_up.is_empty() {
        if db.is_none() {
            db = open_gxserver_database(&state.paths).ok();
        }
        if let Some(conn) = db.as_ref() {
            for (key, (_, reason)) in std::mem::take(&mut cache.pending_gave_up) {
                gave_up(state, conn, &key, &reason);
            }
        }
    }
    if !gave_up_now.is_empty() || cache.had_active_heal_notice {
        if !gave_up_now.is_empty() {
            cache.had_active_heal_notice = true;
        }
        if db.is_none() {
            db = open_gxserver_database(&state.paths).ok();
        }
        if let Some(conn) = db.as_ref() {
            let has_active = !gave_up_now.is_empty();
            let repository = DomainRepository::new(conn, state.metadata.server_id.as_str());
            publish_attention(state, conn, &repository, gave_up_now);
            cache.had_active_heal_notice = has_active;
        }
    }
    outcome.heals
}

/// Sessions with a probe from [`probe_working_sessions_without_agent`] running, so a slow capture
/// is never stacked.
static GONE_PROBES_IN_FLIGHT: std::sync::LazyLock<Mutex<std::collections::HashSet<SessionKey>>> =
    std::sync::LazyLock::new(Default::default);

/// A session's place in [`GONE_PROBES_IN_FLIGHT`], given back when the probe ends, panics included.
struct GoneProbeInFlight(SessionKey);

impl Drop for GoneProbeInFlight {
    fn drop(&mut self) {
        GONE_PROBES_IN_FLIGHT
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.0);
    }
}

/// A session that reads working while this tick's process check found no agent in its live daemon
/// gets a fresh look through the chat detection funnel, so the gone-agent reconcile there
/// (session_chat_agent_gone_activity.rs) also reaches a session nobody has open. Working only:
/// the tick's own `working` counts attention too, and an attention is left alone unless it holds
/// an approval or question card or queued messages. The funnel's classifier decides whether the agent is gone; this
/// only asks it to look.
fn probe_working_sessions_without_agent(
    state: &AppState,
    cached_candidates: &[CachedHealCandidate],
    by_key: &HashMap<SessionKey, usize>,
    candidates: &[(SessionKey, String, bool)],
    live: &std::collections::HashSet<String>,
    checked: &HashSet<&SessionKey>,
    agents: Option<&HashMap<String, crate::zmx::ZmxProcessIdentity>>,
) {
    let Some(agents) = agents else {
        return;
    };
    for (key, zmx_name, _) in candidates {
        if !checked.contains(key) || !live.contains(zmx_name) || agents.contains_key(zmx_name) {
            continue;
        }
        let Some(session) = by_key.get(key).map(|&idx| &cached_candidates[idx].session) else {
            continue;
        };
        // A stored card or queued messages count too: a killed agent's approval leaves the session
        // in attention, and the funnel's look is what retires the card and lets the queue go
        // (session_chat_agent_gone_prompt.rs).
        if !crate::agents::stored_activity_is_working(session)
            && !crate::session_chat_agent_gone_prompt::session_needs_gone_probe(state, session)
        {
            continue;
        }
        if !GONE_PROBES_IN_FLIGHT
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(key.clone())
        {
            continue;
        }
        let slot = GoneProbeInFlight(key.clone());
        let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
        let agent = crate::session_chat_composer::session_chat_composer_agent_id(session);
        tokio::task::spawn_blocking(move || {
            let slot = slot;
            detector.detect_blocking(&slot.0 .0, &slot.0 .1, agent.as_deref(), true);
        });
    }
}

/// Shows every session Ghostex gave up on as needing attention: the red dot and one notification
/// (`publish_stuck_changes`), cleared once it runs again.
fn publish_attention(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    gave_up_now: HashMap<SessionKey, i64>,
) {
    let changes = coordinators::replace_session_quiet(
        QuietOwner::Heal,
        gave_up_now
            .into_iter()
            .map(|(key, at)| {
                (
                    key,
                    SessionQuiet {
                        last_output_at: None,
                        quiet_since: at,
                        stalled: true,
                        stuck: true,
                    },
                )
            })
            .collect(),
    );
    super::session_stall_runtime::publish_stuck_changes(
        state,
        db,
        repository,
        QuietOwner::Heal,
        changes,
    );
}

/// Whether the session is an open coordinator's thread, and whether it is a coordinator. A bot's
/// conversation is neither: it is never told to carry on (CDXC:Bots 2026-11-08, bot_projects.rs).
fn roles(db: &rusqlite::Connection, server_id: &str, key: &SessionKey) -> (bool, bool) {
    if crate::bot_projects::is_bot_conversation(&DomainRepository::new(db, server_id), &key.0) {
        return (false, false);
    }
    let thread = coordinators::read_thread(db, &key.0, &key.1)
        .ok()
        .flatten()
        .is_some_and(|thread| !thread.is_resolved());
    let coordinator = coordinators::read_coordinator(db, &key.0, &key.1)
        .ok()
        .flatten()
        .is_some();
    (thread, coordinator)
}

fn gave_up(state: &AppState, db: &rusqlite::Connection, key: &SessionKey, reason: &GiveUpReason) {
    if roles(db, state.metadata.server_id.as_str(), key).0 {
        heal::queue_report(
            key,
            HealReportKind::GaveUp {
                reason: reason.clone(),
            },
        );
    }
    log(
        state,
        "sessionSelfHealGaveUp",
        LogLevel::Warn,
        key,
        json!({ "reason": format!("{reason:?}") }),
    );
    // GitHub #782: with no conversation to come back on, or a Native host that failed at startup
    // each time it was restarted, nothing will start this agent, so the message waiting for it
    // fails with the reason and Retry instead of waiting.
    if matches!(reason, GiveUpReason::NothingToResume)
        || crate::acp::startup_error::get(&key.0, &key.1).is_some()
    {
        crate::session_chat_send_wake::fail_waiting_message_after_heal_gave_up(
            state, &key.0, &key.1,
        );
    }
}

fn log(state: &AppState, event: &str, level: LogLevel, key: &SessionKey, details: Value) {
    let mut details = details;
    details["projectId"] = json!(key.0);
    details["sessionId"] = json!(key.1);
    let _ = state.logger.log(GxserverLogInput {
        level,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(details),
    });
}

/// The row as it is now, plus whether its zmx daemon is still alive (needing sleep before wake),
/// if it still says running with its daemon or Native host gone.
fn still_dead(state: &AppState, key: &SessionKey) -> Option<(Value, bool)> {
    if heal::server_stopping() {
        return None;
    }
    let db = open_gxserver_database(&state.paths).ok()?;
    let session = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&key.0, &key.1)
        .ok()
        .flatten()?;
    if session.get("lifecycleState").and_then(Value::as_str) != Some("running") {
        return None;
    }
    let (_, zmx_name) = heal_candidate(&session)?;
    // The authoritative list, not the cached one: this decides a restart.
    let live = crate::zmx::read_zmx_existing_session_names().ok()?;
    if !live.contains(&zmx_name) {
        if let Some(evidence) = live_session_host_evidence(state, &session, key, &zmx_name) {
            log_skipped_live_host(state, key, &zmx_name, "stillDead", false, &evidence);
            return None;
        }
        return Some((session, false));
    }
    if acp_host_exited_in_live_daemon(state, &session, key, &zmx_name) {
        return Some((session, true));
    }
    if crate::acp::session_is_acp(&session) {
        if let Some(evidence) = live_acp_host_evidence(state, key, &zmx_name) {
            log_skipped_live_host(state, key, &zmx_name, "stillDead", true, &evidence);
        }
    }
    None
}

/// One restart: read the row again, wake it (resume command, same account or the wake's account
/// rules), then tell a thread or coordinator to carry on and queue the thread's report.
async fn heal_session(state: Arc<AppState>, due: HealDue) {
    let key = due.key.clone();
    let outcome = run_heal(&state, &due).await;
    let restarted = matches!(outcome, HealOutcome::Restarted);
    let failure = match &outcome {
        HealOutcome::Failed(error) => Some(error.clone()),
        _ => None,
    };
    let cancelled = matches!(outcome, HealOutcome::Cancelled);
    if let Some(reason) = heal::finish_heal(&key, now_ms(), outcome) {
        let gave_state = state.clone();
        let gave_key = key.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = open_gxserver_database(&gave_state.paths) {
                gave_up(&gave_state, &db, &gave_key, &reason);
            }
        })
        .await;
    }
    if restarted {
        log(
            &state,
            "sessionSelfHealed",
            LogLevel::Warn,
            &key,
            json!({ "attempt": due.attempt }),
        );
    } else if let Some(error) = failure {
        log(
            &state,
            "sessionSelfHealFailed",
            LogLevel::Warn,
            &key,
            json!({ "attempt": due.attempt, "reason": error }),
        );
    } else if cancelled {
        log(
            &state,
            "sessionSelfHealCancelled",
            LogLevel::Info,
            &key,
            json!({}),
        );
    }
}

async fn run_heal(state: &Arc<AppState>, due: &HealDue) -> HealOutcome {
    let key = &due.key;
    let read_state = state.clone();
    let read_key = key.clone();
    let Some((session, needs_sleep)) =
        tokio::task::spawn_blocking(move || still_dead(&read_state, &read_key))
            .await
            .ok()
            .flatten()
    else {
        return HealOutcome::Cancelled;
    };
    // Before the agent is started again, so the restarted agent's first rows sort after it.
    let lost_at = chrono::Utc::now().timestamp_millis();
    log(
        state,
        "sessionDaemonLost",
        LogLevel::Warn,
        key,
        json!({ "attempt": due.attempt, "wasWorking": due.was_working, "acpHostExited": needs_sleep }),
    );
    if !crate::session_chat_queue_runtime::can_start_on_its_conversation(state, &session).await {
        return HealOutcome::Hopeless(GiveUpReason::NothingToResume);
    }
    let body = json!({ "params": { "projectId": key.0, "sessionId": key.1 } });
    if needs_sleep {
        // When `acp-host` exited back to the shell inside a live zmx daemon, tear down the empty
        // shell daemon first so `/api/wakeSession` launches a fresh `acp-host` on the conversation.
        let slept = super::zmx_http::handle_zmx_lifecycle_http(
            state,
            "/api/sleepSession".to_string(),
            Uuid::new_v4().to_string(),
            &body,
        )
        .await;
        let sleep_ok = slept.response.status().is_success();
        let sleep_bytes = axum::body::to_bytes(slept.response.into_body(), 256 * 1024)
            .await
            .unwrap_or_default();
        let sleep_answer = serde_json::from_slice::<Value>(&sleep_bytes).unwrap_or(Value::Null);
        if !sleep_ok {
            let message = sleep_answer
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("the live session could not be stopped before restart")
                .chars()
                .take(300)
                .collect();
            return HealOutcome::Failed(message);
        }
        if sleep_answer
            .pointer("/result/kill/killed")
            .and_then(Value::as_bool)
            == Some(false)
        {
            return HealOutcome::Failed(
                "the live session daemon did not stop before restart".to_string(),
            );
        }
    }
    if crate::acp::session_is_acp(&session) {
        // Ensure the dead Native host's agent child process group is completely gone before
        // `/api/wakeSession` resumes the same conversation in a new host.
        let paths = state.paths.clone();
        let pid = key.0.clone();
        let sid = key.1.clone();
        let cleanup_res = tokio::task::spawn_blocking(move || {
            crate::acp::ensure_dead_host_child_stopped(&paths, &pid, &sid)
        })
        .await
        .unwrap_or_else(|err| Err(format!("Native child cleanup task failed: {err}")));
        if let Err(message) = cleanup_res {
            return HealOutcome::Failed(message);
        }
    }
    if let Some((_, zmx_name)) = heal_candidate(&session) {
        let check_state = state.clone();
        let check_session = session.clone();
        let check_key = key.clone();
        let check_zmx = zmx_name.clone();
        let found_live = tokio::task::spawn_blocking(move || {
            if let Some(evidence) =
                live_session_host_evidence(&check_state, &check_session, &check_key, &check_zmx)
            {
                log_skipped_live_host(
                    &check_state,
                    &check_key,
                    &check_zmx,
                    "beforeWake",
                    false,
                    &evidence,
                );
                true
            } else {
                false
            }
        })
        .await
        .unwrap_or(true);
        if found_live {
            return HealOutcome::Cancelled;
        }
    }
    // Read before the host was stopped, so it still says whether the user had pressed Stop.
    let held = (state.clone(), session.clone());
    let _ = tokio::task::spawn_blocking(move || {
        crate::session_chat_native_watch::host_died(&held.0, &held.1)
    })
    .await;
    let routed = super::zmx_http::handle_zmx_lifecycle_http(
        state,
        "/api/wakeSession".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    let ok = routed.response.status().is_success();
    let bytes = axum::body::to_bytes(routed.response.into_body(), 256 * 1024)
        .await
        .unwrap_or_default();
    let answer = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    crate::session_chat_options::forget_session_chat_options(state, &key.0, &key.1);
    if !ok {
        // An error answer carries its reason at the top level (`domain_error_response`), beside the `error` code.
        let message = answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("the session could not be started again")
            .chars()
            .take(300)
            .collect();
        return HealOutcome::Failed(message);
    }
    if answer.pointer("/result/attach/restoreBlocked").is_some() {
        return HealOutcome::Hopeless(GiveUpReason::RestartFailed(
            "its working folder no longer exists".to_string(),
        ));
    }
    // Recorded before the restart notice republishes the chat's state, so that frame carries it.
    if due.was_working && crate::acp::session_is_acp(&session) {
        let mark_state = state.clone();
        let mark_key = key.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = open_gxserver_database(&mark_state.paths) {
                let _ = crate::session_chat_agent_restarts::record_agent_restarted_mid_turn(
                    &db,
                    &mark_key.0,
                    &mark_key.1,
                    lost_at,
                );
            }
        })
        .await;
    }
    crate::session_chat_agent_restart::note_agent_restarted(state, &key.0, &key.1);
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        "sessionAgentSelfHealed",
        &key.0,
        &key.1,
        "The session's terminal ended under its running agent; restarted the agent on its own conversation.",
        &[],
    );
    let role_state = state.clone();
    let role_key = key.clone();
    let (thread, coordinator) = tokio::task::spawn_blocking(move || {
        open_gxserver_database(&role_state.paths)
            .map(|db| roles(&db, role_state.metadata.server_id.as_str(), &role_key))
            .unwrap_or((false, false))
    })
    .await
    .unwrap_or((false, false));
    if thread || coordinator {
        // Before the send, so the transcript row the message makes is never older than it.
        let carry_on_sent_at =
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let carry_on = super::coordinator_runtime::send_to_coordinator(
            state,
            key,
            heal::CARRY_ON_MESSAGE,
            &Uuid::new_v4().to_string(),
        )
        .await
        .err()
        .map(|error| error.chars().take(200).collect::<String>());
        if thread {
            // Before the hold lifts (`finish_heal`): a resumed thread that sits idle goes to the
            // idle watch (its cut-off turn) instead of reading as a finished turn.
            let clear_state = state.clone();
            let clear_key = key.clone();
            let watch_carry_on = carry_on.is_none();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = open_gxserver_database(&clear_state.paths) {
                    let _ = coordinators::clear_thread_observed_working(
                        &db,
                        &clear_key.0,
                        &clear_key.1,
                    );
                    if watch_carry_on {
                        watch_carry_on_message(&db, &clear_key, &carry_on_sent_at);
                    }
                }
            })
            .await;
            heal::queue_report(
                key,
                HealReportKind::Restarted {
                    attempt: due.attempt,
                    carry_on_error: carry_on,
                },
            );
        }
    } else if due.was_working {
        // Nobody supervises it: tell the user its task was cut off.
        let notify_state = state.clone();
        let notify_key = key.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(db) = open_gxserver_database(&notify_state.paths) else {
                return;
            };
            let repository = DomainRepository::new(&db, notify_state.metadata.server_id.as_str());
            let mut params = Map::new();
            params.insert("projectId".to_string(), json!(notify_key.0));
            params.insert("sessionId".to_string(), json!(notify_key.1));
            params.insert(
                "body".to_string(),
                json!("Restarted after it stopped: it ended unexpectedly while working, so its last task was cut off. Tell it to carry on."),
            );
            let _ = crate::notification_feed::create_notification_endpoint(
                &notify_state,
                &repository,
                &db,
                &params,
            );
        })
        .await;
    }
    HealOutcome::Restarted
}

/// Watches the "carry on" a restarted thread was sent as its pending message, so the turn it
/// starts is reported (or, when the thread never takes it, the coordinator hears it was not
/// delivered).
///
/// CDXC:Coordinators 2026-11-29 WHY:
/// Every zmx daemon on the computer died at 08:58 and the Maestro Ed coordinator's thread G2tin was restarted twice; its resumed agent had lost its task, answered "carry on" in seconds with "What were you having me do?" and stopped. The supervisor skips a thread while its restart report is pending (the coordinator, restarted too, took a while to take it) and the restart cleared `observedWorking`, so it never saw that turn working: its end was never reported, and with no report yet (`reportedAt` empty) no idle watch started either. The coordinator had been told "Nothing to do: you hear from it when it finishes" and called the work in progress for eleven hours. Watching the carry-on the way a coordinator's own message is watched (`pending_delivery` in coordinator_runtime/pending_message.rs) marks the thread seen working once its transcript records the message, whatever the timing, so the next idle tick reports that turn's final message.
fn watch_carry_on_message(db: &rusqlite::Connection, key: &SessionKey, sent_at: &str) {
    let excerpt = coordinators::pending_message_excerpt(heal::CARRY_ON_MESSAGE);
    let _ = coordinators::set_thread_pending_message(db, &key.0, &key.1, &excerpt, sent_at, None);
}
