//! CDXC:SessionStatus 2026-09-06 WHY:
//! Subagents and Claude monitors can outlive the lead turn while nobody follows its chat. Probe running Antigravity, Claude, Codex, Hermes and OMP sessions on the daemon's clock so the shared status projection discovers and retires that work without an open chat.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::session_chat_follower::{
    session_chat_agent_for_session, session_chat_display_agent_for_session,
};
use crate::session_chat_options::{
    session_chat_option_agent, SessionChatOptionAgent, SESSION_CHAT_OPTION_CACHE_TTL,
};
use crate::storage::open_gxserver_database;

const FLEET_STATUS_INTERVAL: Duration = Duration::from_secs(5);
const IDLE_CLAUDE_CAPTURE_BACKOFF: Duration = Duration::from_secs(25);

struct FleetStatusLoopState {
    db_path: String,
    server_id: String,
    db_stamp: crate::presentation::DbFileStamp,
    presentation_changes: u64,
    sessions_write_gen: u64,
    presentation_rev_gen: u64,
    presentation_revision: i64,
    running_index_stamp: (i64, Option<String>),
    /// Filtered running sessions that need fleet or Empryo observation, cached across unchanged
    /// ticks so idle cycles never re-query or re-hydrate full rows from SQLite.
    sessions: Vec<serde_json::Value>,
    candidate_names: Vec<String>,
    /// Last 512-row `zmx history` capture time per idle Claude session (neither `working` nor
    /// holding an active fleet/monitor marker), backing off idle captures from 5s to 25s.
    idle_claude_captures: HashMap<String, Instant>,
    initialized: bool,
}

impl FleetStatusLoopState {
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
            sessions: Vec::new(),
            candidate_names: Vec::new(),
            idle_claude_captures: HashMap::new(),
            initialized: false,
        }
    }
}

/// CDXC:SessionStatus 2026-09-06 WHY:
/// A crashed child may leave an unfinished turn on disk. A root startup/resume starts a new process run; old child turns must not make that resumed thread work forever. Compaction keeps the current children alive.
pub(crate) fn record_agent_start(
    repository: &DomainRepository<'_>,
    session: &serde_json::Value,
    params: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<serde_json::Value>, crate::domain::DomainStateError> {
    use serde_json::{json, Value};
    let agent = params.get("agentName").and_then(Value::as_str);
    if !matches!(agent, Some("codex" | "claude"))
        || !params
            .get("eventName")
            .and_then(Value::as_str)
            .is_some_and(|event| {
                event
                    .replace(['_', '-'], "")
                    .eq_ignore_ascii_case("sessionstart")
            })
        || !matches!(
            params.get("hookSource").and_then(Value::as_str),
            Some("startup" | "resume" | "clear")
        )
    {
        return Ok(None);
    }
    let mut runtime = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime.insert(
        if agent == Some("claude") {
            "sessionChatClaudeStartedAt"
        } else {
            "sessionChatCodexStartedAt"
        }
        .to_string(),
        json!(crate::domain::now_iso()),
    );
    let update = json!({
        "projectId": session.get("projectId"),
        "sessionId": session.get("sessionId"),
        "runtimeSettings": runtime,
    });
    repository
        .update_session(update.as_object().unwrap())
        .map(Some)
}

/// The agents `read_fleet` can read a subagent roster for.
pub(crate) fn has_fleet_reader(agent: Option<SessionChatOptionAgent>) -> bool {
    matches!(
        agent,
        Some(
            SessionChatOptionAgent::Antigravity
                | SessionChatOptionAgent::Claude
                | SessionChatOptionAgent::Codex
                | SessionChatOptionAgent::Hermes
                | SessionChatOptionAgent::Omp
        )
    )
}

pub(crate) fn read_fleet(
    session: &serde_json::Value,
    screen: Option<&str>,
) -> anyhow::Result<Option<crate::session_chat_agent_fleet::SessionChatAgentFleet>> {
    read_fleet_with_observation(
        session,
        crate::session_chat_fleet_progress::ScreenObservation::Observed(screen),
    )
}

fn read_fleet_with_observation(
    session: &serde_json::Value,
    observation: crate::session_chat_fleet_progress::ScreenObservation<'_>,
) -> anyhow::Result<Option<crate::session_chat_agent_fleet::SessionChatAgentFleet>> {
    // The display agent keeps `omp`, which the transcript agent folds into Pi.
    match session_chat_option_agent(session_chat_display_agent_for_session(session).as_deref()) {
        Some(SessionChatOptionAgent::Claude) => {
            crate::session_chat_claude_fleet::read_claude_fleet(session, observation)
        }
        Some(SessionChatOptionAgent::Codex) => {
            crate::session_chat_codex_fleet::read_codex_fleet(session)
        }
        Some(SessionChatOptionAgent::Hermes) => {
            crate::session_chat_hermes_fleet::read_hermes_fleet(session)
        }
        Some(SessionChatOptionAgent::Omp) => crate::session_chat_omp_fleet::read_omp_fleet(session),
        Some(SessionChatOptionAgent::Antigravity) => {
            crate::session_chat_antigravity_fleet::read_antigravity_fleet(session)
        }
        _ => Ok(None),
    }
}

/// CDXC:ServerDaemon 2026-09-23 WHY:
/// Aborting the async task does not stop its blocking fleet scan. Windows shutdown kept spawning history probes for other sessions for 25 seconds after the listener closed, holding the installed executable open. Keep the shutdown receiver inside that scan so it stops between probes even after its async owner is aborted.
pub(crate) fn spawn_fleet_status_task(state: &Arc<AppState>) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let mut shutdown = state.shutdown_tx.subscribe();
    let mut loop_state = FleetStatusLoopState::new();
    tokio::spawn(async move {
        loop {
            let refreshing = state.clone();
            (shutdown, loop_state) = match tokio::task::spawn_blocking(move || {
                refresh_fleet_status(&refreshing, &shutdown, &mut loop_state);
                (shutdown, loop_state)
            })
            .await
            {
                Ok(returned) => returned,
                // One session's transcript made the scan panic (crash_report.rs logged it). The
                // scan took its state with it, so start over instead of leaving every session's
                // fleet status frozen until gxserver restarts.
                Err(error) if error.is_panic() => {
                    (state.shutdown_tx.subscribe(), FleetStatusLoopState::new())
                }
                Err(_) => return,
            };
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(FLEET_STATUS_INTERVAL) => {}
            }
        }
    })
}

fn refresh_fleet_status(
    state: &AppState,
    shutdown: &tokio::sync::broadcast::Receiver<()>,
    loop_state: &mut FleetStatusLoopState,
) {
    let stopping = || shutdown.is_closed() || !shutdown.is_empty();
    if stopping() {
        return;
    }
    let db_path = state.paths.state_db_file.to_string_lossy().to_string();
    let db_stamp = crate::presentation::DbFileStamp::read(&db_path);
    let presentation_changes = state.event_hub.presentation_change_count();
    let sessions_write_gen = crate::domain::sessions_write_generation();
    let presentation_rev_gen = crate::presentation::presentation_revision_write_generation();

    let mut db = None;
    let fast_hit = loop_state.initialized
        && loop_state.db_path == db_path
        && loop_state.server_id == state.metadata.server_id
        && loop_state.db_stamp == db_stamp
        && loop_state.presentation_changes == presentation_changes
        && loop_state.sessions_write_gen == sessions_write_gen
        && loop_state.presentation_rev_gen == presentation_rev_gen;

    if !fast_hit {
        let Ok(conn) = open_gxserver_database(&state.paths) else {
            return;
        };
        let Ok(presentation_revision) = crate::presentation::read_presentation_revision(&conn)
        else {
            return;
        };
        let running_index_stamp = crate::domain::running_sessions_index_stamp(&conn);
        let revision_hit = loop_state.initialized
            && loop_state.db_path == db_path
            && loop_state.server_id == state.metadata.server_id
            && loop_state.presentation_revision == presentation_revision
            && loop_state.sessions_write_gen == sessions_write_gen
            && loop_state.running_index_stamp == running_index_stamp;
        if revision_hit {
            loop_state.db_stamp = db_stamp;
            loop_state.presentation_changes = presentation_changes;
            loop_state.presentation_rev_gen = presentation_rev_gen;
        } else {
            let repository = DomainRepository::new(&conn, state.metadata.server_id.as_str());
            let Ok(all_running) = repository.running_sessions() else {
                return;
            };
            let mut filtered_sessions = Vec::new();
            let mut candidate_names = Vec::new();
            for session in all_running.iter() {
                // Native ACP sessions resolve their child process via `acp::channel::channel_state`
                // (`session_chat_fleet_process::native_host_child`) and never run an interactive
                // TUI inside `zmx`, so skip priming `zmx` `/proc` process identities for them.
                if !crate::acp::session_is_acp(session)
                    && matches!(
                        session_chat_option_agent(
                            session_chat_agent_for_session(session).as_deref()
                        ),
                        Some(SessionChatOptionAgent::Claude | SessionChatOptionAgent::Codex)
                    )
                {
                    if let Some(name) = session.get("zmxName").and_then(serde_json::Value::as_str) {
                        candidate_names.push(name.to_string());
                    }
                }
                let display_agent = session_chat_display_agent_for_session(session);
                if display_agent.as_deref() == Some("empryo")
                    || has_fleet_reader(session_chat_option_agent(display_agent.as_deref()))
                {
                    filtered_sessions.push(session.clone());
                }
            }
            loop_state.db_path = db_path;
            loop_state.server_id = state.metadata.server_id.clone();
            loop_state.db_stamp = db_stamp;
            loop_state.presentation_changes = presentation_changes;
            loop_state.sessions_write_gen = sessions_write_gen;
            loop_state.presentation_rev_gen = presentation_rev_gen;
            loop_state.presentation_revision = presentation_revision;
            loop_state.running_index_stamp = running_index_stamp;
            loop_state.sessions = filtered_sessions;
            loop_state.candidate_names = candidate_names;
            loop_state.initialized = true;
        }
        db = Some(conn);
    }

    if loop_state.sessions.is_empty() {
        loop_state.idle_claude_captures.clear();
        return;
    }

    let publisher = crate::session_chat_compacting::SessionChatCompactingPublisher::new(state);
    /*
    CDXC:SessionStatus 2026-09-11 WHY:
    `current_process` asks the process-identity cache for one session at a
    time. Prime the shared snapshot with every candidate first so the whole
    pass is served from one `zmx list` + `ps` probe instead of one per session.
    */
    if stopping() {
        return;
    }
    if !loop_state.candidate_names.is_empty() {
        let _ = crate::zmx::read_display_zmx_session_process_identities(
            &loop_state.candidate_names,
            &state.paths.home_dir,
        );
    }
    let now_iso = crate::presentation::now_iso();
    let mut live_claude_keys = HashSet::new();
    for session in loop_state.sessions.iter() {
        if stopping() {
            return;
        }
        let agent = session_chat_display_agent_for_session(session);
        if agent.as_deref() == Some("empryo") {
            if db.is_none() {
                db = open_gxserver_database(&state.paths).ok();
            }
            if let Some(conn) = db.as_ref() {
                let repository = DomainRepository::new(conn, state.metadata.server_id.as_str());
                crate::session_chat_empryo_events::observe_empryo_screen_events(
                    &repository,
                    session,
                );
            }
            continue;
        }
        let option_agent = session_chat_option_agent(agent.as_deref());
        if !has_fleet_reader(option_agent) {
            continue;
        }
        let (Some(project_id), Some(session_id)) = (
            session.get("projectId").and_then(serde_json::Value::as_str),
            session.get("sessionId").and_then(serde_json::Value::as_str),
        ) else {
            continue;
        };
        let is_acp = crate::acp::session_is_acp(session);
        let key = crate::server::session_observer_key(project_id, session_id);
        if option_agent == Some(SessionChatOptionAgent::Claude) && !is_acp {
            live_claude_keys.insert(key.clone());
        }
        if state
            .session_chat_option_cache
            .lock()
            .ok()
            .is_some_and(|cache| {
                cache.get(&key).is_some_and(|entry| {
                    entry.value.fleet_observed
                        && entry.fetched_at.elapsed() < SESSION_CHAT_OPTION_CACHE_TTL
                })
            })
        {
            continue;
        }
        // This daemon-wide observer reads evidence only. The full chat detector
        // can dismiss a Claude diff panel, which belongs to the user's open chat.
        // Native ACP Claude sessions have no interactive TUI footer in their `zmx` PTY (only
        // static host logs), so skip 512-row PTY captures for them altogether. For Terminal
        // Claude sessions, back off idle captures (not working, no active fleet or monitor)
        // from 5s to 25s while keeping 5s for working or active fleet/monitor sessions.
        let capture = if option_agent == Some(SessionChatOptionAgent::Claude) && !is_acp {
            let is_working =
                crate::presentation::presentation_activity(session, &now_iso) == "working";
            let has_fleet =
                crate::session_chat_compacting::session_chat_fleet_detected_at(session).is_some();
            let has_monitor =
                crate::session_chat_compacting::session_chat_monitor_detected_at(session).is_some();
            let is_idle_claude = !is_working && !has_fleet && !has_monitor;
            let skip_idle_capture = if is_idle_claude {
                loop_state
                    .idle_claude_captures
                    .get(&key)
                    .is_some_and(|at| at.elapsed() < IDLE_CLAUDE_CAPTURE_BACKOFF)
            } else {
                loop_state.idle_claude_captures.remove(&key);
                false
            };
            if skip_idle_capture {
                None
            } else {
                if db.is_none() {
                    db = open_gxserver_database(&state.paths).ok();
                }
                let capture = db.as_ref().and_then(|conn| {
                    let repository = DomainRepository::new(conn, state.metadata.server_id.as_str());
                    crate::zmx::read_zmx_session_history_capture(
                        &repository,
                        project_id,
                        session_id,
                    )
                    .ok()
                    .filter(|capture| !capture.truncated)
                });
                if is_idle_claude {
                    if capture.is_some() {
                        loop_state
                            .idle_claude_captures
                            .insert(key.clone(), Instant::now());
                    } else {
                        loop_state.idle_claude_captures.remove(&key);
                    }
                }
                capture
            }
        } else {
            None
        };
        if stopping() {
            return;
        }
        let previous_fleet =
            if option_agent == Some(SessionChatOptionAgent::Claude) && !is_acp && capture.is_none()
            {
                state
                    .session_chat_option_cache
                    .lock()
                    .ok()
                    .and_then(|cache| cache.get(&key).and_then(|entry| entry.value.fleet.clone()))
            } else {
                None
            };
        let screen_observation = match capture.as_ref() {
            Some(capture) => crate::session_chat_fleet_progress::ScreenObservation::Observed(Some(
                capture.text.as_str(),
            )),
            None if option_agent == Some(SessionChatOptionAgent::Claude) && !is_acp => {
                crate::session_chat_fleet_progress::ScreenObservation::Skipped {
                    previous: previous_fleet.as_ref().map(|fleet| fleet.agents.as_slice()),
                }
            }
            None => crate::session_chat_fleet_progress::ScreenObservation::Observed(None),
        };
        let fleet = read_fleet_with_observation(session, screen_observation).unwrap_or_else(|_| {
            previous_fleet
                .or_else(|| {
                    state
                        .session_chat_option_cache
                        .lock()
                        .ok()
                        .and_then(|cache| {
                            cache.get(&key).and_then(|entry| entry.value.fleet.clone())
                        })
                })
                .map(|fleet| fleet.unavailable())
        });
        if stopping() {
            return;
        }
        let observation = match option_agent {
            Some(SessionChatOptionAgent::Codex) => Some(None),
            Some(SessionChatOptionAgent::Claude) if is_acp => Some(None),
            Some(SessionChatOptionAgent::Claude) => capture.map(|capture| {
                // Claude Code counts background shells only in its mode line now (CDXC:SessionStatus
                // 2026-11-06 on `claude_footer_background_activity`).
                crate::session_chat_terminal_activity::with_claude_footer_background_work(
                    crate::session_chat_terminal_activity::detect_session_chat_terminal_activity(
                        agent.as_deref(),
                        &capture.text,
                    ),
                    &capture.text,
                    crate::presentation::presentation_activity(session, &now_iso) == "working",
                )
            }),
            _ => None,
        };
        let activity = observation.as_ref().and_then(|activity| activity.as_ref());
        let monitor =
            crate::session_chat_terminal_activity::is_session_chat_background_work_activity(
                activity,
            );
        if let Ok(mut cache) = state.session_chat_option_cache.lock() {
            if let Some(entry) = cache.get_mut(&key) {
                entry.projected_fleet =
                    Some(fleet.as_ref().is_some_and(|fleet| fleet.is_working()));
                if observation.is_some() {
                    entry.projected_monitor = Some(monitor);
                }
                entry.value.fleet = fleet.clone();
                entry.value.fleet_observed = true;
            }
        }
        if fleet.as_ref().is_some_and(|fleet| fleet.is_working())
            != crate::session_chat_compacting::session_chat_fleet_detected_at(session).is_some()
        {
            publisher.publish_fleet(
                project_id,
                session_id,
                fleet
                    .as_ref()
                    .filter(|fleet| fleet.is_working())
                    .map(|fleet| fleet.detected_at.as_str()),
            );
        }
        if observation.is_some()
            && monitor
                != crate::session_chat_compacting::session_chat_monitor_detected_at(session)
                    .is_some()
        {
            publisher.publish_monitor(
                project_id,
                session_id,
                activity
                    .filter(|_| monitor)
                    .map(|activity| activity.detected_at.as_str()),
            );
        }
    }
    loop_state
        .idle_claude_captures
        .retain(|key, _| live_claude_keys.contains(key));
}

#[cfg(test)]
pub(crate) fn refresh_fleet_status_once_for_test(state: &AppState) {
    let (_tx, rx) = tokio::sync::broadcast::channel(1);
    let mut loop_state = FleetStatusLoopState::new();
    refresh_fleet_status(state, &rx, &mut loop_state);
}
