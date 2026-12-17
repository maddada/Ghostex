//! Safe one-click actions for `/api/resourcesAction`: stop a heavy build/command, clean safe
//! Linux RAM `/tmp` files, restart a bloated agent, sleep a single session (terminal or native),
//! or sleep all idle agents.

#[cfg(not(target_os = "windows"))]
use std::collections::{HashMap, HashSet};
#[cfg(not(target_os = "windows"))]
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
#[cfg(not(target_os = "windows"))]
use uuid::Uuid;

use crate::domain::DomainStateError;
#[cfg(not(target_os = "windows"))]
use crate::memory_guard::{alive_members, signal_processes, Member, StopSignal};
use crate::server::AppState;

#[cfg(not(target_os = "windows"))]
use super::model::format_mb_compact;
use super::model::{ProcessMember, ResourceRowKind};
#[cfg(not(target_os = "windows"))]
use super::snapshot::is_ghostex_core_process;

#[cfg(not(target_os = "windows"))]
const STOP_BUILD_TERM_GRACE: Duration = Duration::from_secs(5);
#[cfg(not(target_os = "windows"))]
const STOP_BUILD_POLL: Duration = Duration::from_millis(100);
#[cfg(not(target_os = "windows"))]
const RESTART_LEFTOVER_GRACE: Duration = Duration::from_secs(2);

pub(crate) async fn handle_action(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let result = match action {
        "stopBuild" => stop_build(state, params).await?,
        "cleanTmp" => clean_tmp().await?,
        "restartAgent" => restart_agent(state, params).await?,
        "sleepSession" => sleep_session(state, params).await?,
        "sleepIdle" => sleep_idle(state).await?,
        other => {
            return Err(DomainStateError::bad_request(format!(
                "Unknown resources action: {other}"
            )));
        }
    };
    super::invalidate_cache();
    Ok(result)
}

async fn stop_build(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    #[cfg(target_os = "windows")]
    {
        let _ = (state, params);
        return Err(DomainStateError::bad_request(
            "Stopping builds from Resources is not supported on Windows yet.",
        ));
    }
    #[cfg(not(target_os = "windows"))]
    stop_build_unix(state, params).await
}

#[cfg(not(target_os = "windows"))]
async fn stop_build_unix(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let requested = parse_members(params.get("members"));
    if requested.is_empty() {
        return Err(DomainStateError::bad_request(
            "stopBuild requires at least one process member.",
        ));
    }
    let label = params
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("build")
        .to_string();
    let project_id = optional_str(params, "projectId");
    let session_id = optional_str(params, "sessionId");

    let (verified, estimated_freed_bytes) = tokio::task::spawn_blocking(move || {
        let sampled = super::platform::sample_processes();
        let by_pid: HashMap<u32, _> = sampled.iter().map(|p| (p.pid, p)).collect();
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for p in &sampled {
            children.entry(p.ppid).or_default().push(p.pid);
        }
        let own = std::process::id();
        let mut targets: Vec<Member> = Vec::new();
        let mut seen = HashSet::new();
        let mut freed_bytes = 0_u64;

        let mut stack: Vec<u32> = Vec::new();
        for req in requested {
            if req.pid <= 1 || req.pid == own {
                continue;
            }
            if let Some(proc) = by_pid.get(&req.pid) {
                if proc.start == req.start && !is_ghostex_core_process(proc) {
                    stack.push(req.pid);
                }
            }
        }
        while let Some(pid) = stack.pop() {
            if !seen.insert(pid) {
                continue;
            }
            let Some(proc) = by_pid.get(&pid) else {
                continue;
            };
            if is_ghostex_core_process(proc) {
                continue;
            }
            freed_bytes = freed_bytes.saturating_add(proc.memory_bytes);
            targets.push(Member {
                pid: proc.pid,
                start: proc.start,
            });
            if let Some(kids) = children.get(&pid) {
                stack.extend(kids.iter().copied());
            }
        }
        (targets, freed_bytes)
    })
    .await
    .map_err(|err| DomainStateError {
        code: "internalError",
        message: format!("Couldn't inspect build processes: {err}"),
    })?;

    if verified.is_empty() {
        return Ok(json!({
            "ok": true,
            "stoppedCount": 0,
            "stillRunning": 0,
            "freedBytes": 0,
        }));
    }

    let term_targets = verified.clone();
    let _ = tokio::task::spawn_blocking(move || signal_processes(&term_targets, StopSignal::Term))
        .await;

    let deadline = Instant::now() + STOP_BUILD_TERM_GRACE;
    let mut survivors = verified.clone();
    while Instant::now() < deadline {
        tokio::time::sleep(STOP_BUILD_POLL).await;
        let check = survivors.clone();
        survivors = tokio::task::spawn_blocking(move || alive_members(&check))
            .await
            .unwrap_or_default();
        if survivors.is_empty() {
            break;
        }
    }

    if !survivors.is_empty() {
        let kill_targets = survivors.clone();
        let _ =
            tokio::task::spawn_blocking(move || signal_processes(&kill_targets, StopSignal::Kill))
                .await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let check = survivors.clone();
        survivors = tokio::task::spawn_blocking(move || alive_members(&check))
            .await
            .unwrap_or_default();
    }

    let stopped_count = verified.len().saturating_sub(survivors.len());
    // Tell the owning agent without interrupting its current turn so it doesn't restart the build.
    if stopped_count > 0 {
        if let (Some(project_id), Some(session_id)) = (project_id, session_id) {
            let note = format!(
                "I stopped {label} ({}) from Ghostex Resources to free memory. Don't restart it automatically unless I ask.",
                format_mb_compact(estimated_freed_bytes as f64 / (1024.0 * 1024.0))
            );
            let send_body = json!({
                "params": {
                    "projectId": project_id,
                    "sessionId": session_id,
                    "text": note,
                    "sendRequestId": Uuid::new_v4().to_string(),
                }
            });
            let _ = crate::session_chat_send::handle_send_session_chat_message_http(
                state,
                "/api/sendSessionChatMessage".to_string(),
                Uuid::new_v4().to_string(),
                &send_body,
            )
            .await;
        }
    }

    Ok(json!({
        "ok": true,
        "stoppedCount": stopped_count,
        "stillRunning": survivors.len(),
        "freedBytes": if stopped_count > 0 && survivors.is_empty() {
            estimated_freed_bytes
        } else {
            0
        },
    }))
}

async fn clean_tmp() -> Result<Value, DomainStateError> {
    let result = tokio::task::spawn_blocking(|| {
        let processes = super::platform::sample_processes();
        super::platform::clean_safe_tmpfs(&processes)
    })
    .await
    .map_err(|err| DomainStateError {
        code: "internalError",
        message: format!("Couldn't clean /tmp: {err}"),
    })?
    .map_err(|message| DomainStateError {
        code: "invalidState",
        message,
    })?;
    Ok(json!({
        "ok": true,
        "freedBytes": result.freed_bytes,
        "removedCount": result.removed_count,
        "removedLabels": result.removed_labels,
    }))
}

async fn restart_agent(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_id = required_str(params, "projectId")?;
    let session_id = required_str(params, "sessionId")?;
    let leftovers = parse_members(params.get("leftoverMembers"));

    let mut reload_params = Map::new();
    reload_params.insert("projectId".to_string(), json!(project_id));
    reload_params.insert("sessionId".to_string(), json!(session_id));
    crate::session_chat_agent_restart::reload(state, &reload_params).await?;

    #[cfg(not(target_os = "windows"))]
    let killed_leftovers = if !leftovers.is_empty() {
        tokio::time::sleep(RESTART_LEFTOVER_GRACE).await;
        let members: Vec<Member> = leftovers
            .into_iter()
            .map(|m| Member {
                pid: m.pid,
                start: m.start,
            })
            .collect();
        tokio::task::spawn_blocking(move || {
            let sampled = super::platform::sample_processes();
            let safe: Vec<Member> = alive_members(&members)
                .into_iter()
                .filter(|m| {
                    sampled
                        .iter()
                        .find(|p| p.pid == m.pid && p.start == m.start)
                        .is_some_and(|p| !is_ghostex_core_process(p))
                })
                .collect();
            signal_processes(&safe, StopSignal::Kill)
        })
        .await
        .unwrap_or(0)
    } else {
        0
    };
    #[cfg(target_os = "windows")]
    let killed_leftovers = {
        let _ = leftovers;
        0usize
    };

    Ok(json!({
        "ok": true,
        "leftoversKilled": killed_leftovers,
    }))
}

async fn sleep_session(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_id = required_str(params, "projectId")?;
    let session_id = required_str(params, "sessionId")?;
    let confirmed = params
        .get("confirmed")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // Server-side guard (Q1780): if a native chat has a live active build and the caller hasn't
    // explicitly confirmed, ask for confirmation even if the client's cached snapshot was stale.
    if !confirmed {
        let live = super::read_snapshot(state, true).await;
        let has_live_build = live.rows.iter().any(|row| {
            row.kind == ResourceRowKind::Agent
                && row.native_chat
                && row.has_active_build
                && row.owner_project_id.as_deref() == Some(project_id.as_str())
                && row.owner_session_id.as_deref() == Some(session_id.as_str())
        });
        if has_live_build {
            return Ok(json!({
                "ok": true,
                "slept": false,
                "needsConfirm": true,
            }));
        }
    }

    let body = json!({
        "params": {
            "projectId": project_id,
            "sessionId": session_id,
        }
    });
    let routed = crate::server::zmx_http::handle_zmx_lifecycle_http(
        state,
        "/api/sleepSession".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    let (slept, declined) = parse_sleep_lifecycle_outcome(routed).await?;
    Ok(json!({
        "ok": true,
        "slept": slept,
        "declined": declined,
    }))
}

async fn sleep_idle(state: &AppState) -> Result<Value, DomainStateError> {
    let snapshot = super::read_snapshot(state, true).await;
    let idle_targets: Vec<(String, String, f64)> = snapshot
        .rows
        .iter()
        .filter(|row| row.kind == ResourceRowKind::Agent && row.idle)
        .filter_map(|row| {
            Some((
                row.owner_project_id.clone()?,
                row.owner_session_id.clone()?,
                row.memory_mb,
            ))
        })
        .collect();

    let mut slept_count = 0usize;
    let mut estimated_freed_mb = 0.0_f64;
    for (project_id, session_id, memory_mb) in idle_targets {
        // Use the guarded automatic sleep trigger so gxserver re-checks live keep-awake leases,
        // queued messages, background work, and pending questions right before sleeping each row.
        let body = json!({
            "params": {
                "projectId": project_id,
                "sessionId": session_id,
                "sleepTrigger": "automatic",
            }
        });
        let routed = crate::server::zmx_http::handle_zmx_lifecycle_http(
            state,
            "/api/sleepSession".to_string(),
            Uuid::new_v4().to_string(),
            &body,
        )
        .await;
        if let Ok((true, _)) = parse_sleep_lifecycle_outcome(routed).await {
            slept_count += 1;
            estimated_freed_mb += memory_mb;
        }
    }

    Ok(json!({
        "ok": true,
        "sleptCount": slept_count,
        "estimatedFreedMb": estimated_freed_mb,
    }))
}

async fn parse_sleep_lifecycle_outcome(
    routed: crate::server::RoutedResponse,
) -> Result<(bool, Option<String>), DomainStateError> {
    if !routed.response.status().is_success() {
        return Err(DomainStateError {
            code: "invalidState",
            message: "Couldn't put that agent to sleep.".to_string(),
        });
    }
    let bytes = axum::body::to_bytes(routed.response.into_body(), 1024 * 1024)
        .await
        .map_err(|_| DomainStateError {
            code: "internalError",
            message: "Couldn't read sleep outcome.".to_string(),
        })?;
    let payload: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if payload.get("ok").and_then(Value::as_bool) == Some(false) {
        let message = payload
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Couldn't put that agent to sleep.")
            .to_string();
        return Err(DomainStateError {
            code: "invalidState",
            message,
        });
    }
    let result = payload.get("result").unwrap_or(&Value::Null);
    if let Some(reason) = result.get("declined").and_then(Value::as_str) {
        return Ok((false, Some(reason.to_string())));
    }
    if result
        .get("kill")
        .and_then(|kill| kill.get("killed"))
        .and_then(Value::as_bool)
        == Some(false)
    {
        return Ok((false, Some("stillRunning".to_string())));
    }
    Ok((true, None))
}

fn parse_members(value: Option<&Value>) -> Vec<ProcessMember> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value::<ProcessMember>(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn optional_str(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn required_str(params: &Map<String, Value>, key: &str) -> Result<String, DomainStateError> {
    optional_str(params, key)
        .ok_or_else(|| DomainStateError::bad_request(format!("Missing required field `{key}`.")))
}
