use super::*;
use crate::domain::repository::session_marks::session_marks;

struct TitleSyncCandidate {
    project_id: String,
    session_id: String,
    key: String,
    fork_retry: Option<ForkInitialRenameTarget>,
    session: Value,
}

struct AgentMetadataTitleSyncCache {
    db_path: String,
    server_id: String,
    db_stamp: crate::presentation::DbFileStamp,
    presentation_changes: u64,
    sessions_write_gen: u64,
    presentation_rev_gen: u64,
    presentation_revision: i64,
    running_index_stamp: (i64, Option<String>),
    candidates: Vec<TitleSyncCandidate>,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct TitleSyncProviderFields {
    lifecycle_state: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct TitleSyncLaunchFields {
    icon: Option<String>,
    agent_id: Option<String>,
    agent: Option<String>,
    command: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct TitleSyncRuntimeFields {
    non_cli_mode: Option<bool>,
    acp_mode: Option<bool>,
    agent_id: Option<String>,
    agent_name: Option<String>,
    agent_session_id: Option<String>,
    agent_session_path: Option<String>,
    launch_agent_id: Option<String>,
    gxserver_fork_initial_rename_status: Option<String>,
    gxserver_first_prompt_auto_title_status: Option<String>,
    pending_agent_title_request_title: Option<String>,
    pending_agent_title_request_title_source: Option<String>,
    fork_first_prompt_auto_title_pending: Option<bool>,
    title_source: Option<String>,
    agent_activity: Option<Value>,
    session_chat_fleet_detected_at: Option<String>,
    session_chat_compacting_detected_at: Option<String>,
}

fn build_narrow_title_sync_session(
    project_id: &str,
    session_id: &str,
    title: Option<String>,
    agent_id: Option<String>,
    lifecycle_state: String,
    provider_json: Option<String>,
    launch_json: Option<String>,
    runtime_json: Option<String>,
) -> Value {
    let provider = provider_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<TitleSyncProviderFields>(raw).ok())
        .unwrap_or_default();
    let launch = launch_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<TitleSyncLaunchFields>(raw).ok())
        .unwrap_or_default();
    let runtime = runtime_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<TitleSyncRuntimeFields>(raw).ok())
        .unwrap_or_default();

    let mut provider_map = Map::new();
    if let Some(lifecycle) = provider.lifecycle_state {
        provider_map.insert("lifecycleState".to_string(), Value::String(lifecycle));
    }

    let mut launch_map = Map::new();
    if let Some(v) = launch.icon {
        launch_map.insert("icon".to_string(), Value::String(v));
    }
    if let Some(v) = launch.agent_id {
        launch_map.insert("agentId".to_string(), Value::String(v));
    }
    if let Some(v) = launch.agent {
        launch_map.insert("agent".to_string(), Value::String(v));
    }
    if let Some(v) = launch.command {
        launch_map.insert("command".to_string(), Value::String(v));
    }

    let mut runtime_map = Map::new();
    if let Some(v) = runtime.non_cli_mode {
        runtime_map.insert("nonCliMode".to_string(), Value::Bool(v));
    }
    if let Some(v) = runtime.acp_mode {
        runtime_map.insert("acpMode".to_string(), Value::Bool(v));
    }
    if let Some(v) = runtime.agent_id {
        runtime_map.insert("agentId".to_string(), Value::String(v));
    }
    if let Some(v) = runtime.agent_name {
        runtime_map.insert("agentName".to_string(), Value::String(v));
    }
    if let Some(v) = runtime.agent_session_id {
        runtime_map.insert("agentSessionId".to_string(), Value::String(v));
    }
    if let Some(v) = runtime.agent_session_path {
        runtime_map.insert("agentSessionPath".to_string(), Value::String(v));
    }
    if let Some(v) = runtime.launch_agent_id {
        runtime_map.insert("launchAgentId".to_string(), Value::String(v));
    }
    if let Some(v) = runtime.gxserver_fork_initial_rename_status {
        runtime_map.insert(
            "gxserverForkInitialRenameStatus".to_string(),
            Value::String(v),
        );
    }
    if let Some(v) = runtime.gxserver_first_prompt_auto_title_status {
        runtime_map.insert(
            "gxserverFirstPromptAutoTitleStatus".to_string(),
            Value::String(v),
        );
    }
    if let Some(v) = runtime.pending_agent_title_request_title {
        runtime_map.insert(
            "pendingAgentTitleRequestTitle".to_string(),
            Value::String(v),
        );
    }
    if let Some(v) = runtime.pending_agent_title_request_title_source {
        runtime_map.insert(
            "pendingAgentTitleRequestTitleSource".to_string(),
            Value::String(v),
        );
    }
    if let Some(v) = runtime.fork_first_prompt_auto_title_pending {
        runtime_map.insert(
            "forkFirstPromptAutoTitlePending".to_string(),
            Value::Bool(v),
        );
    }
    if let Some(v) = runtime.title_source {
        runtime_map.insert("titleSource".to_string(), Value::String(v));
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

    let mut row = Map::new();
    row.insert(
        "projectId".to_string(),
        Value::String(project_id.to_string()),
    );
    row.insert(
        "sessionId".to_string(),
        Value::String(session_id.to_string()),
    );
    if let Some(title) = title {
        row.insert("title".to_string(), Value::String(title));
    }
    if let Some(agent_id) = agent_id {
        row.insert("agentId".to_string(), Value::String(agent_id));
    }
    row.insert("lifecycleState".to_string(), Value::String(lifecycle_state));
    if !provider_map.is_empty() {
        row.insert("providerState".to_string(), Value::Object(provider_map));
    }
    row.insert("launchSettings".to_string(), Value::Object(launch_map));
    row.insert("runtimeSettings".to_string(), Value::Object(runtime_map));
    Value::Object(row)
}

fn load_title_sync_candidates(
    db: &rusqlite::Connection,
) -> std::result::Result<Vec<TitleSyncCandidate>, DomainStateError> {
    let mut statement = db
        .prepare_cached(
            "SELECT projectId, sessionId, title, agentId, lifecycleState, \
                    providerStateJson, launchSettingsJson, runtimeSettingsJson \
             FROM sessions \
             WHERE lifecycleState = 'running' \
             ORDER BY updatedAt DESC, projectId ASC, sessionId ASC",
        )
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite title sync query error: {error}"),
        })?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
            ))
        })
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite title sync query error: {error}"),
        })?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite title sync row error: {error}"),
        })?;
    let mut candidates = Vec::with_capacity(rows.len());
    for (
        project_id,
        session_id,
        title,
        agent_id,
        lifecycle_state,
        provider_json,
        launch_json,
        runtime_json,
    ) in rows
    {
        let project_id = project_id.trim().to_string();
        let session_id = session_id.trim().to_string();
        if project_id.is_empty() || session_id.is_empty() {
            continue;
        }
        let session = build_narrow_title_sync_session(
            &project_id,
            &session_id,
            title,
            agent_id,
            lifecycle_state,
            provider_json,
            launch_json,
            runtime_json,
        );
        let fork_retry = fork_initial_rename_retry_target(&session);
        let key = session_observer_key(&project_id, &session_id);
        candidates.push(TitleSyncCandidate {
            project_id,
            session_id,
            key,
            fork_retry,
            session,
        });
    }
    Ok(candidates)
}

/*
CDXC:SessionTitles 2026-08-11:
Codex writes canonical thread names to session_index.jsonl, both for `/rename`
and for its automatic first-turn title generation, but does not update its OSC
terminal title or emit a provider hook. Track the index revision for each live,
identified Codex session on gxserver's clock and only reconcile when that file
changes. The sidebar then receives the ordinary authoritative presentation
delta without client-local title state.
*/
pub(crate) fn spawn_agent_metadata_title_sync_task(
    state: &Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    let sync_state = state.clone();
    let revisions = Arc::new(Mutex::new(HashMap::<String, String>::new()));
    let candidate_cache = Arc::new(Mutex::new(None::<AgentMetadataTitleSyncCache>));
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let pass_state = sync_state.clone();
            let pass_revisions = revisions.clone();
            let pass_cache = candidate_cache.clone();
            let next_interval = crate::server::blocking_background(move || {
                run_agent_metadata_title_sync_pass(&pass_state, &pass_revisions, &pass_cache)
                    .unwrap_or(AGENT_METADATA_TITLE_SYNC_IDLE_INTERVAL)
            })
            .await
            .unwrap_or(AGENT_METADATA_TITLE_SYNC_IDLE_INTERVAL);

            tokio::select! {
                _ = shutdown_rx.recv() => break,
                _ = tokio::time::sleep(next_interval) => {}
            }
        }
    })
}

fn run_agent_metadata_title_sync_pass(
    state: &Arc<AppState>,
    revisions: &Arc<Mutex<HashMap<String, String>>>,
    candidate_cache: &Arc<Mutex<Option<AgentMetadataTitleSyncCache>>>,
) -> std::result::Result<Duration, DomainStateError> {
    let db_path = state.paths.state_db_file.to_string_lossy().to_string();
    let db_stamp = crate::presentation::DbFileStamp::read(&db_path);
    let presentation_changes = state.event_hub.presentation_change_count();
    let sessions_write_gen = crate::domain::sessions_write_generation();
    let presentation_rev_gen = crate::presentation::presentation_revision_write_generation();

    let mut db = None;
    let mut cache_guard = candidate_cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fast_hit = cache_guard.as_ref().is_some_and(|cached| {
        cached.db_path == db_path
            && cached.server_id == state.metadata.server_id
            && cached.db_stamp == db_stamp
            && cached.presentation_changes == presentation_changes
            && cached.sessions_write_gen == sessions_write_gen
            && cached.presentation_rev_gen == presentation_rev_gen
    });

    if !fast_hit {
        let conn = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let presentation_revision = crate::presentation::read_presentation_revision(&conn)?;
        let running_index_stamp = crate::domain::running_sessions_index_stamp(&conn);
        let revision_hit = cache_guard.as_ref().is_some_and(|cached| {
            cached.db_path == db_path
                && cached.server_id == state.metadata.server_id
                && cached.presentation_revision == presentation_revision
                && cached.sessions_write_gen == sessions_write_gen
                && cached.running_index_stamp == running_index_stamp
        });
        if revision_hit {
            if let Some(cached) = cache_guard.as_mut() {
                cached.db_stamp = db_stamp;
                cached.presentation_changes = presentation_changes;
                cached.presentation_rev_gen = presentation_rev_gen;
            }
        } else {
            let candidates = load_title_sync_candidates(&conn)?;
            *cache_guard = Some(AgentMetadataTitleSyncCache {
                db_path,
                server_id: state.metadata.server_id.clone(),
                db_stamp,
                presentation_changes,
                sessions_write_gen,
                presentation_rev_gen,
                presentation_revision,
                running_index_stamp,
                candidates,
            });
        }
        db = Some(conn);
    }

    let now_iso = crate::presentation::now_iso();
    let mut has_active_work = false;
    let mut live_keys = HashSet::new();
    let mut stat_cache: HashMap<PathBuf, Option<(u64, u128)>> = HashMap::new();
    let mut due_reconciles: Vec<(String, String, String, String)> = Vec::new();

    if let Some(cached) = cache_guard.as_ref() {
        for candidate in &cached.candidates {
            if let Some(target) = candidate.fork_retry.clone() {
                has_active_work = true;
                schedule_fork_initial_rename(state.as_ref().clone(), target);
            }
            if !has_active_work
                && crate::presentation::presentation_activity(&candidate.session, &now_iso)
                    == "working"
            {
                has_active_work = true;
            }
            let Some(revision) = agent_metadata_title_revision(
                &state.paths.home_dir,
                &candidate.session,
                &mut stat_cache,
            ) else {
                continue;
            };
            live_keys.insert(candidate.key.clone());
            let already_checked = revisions
                .lock()
                .ok()
                .and_then(|checked| checked.get(&candidate.key).cloned())
                .as_deref()
                == Some(revision.as_str());
            if already_checked {
                continue;
            }
            due_reconciles.push((
                candidate.project_id.clone(),
                candidate.session_id.clone(),
                candidate.key.clone(),
                revision,
            ));
        }
    }
    drop(cache_guard);

    if !due_reconciles.is_empty() {
        let conn = match db {
            Some(conn) => conn,
            None => open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
                code: "internalError",
                message: format!("SQLite gxserver state error: {error}"),
            })?,
        };
        let repository = DomainRepository::new(&conn, state.metadata.server_id.as_str());
        for (project_id, session_id, key, revision) in due_reconciles {
            // CDXC:SessionTitles 2026-11-11 WHY: one session's failure is logged and its revision left unrecorded so it retries next pass; returning would hold every later session until then.
            let synced = reconcile_agent_metadata_title_for_session(
                &repository,
                &project_id,
                &session_id,
                &state.paths.home_dir,
                "metadata-mismatch",
            )
            .and_then(|changed| {
                if changed {
                    schedule_presentation_session_delta(
                        state,
                        &conn,
                        &repository,
                        &project_id,
                        &session_id,
                    )?;
                }
                Ok(())
            });
            if let Err(error) = synced {
                log_agent_metadata_title_sync_failure(
                    state,
                    &project_id,
                    &session_id,
                    &error.message,
                );
                continue;
            }
            if let Ok(mut checked) = revisions.lock() {
                checked.insert(key, revision);
            }
        }
    }

    if let Ok(mut checked) = revisions.lock() {
        checked.retain(|key, _| live_keys.contains(key));
    }

    Ok(if has_active_work {
        AGENT_METADATA_TITLE_SYNC_ACTIVE_INTERVAL
    } else {
        AGENT_METADATA_TITLE_SYNC_IDLE_INTERVAL
    })
}

/*
CDXC:AgentScreenDetection 2026-08-24:
Follower health used to be reconciled ONLY when a presentation session delta
happened to arrive for that session. A follower that died or wedged while the
session produced no delta (which is exactly what a frozen chat looks like) then
stayed broken indefinitely. This sweep runs the same sync on gxserver's own
clock, so a dead or wedged task is aborted and respawned within one cadence.

Cost: `sync_session_chat_followers_for_all_sessions` returns before touching the
database whenever no follower entry has subscribers, so on an idle daemon this
is a map lock every ten seconds.
*/
pub(crate) fn spawn_session_chat_follower_sync_task(
    state: &Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    let sync_state = state.clone();
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let pass_state = sync_state.clone();
            let _ = crate::server::blocking_background(move || {
                sync_session_chat_followers_for_all_sessions(&pass_state, "periodic-follower-sync")
            })
            .await;

            tokio::select! {
                _ = shutdown_rx.recv() => break,
                _ = tokio::time::sleep(SESSION_CHAT_FOLLOWER_SYNC_INTERVAL) => {}
            }
        }
    })
}

/*
CDXC:StateSync 2026-07-29-00:00:
Sidebar V2's auto-settle window and spent-snooze collection are server rules, so
they run on gxserver's own clock instead of whichever client happens to be open.
The pass is deliberately cheap (one SQLite read, at most
`SESSION_LIFECYCLE_SWEEP_MAX_MUTATIONS` narrow writes) and rides the existing
background-task shape: blocking work off the async worker, shutdown through the
shared broadcast, one presentation delta per changed session.

Precision: auto-settle boundaries are days away and snooze wakes are resolved
client-side from `snoozedUntil` to the millisecond, so a one-minute cadence adds
no user-visible latency.

Scope: the auto-settle rule only applies when the shared sidebar settings file
selects Sidebar V2 (`read_sweep_auto_settle_after_days` returns `None` for V1,
which is also the default). Spent-snooze collection and the activity reset run
for everyone, so a user who flips back to V1 with snoozed rows still gets that
state groomed.
*/
pub(crate) fn spawn_session_lifecycle_sweep_task(
    state: &Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    let sweep_state = state.clone();
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let pass_state = sweep_state.clone();
            let pass_result = crate::server::blocking_background(move || {
                if let Err(error) = run_session_lifecycle_sweep_once(&pass_state) {
                    log_session_lifecycle_sweep_failure(&pass_state, &error.message);
                }
                // Tidy idle chats (session_auto_park.rs): its own statement, so a failure in either
                // pass never skips the other.
                if let Err(error) =
                    super::session_auto_park::run_session_auto_park_once(&pass_state)
                {
                    log_session_lifecycle_sweep_failure(&pass_state, &error.message);
                }
                crate::visual_pages::return_forgotten_change_requests(&pass_state);
                /*
                CDXC:Drafts 2026-10-23 WHY:
                Draft recovery pruning (closed and deleted sessions, 20 checkpoints per draft;
                the DECISION in session_chat_draft_recovery.rs) rides this worker: the first pass
                runs at startup, and later passes find nothing to prune unless a session closed or
                a draft passed its cap, which costs two reads and no write lock. Independent
                statement, so a failure in either pass never skips the other.
                */
                if let Err(error) = run_draft_recovery_prune_once(&pass_state) {
                    log_draft_recovery_prune_failure(&pass_state, &error.message);
                }
            })
            .await;
            if pass_result.is_none() {
                log_session_lifecycle_sweep_failure(&sweep_state, "sweep task panicked");
            }

            tokio::select! {
                _ = shutdown_rx.recv() => break,
                _ = tokio::time::sleep(SESSION_LIFECYCLE_SWEEP_INTERVAL) => {}
            }
        }
    })
}

pub(crate) fn run_session_lifecycle_sweep_once(
    state: &Arc<AppState>,
) -> std::result::Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let auto_settle_after_days = session_lifecycle::read_sweep_auto_settle_after_days(&state.paths);
    let auto_settle_on_finished_pull_request =
        session_lifecycle::auto_settle_on_finished_pull_request(auto_settle_after_days);
    let options = session_lifecycle::SessionLifecycleSweepOptions {
        auto_settle_after_days,
        auto_settle_on_finished_pull_request,
        max_mutations: session_lifecycle::SESSION_LIFECYCLE_SWEEP_MAX_MUTATIONS,
        now_iso: now_iso(),
    };
    /*
    CDXC:Git 2026-07-29-00:00:
    The sweep reads the git-status cache the refresh pass below maintains; it
    never probes. A cwd that has not been probed yet resolves to "unknown", which
    settles nothing, so a cold daemon simply waits for its first refresh pass.

    CDXC:Git 2026-07-30 (effective cwd):
    The disposition is resolved through the session's project, exactly like the
    probe pass and presentation, so PR-driven auto-settle can fire for a cwd-less
    agent session instead of silently reading "unknown" forever. The lookup map is
    built once per sweep; a session whose project row is gone resolves `None` and
    keeps the old "unknown settles nothing" behaviour.
    */
    let outcome = repository.try_with_project_metadata(|projects| {
        let projects_by_id: HashMap<&str, &Value> = projects
            .iter()
            .filter_map(|project| {
                project
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(|project_id| (project_id, project))
            })
            .collect();
        session_lifecycle::run_session_lifecycle_sweep(&repository, &options, &|session: &Value| {
            let project = session
                .get("projectId")
                .and_then(Value::as_str)
                .and_then(|project_id| projects_by_id.get(project_id).copied());
            session_git_status::session_pull_request_disposition(session, project)
        })
    })?;
    for (project_id, session_id) in &outcome.changed {
        schedule_presentation_session_delta(state, &db, &repository, project_id, session_id)?;
    }
    Ok(())
}

/*
CDXC:Git 2026-07-29-00:00:
Sidebar V2's card row (branch, +n −n, PR badge) is server-owned, so the probing
happens here on gxserver's own clock instead of in whichever client is open.
The pass shape mirrors the lifecycle sweep: blocking work off the async worker,
shutdown through the shared broadcast, one presentation delta per changed
session.

Cost control lives in `session_git_status`: probes are keyed by UNIQUE session
cwd, cached with TTLs, bounded per pass, and every subprocess is time-boxed. The
pass only emits deltas for cwds whose status MEANINGFULLY changed — a re-probe
that finds the same branch and the same counts is silent, so a quiet machine
produces no event traffic at all.
*/
pub(crate) fn spawn_session_git_status_refresh_task(
    state: &Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    // Work mode reads the branch Git just published. Session links then reuse work mode's
    // caches. If either is slow, keep one more pass pending without making Git or bots wait.
    let (git_done, mut git_passes) = tokio::sync::mpsc::channel::<()>(1);
    let forge_state = state.clone();
    let mut forge_shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                _ = forge_shutdown.recv() => break,
                pass = git_passes.recv() => if pass.is_none() { break },
            }
            let pass_state = forge_state.clone();
            let pass_result = tokio::task::spawn_blocking(move || {
                if let Err(error) = super::work_mode_sync::run_work_mode_refresh_once(&pass_state) {
                    super::work_mode_sync::log_work_mode_refresh_failure(
                        &pass_state,
                        &error.message,
                    );
                }
                if let Err(error) =
                    super::session_links_sync::run_session_links_refresh_once(&pass_state)
                {
                    super::session_links_sync::log_session_links_refresh_failure(
                        &pass_state,
                        &error.message,
                    );
                }
            })
            .await;
            if pass_result.is_err() {
                super::work_mode_sync::log_work_mode_refresh_failure(
                    &forge_state,
                    "refresh task join failed",
                );
            }
            tokio::select! {
                _ = forge_shutdown.recv() => break,
                _ = tokio::time::sleep(SESSION_GIT_STATUS_REFRESH_INTERVAL) => {}
            }
        }
    });

    let refresh_state = state.clone();
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let pass_state = refresh_state.clone();
            let git_done = git_done.clone();
            let pass_result = tokio::task::spawn_blocking(move || {
                /*
                CDXC:StateSync 2026-07-29:
                Session git status remains Sidebar V2-only (plus the projects with
                work mode on, see `run_session_git_status_refresh_once`), so read the
                current setting for that pass. Project origin URLs are now also shown by
                the classic project's Copy Remote URL menu item, so their pass
                runs for both sidebar versions below.
                */
                let sidebar_v2_selected =
                    session_lifecycle::read_sidebar_v2_selected(&pass_state.paths);
                if let Err(error) =
                    run_session_git_status_refresh_once(&pass_state, sidebar_v2_selected)
                {
                    log_session_git_status_refresh_failure(&pass_state, &error.message);
                }
                let _ = git_done.try_send(());
                // Bot gateway dots and today's run counts: small file reads per bot and no spawn,
                // so they ride here too.
                if let Err(error) = super::bot_sync::run_bot_refresh_once(&pass_state) {
                    super::bot_sync::log_bot_warning(
                        &pass_state,
                        "botRefreshFailed",
                        &error.message,
                    );
                }
            })
            .await;
            if pass_result.is_err() {
                log_session_git_status_refresh_failure(&refresh_state, "refresh task join failed");
            }
            let abandoned_readers = session_git_status::take_abandoned_command_readers();
            if abandoned_readers > 0 {
                log_session_git_status_reader_abandoned(&refresh_state, abandoned_readers);
            }

            tokio::select! {
                _ = shutdown_rx.recv() => break,
                _ = tokio::time::sleep(SESSION_GIT_STATUS_REFRESH_INTERVAL) => {}
            }
        }
    })
}

/// Refreshes per-project git origin/root, discovered icon, and multi-repo membership independently
/// of the session git-status pass so slow session probes never delay project identity or icons.
pub(crate) fn spawn_project_metadata_refresh_task(
    state: &Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    let refresh_state = state.clone();
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let pass_state = refresh_state.clone();
            let pass_result = tokio::task::spawn_blocking(move || {
                if let Err(error) = run_project_git_remote_refresh_once(&pass_state, true) {
                    log_project_git_remote_refresh_failure(&pass_state, &error.message);
                }
                if let Err(error) = run_project_icon_refresh_once(&pass_state) {
                    log_project_icon_refresh_failure(&pass_state, &error.message);
                }
                if let Err(error) = run_project_repos_refresh_once(&pass_state) {
                    log_project_repos_refresh_failure(&pass_state, &error.message);
                }
            })
            .await;
            if pass_result.is_err() {
                log_project_git_remote_refresh_failure(
                    &refresh_state,
                    "project metadata refresh task join failed",
                );
            }
            let abandoned_remote_readers =
                session_git_status::take_abandoned_project_git_remote_readers();
            if abandoned_remote_readers > 0 {
                log_project_git_remote_reader_abandoned(&refresh_state, abandoned_remote_readers);
            }

            tokio::select! {
                _ = shutdown_rx.recv() => break,
                _ = tokio::time::sleep(SESSION_GIT_STATUS_REFRESH_INTERVAL) => {}
            }
        }
    })
}

pub(crate) fn run_session_git_status_refresh_once(
    state: &Arc<AppState>,
    sidebar_v2_selected: bool,
) -> std::result::Result<(), DomainStateError> {
    /*
    CDXC:StateSync 2026-07-29:
    `refresh_session_git_status_cache` enforces the gate itself, so this early
    return is about the rest of the pass: on a V1 machine there is no reason to
    open SQLite and walk every session row to build a cwd set nobody will probe.
    */
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    /*
    CDXC:WorkMode 2026-10-09 WHY:
    Issues Workflow reads each session's branch and PR from this same probe, so a project with it
    on (or every project while Title sessions by their branch is on) is probed on a V1 machine
    too; every other project still waits for Sidebar V2.
    */
    let branch_titles = crate::work_mode::issues_workflow_settings().title_sessions_by_branch;
    let Some((sessions, targets, working_cwds)) =
        repository.try_with_project_metadata(|projects| {
            let work_mode_projects: HashSet<&str> = projects
                .iter()
                .filter(|project| branch_titles || crate::work_mode::project_work_mode(project))
                .filter_map(|project| project.get("projectId").and_then(Value::as_str))
                .collect();
            if !sidebar_v2_selected && work_mode_projects.is_empty() {
                return Ok(None);
            }
            let probes_session = |session: &Value| {
                sidebar_v2_selected
                    || session
                        .get("projectId")
                        .and_then(Value::as_str)
                        .is_some_and(|project_id| work_mode_projects.contains(project_id))
            };
            let projects_by_id: HashMap<&str, &Value> = projects
                .iter()
                .filter_map(|project| {
                    project
                        .get("projectId")
                        .and_then(Value::as_str)
                        .map(|project_id| (project_id, project))
                })
                .collect();
            let session_project = |session: &Value| -> Option<&Value> {
                session
                    .get("projectId")
                    .and_then(Value::as_str)
                    .and_then(|project_id| projects_by_id.get(project_id).copied())
            };
            // Both loops below skip every row that is not active, and a stopped row never is
            // (`effective_lifecycle_state` refuses to promote it), so the stopped rows are left in SQL.
            let sessions = repository.list_sessions_excluding_stopped(None)?;
            let generated_at = now_iso();
            let mut target_index: HashMap<String, usize> = HashMap::new();
            let mut targets: Vec<session_git_status::SessionGitRefreshInput> = Vec::new();
            let mut working_cwds: HashSet<String> = HashSet::new();
            let mut active_session_cwds: Vec<(String, String, String)> = Vec::new();
            for session in &sessions {
                if !crate::presentation::is_active(session) {
                    continue;
                }
                let Some(cwd) = session_git_status::effective_session_git_cwd(
                    session,
                    session_project(session),
                ) else {
                    continue;
                };
                let lifecycle = crate::presentation::effective_lifecycle_state(session);
                if lifecycle == "sleeping"
                    && session_project(session).is_some_and(|project| {
                        project["isRecentProject"] == true
                            && !crate::work_mode::project_work_mode(project)
                    })
                {
                    continue;
                }
                let tier = if lifecycle == "sleeping" {
                    session_git_status::SessionGitPollTier::Sleeping
                } else if !crate::presentation::working_only_in_background(session, &generated_at)
                    && crate::presentation::presentation_activity(session, &generated_at)
                        == "working"
                {
                    working_cwds.insert(cwd.clone());
                    session_git_status::SessionGitPollTier::Working
                } else {
                    session_git_status::SessionGitPollTier::Idle
                };
                if probes_session(session) {
                    if let Some(&idx) = target_index.get(&cwd) {
                        if tier > targets[idx].tier {
                            targets[idx].tier = tier;
                        }
                    } else {
                        target_index.insert(cwd.clone(), targets.len());
                        targets.push(session_git_status::SessionGitRefreshInput {
                            cwd: cwd.clone(),
                            tier,
                        });
                    }
                }
                if let (Some(project_id), Some(session_id)) = (
                    session.get("projectId").and_then(Value::as_str),
                    session.get("sessionId").and_then(Value::as_str),
                ) {
                    active_session_cwds.push((project_id.to_string(), session_id.to_string(), cwd));
                }
            }
            Ok(Some((active_session_cwds, targets, working_cwds)))
        })?
    else {
        session_git_status::set_working_worktrees(HashSet::new());
        return Ok(());
    };

    let working_roots: HashSet<std::path::PathBuf> = working_cwds
        .iter()
        .filter_map(|cwd| {
            session_git_status::git_stamp::resolve_repo_layout(std::path::Path::new(cwd))
                .map(|layout| layout.worktree_root)
        })
        .collect();
    session_git_status::set_working_worktrees(working_roots);

    // The cwd set is already limited to what may be probed, so the gate is open for it.
    let changed: HashSet<String> =
        session_git_status::refresh_session_git_status_cache_with_targets(
            &targets,
            true,
            sidebar_v2_selected,
        )
        .into_iter()
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    for (project_id, session_id, cwd) in &sessions {
        if !changed.contains(cwd) {
            continue;
        }
        schedule_presentation_session_delta(state, &db, &repository, project_id, session_id)?;
    }
    Ok(())
}

/*
CDXC:StateSync 2026-07-29-00:00:
Sidebar V2 groups the same repository across machines by its `origin` remote, so
gxserver resolves that remote for its own projects and ships it in presentation.

Scope: the projects presentation actually publishes — parked Recent Projects and
hidden carrier projects are skipped so they cost no git spawns. Registered
worktree projects resolve their FAMILY ROOT (see `project_git_remote_key`), so a
project and its worktrees share one probe and one answer.

Cost: with a 10-minute TTL almost every 60s pass finds nothing stale and spawns
nothing at all. A pass only emits deltas for projects whose remote actually
CHANGED, which for real repositories is approximately never.
*/
/// Project IDs that currently have at least one live (`running`) or pinned session, so their
/// family roots get probed first under the 24-per-pass budget instead of alphabetical order.
fn priority_project_ids(db: &rusqlite::Connection) -> HashSet<String> {
    session_marks(db)
        .map(|sessions| {
            sessions
                .iter()
                .filter(|session| session.in_use)
                .map(|session| session.project_id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Builds deduplicated published project probe paths with live/pinned projects first (each bucket
/// sorted alphabetically for determinism).
fn prioritized_project_paths(
    projects: &[Value],
    priority_ids: &HashSet<String>,
    key_of: fn(&Value) -> Option<String>,
) -> Vec<String> {
    let mut priority_paths: Vec<String> = Vec::new();
    let mut other_paths: Vec<String> = Vec::new();
    let mut priority_seen: HashSet<String> = HashSet::new();
    for project in projects {
        if !crate::presentation::should_include_presentation_project(project) {
            continue;
        }
        let is_priority = project
            .get("projectId")
            .and_then(Value::as_str)
            .is_some_and(|id| priority_ids.contains(id));
        if !is_priority {
            continue;
        }
        let Some(path) = key_of(project) else {
            continue;
        };
        if priority_seen.insert(path.clone()) {
            priority_paths.push(path);
        }
    }
    priority_paths.sort();

    let mut seen = priority_seen;
    for project in projects {
        if !crate::presentation::should_include_presentation_project(project) {
            continue;
        }
        let Some(path) = key_of(project) else {
            continue;
        };
        if seen.insert(path.clone()) {
            other_paths.push(path);
        }
    }
    other_paths.sort();
    priority_paths.extend(other_paths);
    priority_paths
}

pub(crate) fn run_project_git_remote_refresh_once(
    state: &Arc<AppState>,
    enabled: bool,
) -> std::result::Result<(), DomainStateError> {
    // Keep the caller gate ahead of the database read and path-set assembly.
    if !enabled {
        return Ok(());
    }
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let priority_ids = priority_project_ids(&db);
    let paths = repository.with_project_metadata(|projects| {
        prioritized_project_paths(
            projects,
            &priority_ids,
            project_git_remote::project_git_remote_key,
        )
    })?;

    let pass_started_at = now_iso();
    let (changed_list, definitive) =
        project_git_remote::refresh_project_git_remote_cache_with_results(&paths, enabled);
    // Re-read projects after probes complete so any project added or unparked mid-pass is kept
    // out of pruning and also receives deltas if it shares a changed family root.
    let changed: HashSet<String> = changed_list.into_iter().collect();
    let (fresh_wanted_paths, changed_project_ids) =
        repository.with_project_metadata(|fresh_projects| {
            let mut wanted = Vec::new();
            let mut delta_ids = Vec::new();
            for project in fresh_projects {
                if !crate::presentation::should_include_presentation_project(project) {
                    continue;
                }
                let Some(path) = project_git_remote::project_git_remote_key(project) else {
                    continue;
                };
                if changed.contains(&path) {
                    if let Some(project_id) = project.get("projectId").and_then(Value::as_str) {
                        delta_ids.push(project_id.to_string());
                    }
                }
                wanted.push(path);
            }
            (wanted, delta_ids)
        })?;
    project_git_remote::persist_project_git_remote_results_to_db(
        &db,
        &definitive,
        &fresh_wanted_paths,
        &pass_started_at,
    );
    for project_id in &changed_project_ids {
        schedule_presentation_project_delta(state, &db, &repository, project_id, "projectUpdated")?;
    }
    Ok(())
}

/*
CDXC:Icons 2026-07-29 (discovered icons):
Sidebar V2 shows each project the icon its own repository ships, so gxserver
discovers that icon for its own projects and ships it in presentation.

Scope, keying, and cost mirror the `origin` pass exactly: only the projects
presentation publishes (parked and hidden ones cost nothing), keyed on the
worktree FAMILY ROOT so a project and its worktrees share one answer, and a delta
only for projects whose icon CONTENT actually changed (which for a real
repository is approximately never).

It is a separate pass rather than an extra step inside the `origin` one so that a
failure, a budget, or a TTL change on either side stays local to that probe.
*/
pub(crate) fn run_project_icon_refresh_once(
    state: &Arc<AppState>,
) -> std::result::Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let priority_ids = priority_project_ids(&db);
    let (paths, published_entries) = repository.with_project_metadata(|projects| {
        let paths =
            prioritized_project_paths(projects, &priority_ids, project_icon::project_icon_key);
        let entries: Vec<(String, String)> = projects
            .iter()
            .filter(|project| crate::presentation::should_include_presentation_project(project))
            .filter_map(|project| {
                let path = project_icon::project_icon_key(project)?;
                let project_id = project.get("projectId")?.as_str()?.to_string();
                Some((project_id, path))
            })
            .collect();
        (paths, entries)
    })?;

    let changed: HashSet<String> = project_icon::refresh_project_icon_cache(&paths)
        .into_iter()
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    for (project_id, path) in &published_entries {
        if !changed.contains(path) {
            continue;
        }
        schedule_presentation_project_delta(state, &db, &repository, project_id, "projectUpdated")?;
    }
    Ok(())
}

/// Re-reads which repos each published project folder covers and sends a project delta for the
/// ones whose repos changed (multi_repo/cache.rs).
pub(crate) fn run_project_repos_refresh_once(
    state: &Arc<AppState>,
) -> std::result::Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let (paths, published_entries) = repository.with_project_metadata(|projects| {
        let mut paths: Vec<String> = Vec::new();
        let mut entries: Vec<(String, String)> = Vec::new();
        for project in projects {
            if !crate::presentation::should_include_presentation_project(project) {
                continue;
            }
            // A project's folder, with its extra folders when it has some (multi_repo/extras.rs).
            if let Some(path) = crate::multi_repo::extras::repo_key(project) {
                if !paths.iter().any(|existing| *existing == path) {
                    paths.push(path.clone());
                }
                if let Some(project_id) = project.get("projectId").and_then(Value::as_str) {
                    entries.push((project_id.to_string(), path));
                }
            }
        }
        (paths, entries)
    })?;
    let changed: HashSet<String> = crate::multi_repo::cache::refresh(&paths)
        .into_iter()
        .collect();
    for (project_id, path) in &published_entries {
        if !changed.contains(path) {
            continue;
        }
        schedule_presentation_project_delta(state, &db, &repository, project_id, "projectUpdated")?;
    }
    Ok(())
}

pub(crate) fn log_project_icon_refresh_failure(state: &Arc<AppState>, message: &str) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "projectIconRefreshFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(message.to_string()),
        details: None,
    });
}

pub(crate) fn log_project_repos_refresh_failure(state: &Arc<AppState>, message: &str) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "projectReposRefreshFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(message.to_string()),
        details: None,
    });
}

pub(crate) fn log_project_git_remote_refresh_failure(state: &Arc<AppState>, message: &str) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "projectGitRemoteRefreshFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(message.to_string()),
        details: None,
    });
}

pub(crate) fn log_session_git_status_refresh_failure(state: &Arc<AppState>, message: &str) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "sessionGitStatusRefreshFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(message.to_string()),
        details: None,
    });
}

/*
The pass itself is fine: a probe command exited, but something it left behind
still held its stdout pipe, so the thread draining that pipe had to be abandoned
instead of joined. Worth a line, because a machine that leaks these has a git or
`gh` helper surviving its process group.
*/
/// The same fact for the per-project `origin` probe, under its own event so the
/// leak is attributed to the pass that produced it.
pub(crate) fn log_project_git_remote_reader_abandoned(state: &Arc<AppState>, count: usize) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "projectGitRemoteReaderAbandoned".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({ "count": count })),
    });
}

pub(crate) fn log_session_git_status_reader_abandoned(state: &Arc<AppState>, count: usize) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "sessionGitStatusReaderAbandoned".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(json!({ "count": count })),
    });
}

pub(crate) fn run_draft_recovery_prune_once(
    state: &Arc<AppState>,
) -> std::result::Result<usize, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    crate::session_chat_draft_recovery::prune(&db)
}

pub(crate) fn log_draft_recovery_prune_failure(state: &Arc<AppState>, message: &str) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "draftRecoveryPruneFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(message.to_string()),
        details: None,
    });
}

fn log_agent_metadata_title_sync_failure(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    message: &str,
) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "agentMetadataTitleSyncFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(message.to_string()),
        details: Some(serde_json::json!({ "projectId": project_id, "sessionId": session_id })),
    });
}

pub(crate) fn log_session_lifecycle_sweep_failure(state: &Arc<AppState>, message: &str) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "sessionLifecycleSweepFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(message.to_string()),
        details: None,
    });
}

/*
CDXC:Worktrees 2026-07-29-00:00:
A worktree session starts on `ghostex/<8hex>` because nothing yet knows what the
work is. Once the session has a REAL title — from the auto-rename skill, from
first-prompt title generation, or from the user typing one — that name is the
better branch name, so gxserver renames the branch to `ghostex/<slug>`.

Why a pass instead of a hook: a title reaches a session through several
independent paths (rename RPC, agent-metadata reconciliation, the generated-title
job, terminal title events), and every one of them ends in the same durable
place. Reconciling from durable state is one code path instead of five, and it is
idempotent — `plan_worktree_branch_rename` is a pure function of the row, and the
marker it stamps makes the rename happen exactly once.

Cost: a pure read of the session table per minute. Git only runs when a rename is
actually due, and the pass touches at most
`WORKTREE_BRANCH_RENAME_MAX_PER_PASS` branches. A rename lands within one pass of
the title, and the branch label on the card refreshes with it because the git
status cache is re-probed for that cwd before the delta goes out.
*/
pub(crate) fn spawn_worktree_branch_rename_task(
    state: &Arc<AppState>,
) -> tokio::task::JoinHandle<()> {
    let sweep_state = state.clone();
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            let pass_state = sweep_state.clone();
            let pass_result = tokio::task::spawn_blocking(move || {
                if let Err(error) = run_worktree_branch_rename_once(&pass_state) {
                    log_worktree_branch_rename_failure(&pass_state, &error.message);
                }
            })
            .await;
            if pass_result.is_err() {
                log_worktree_branch_rename_failure(&sweep_state, "rename task join failed");
            }

            tokio::select! {
                _ = shutdown_rx.recv() => break,
                _ = tokio::time::sleep(WORKTREE_BRANCH_RENAME_SWEEP_INTERVAL) => {}
            }
        }
    })
}

pub(crate) fn run_worktree_branch_rename_once(
    state: &Arc<AppState>,
) -> std::result::Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut plans = Vec::new();
    for (project_id, session_id) in worktree_branch_rename_candidates(&repository)? {
        if plans.len() >= worktree_sessions::WORKTREE_BRANCH_RENAME_MAX_PER_PASS {
            break;
        }
        let Some(session) = repository.get_session(&project_id, &session_id)? else {
            continue;
        };
        if let Some(plan) = worktree_sessions::plan_worktree_branch_rename(&session) {
            plans.push(plan);
        }
    }
    for plan in plans {
        // CDXC:MultiRepo 2026-11-27: a session folder renames its one branch in every repo it
        // holds, or in none (session_folder::rename_branch undoes a half rename).
        if let Some((root, record)) =
            crate::multi_repo::record::find(std::path::Path::new(&plan.worktree_path))
        {
            if record.branch != plan.from_branch {
                continue;
            }
            let sources: Vec<std::path::PathBuf> = record
                .repos
                .iter()
                .map(|repo| std::path::PathBuf::from(&repo.source))
                .collect();
            let Some(renamed) = worktree_sessions::resolve_renamed_branch_name(
                &plan.title,
                &plan.from_branch,
                &|candidate| {
                    sources
                        .iter()
                        .any(|source| crate::multi_repo::git::branch_taken(source, candidate))
                },
            ) else {
                continue;
            };
            if crate::multi_repo::session_folder::rename_branch(&root, &renamed).is_err() {
                continue;
            }
            // A registered session folder (createWorktreeSession, the draft move) records it too.
            if let Some(project_id) =
                crate::server::worktree_ops::multi_repo::sync_session_folder_project_branch(
                    &repository,
                    &plan.worktree_path,
                    &renamed,
                )?
            {
                schedule_presentation_project_delta(
                    state,
                    &db,
                    &repository,
                    &project_id,
                    "projectUpdated",
                )?;
            }
            finish_worktree_branch_rename(state, &db, &repository, &plan, &renamed)?;
            continue;
        }
        /*
        Re-read the branch from the checkout itself: the marker says what
        gxserver created, but the user may have switched or renamed the branch
        in the meantime, and that decision wins.
        */
        if worktree_sessions::current_worktree_branch(&plan.worktree_path).as_deref()
            != Some(plan.from_branch.as_str())
        {
            continue;
        }
        let worktree_path = plan.worktree_path.clone();
        let Some(renamed) = worktree_sessions::resolve_renamed_branch_name(
            &plan.title,
            &plan.from_branch,
            &|candidate| worktree_sessions::worktree_branch_exists(&worktree_path, candidate),
        ) else {
            continue;
        };
        if !worktree_sessions::rename_worktree_branch(
            &plan.worktree_path,
            &plan.from_branch,
            &renamed,
        ) {
            continue;
        }
        finish_worktree_branch_rename(state, &db, &repository, &plan, &renamed)?;
    }
    Ok(())
}

/// Records a branch rename in the session's marker, then refreshes its card.
fn finish_worktree_branch_rename(
    state: &Arc<AppState>,
    db: &crate::storage::GxserverDatabase,
    repository: &DomainRepository<'_>,
    plan: &worktree_sessions::WorktreeBranchRenamePlan,
    renamed: &str,
) -> std::result::Result<(), DomainStateError> {
    let Some(session) = repository.get_session(&plan.project_id, &plan.session_id)? else {
        return Ok(());
    };
    if let Some(runtime_settings) = worktree_sessions::runtime_settings_with_renamed_worktree_branch(
        &session,
        renamed,
        &now_iso(),
    ) {
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(plan.project_id));
        update.insert("sessionId".to_string(), json!(plan.session_id));
        update.insert(
            "runtimeSettings".to_string(),
            Value::Object(runtime_settings),
        );
        repository.update_session(&update)?;
    }
    /*
    CDXC:StateSync 2026-07-29:
    Re-probing the renamed checkout is Sidebar V2 card data, so it answers to
    the same `sidebarVersion` gate as the background passes; on a V1 machine
    the rename still lands, it just does not warm a cache nothing reads. The
    read sits here rather than at the top of the pass because a rename is a
    rare event: most passes reach this line zero times.
    */
    session_git_status::invalidate_git_caches_for_path(&plan.worktree_path, true);
    session_git_status::refresh_session_git_status_cache(
        &[plan.worktree_path.clone()],
        session_lifecycle::read_sidebar_v2_selected(&state.paths),
    );
    schedule_presentation_session_delta(state, db, repository, &plan.project_id, &plan.session_id)?;
    Ok(())
}

/// The sessions whose worktree marker could still be due a branch rename, in `list_sessions`
/// order: a marker object whose `renamedAt` is missing or blank. `plan_worktree_branch_rename`
/// still makes the whole decision on each one.
///
/// CDXC:Worktrees 2026-10-23 WHY:
/// The pass hydrated every session row each minute (over ten thousand on a long-lived registry, six JSON columns each) to find the few that carry a worktree marker. `session_marks` knows the marked rows and only those are read in full.
fn worktree_branch_rename_candidates(
    repository: &DomainRepository<'_>,
) -> std::result::Result<Vec<(String, String)>, DomainStateError> {
    let sessions = session_marks(repository.db).map_err(crate::domain::sql_error)?;
    let mut unnamed: Vec<_> = sessions
        .iter()
        .filter(|session| session.unnamed_worktree)
        .collect();
    unnamed.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.project_id.cmp(&b.project_id))
            .then_with(|| a.session_id.cmp(&b.session_id))
    });
    Ok(unnamed
        .into_iter()
        .map(|session| (session.project_id.clone(), session.session_id.clone()))
        .collect())
}

pub(crate) fn log_worktree_branch_rename_failure(state: &Arc<AppState>, message: &str) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "worktreeBranchRenameFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(message.to_string()),
        details: None,
    });
}
