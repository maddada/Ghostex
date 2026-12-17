//! Safe one-click actions for `/api/resourcesAction`: stop a heavy build/command, clean safe
//! Linux RAM `/tmp` files, restart a bloated agent, sleep a single session (terminal or native),
//! or sleep all idle agents.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::domain::DomainStateError;
use crate::memory_guard::{alive_members, signal_processes, Member, StopSignal};
use crate::server::AppState;

use super::model::{format_mb_compact, ProcessMember, ResourceRowKind};
use super::snapshot::is_ghostex_core_process;

const STOP_BUILD_TERM_GRACE: Duration = Duration::from_secs(5);
const STOP_BUILD_POLL: Duration = Duration::from_millis(100);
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

    // Tell the owning agent that the user stopped this build from Resources so it doesn't loop.
    if let (Some(project_id), Some(session_id)) = (project_id, session_id) {
        let note = format!(
            "I stopped {label} ({}) from Ghostex Resources to free memory. Don't restart it automatically unless I ask.",
            format_mb_compact(estimated_freed_bytes as f64 / (1024.0 * 1024.0))
        );
        let request = Uuid::new_v4().to_string();
        let interrupt_body = json!({
            "params": {
                "projectId": project_id,
                "sessionId": session_id,
                "sendRequestId": request,
            }
        });
        let _ = crate::session_chat_send::handle_interrupt_session_chat_http(
            state,
            "/api/interruptSessionChat".to_string(),
            Uuid::new_v4().to_string(),
            &interrupt_body,
        )
        .await;
        let send_body = json!({
            "params": {
                "projectId": project_id,
                "sessionId": session_id,
                "text": note,
                "sendRequestId": request,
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

    Ok(json!({
        "ok": true,
        "stoppedCount": verified.len().saturating_sub(survivors.len()),
        "stillRunning": survivors.len(),
        "freedBytes": estimated_freed_bytes,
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

    let mut killed_leftovers = 0usize;
    if !leftovers.is_empty() {
        tokio::time::sleep(RESTART_LEFTOVER_GRACE).await;
        let members: Vec<Member> = leftovers
            .into_iter()
            .map(|m| Member {
                pid: m.pid,
                start: m.start,
            })
            .collect();
        killed_leftovers = tokio::task::spawn_blocking(move || {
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
        .unwrap_or(0);
    }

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
    if !routed.response.status().is_success() {
        return Err(DomainStateError {
            code: "invalidState",
            message: "Couldn't put that agent to sleep.".to_string(),
        });
    }
    Ok(json!({ "ok": true }))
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
        if routed.response.status().is_success() {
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
