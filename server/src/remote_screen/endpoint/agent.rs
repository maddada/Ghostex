use axum::http::{Method, StatusCode};
use base64::Engine as _;
use serde_json::{json, Map, Value};

use super::{
    access::lock_refuses, broadcast_state_changed, device_may_use_screen, require_sharing_strict,
    EndpointResult, Refusal,
};
use crate::{
    remote_screen::{diagnose, gate, helper, lock, permissions, windows},
    security::Principal,
    server::{AppState, RoutedResponse},
};

fn require_agent_access(state: &AppState) -> Result<(), Refusal> {
    if !gate::remote_screen_agent_access_enabled(&state.paths) {
        return Err(Refusal::forbidden(
            "remoteScreenAgentAccessOff",
            "Agent access to the screen is off on this computer.",
        ));
    }
    Ok(())
}

async fn require_unlocked(
    state: &AppState,
    caller: &Principal,
    message: &'static str,
) -> Result<(), Refusal> {
    if lock_refuses(&state.paths, caller) && lock::is_screen_locked_off_thread().await {
        return Err(Refusal::new(
            StatusCode::LOCKED,
            "remoteScreenLocked",
            message,
        ));
    }
    Ok(())
}

async fn ensure_helper_for_agent(
    state: &AppState,
    read_only: bool,
    expected_epoch: Option<u64>,
) -> Result<helper::HelperTarget, Refusal> {
    let idle_timeout = gate::remote_screen_idle_timeout(&state.paths);
    let before = helper::current().map(|info| (info.agent_active, info.agent_controlling));
    let started = match helper::fetch_helper().await {
        Ok(()) => {
            helper::ensure_for_agent(&state.paths, idle_timeout, read_only, expected_epoch).await
        }
        Err(error) => Err(error),
    };
    match started {
        Ok(target) => {
            let after = helper::current().map(|info| (info.agent_active, info.agent_controlling));
            if after != before {
                broadcast_state_changed(state);
            }
            Ok(target)
        }
        Err(helper::StartError::HelperMissing) => Err(Refusal::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "remoteScreenHelperMissing",
            "This computer's Ghostex has no screen helper.",
        )),
        Err(helper::StartError::SharingOff) => Err(Refusal::forbidden(
            "remoteScreenOff",
            "Remote screen was turned off or restarted.",
        )),
        Err(helper::StartError::Revoked) => Err(Refusal::forbidden(
            "remoteScreenOff",
            "Sharing was stopped on this computer.",
        )),
        Err(helper::StartError::Failed(message)) => {
            let waiting = message.contains("Waiting for screen access");
            Err(Refusal::new(
                if waiting {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    StatusCode::INTERNAL_SERVER_ERROR
                },
                if waiting {
                    diagnose::NEEDS_SCREEN_RECORDING
                } else {
                    "remoteScreenFailed"
                },
                message,
            ))
        }
        Err(helper::StartError::Diagnosed(problems)) => {
            diagnose::record(&state.paths, Some("Agent"), &problems);
            recheck_permissions(state, &problems).await;
            let problem = first_blocking(problems);
            Err(Refusal::new(
                StatusCode::SERVICE_UNAVAILABLE,
                problem.code,
                problem.message(),
            ))
        }
    }
}

/// A start that a Mac's permissions stopped: checks them again, so Settings on that Mac and the
/// "still needs" line on your other devices say what is off now, not what an older check said.
pub(super) async fn recheck_permissions(state: &AppState, problems: &[diagnose::Problem]) {
    if problems
        .iter()
        .any(|problem| problem.code == diagnose::NEEDS_SCREEN_RECORDING)
    {
        let _ = tokio::task::spawn_blocking(permissions::check_now).await;
        broadcast_state_changed(state);
    }
}

/// The problem a failed start answers with: the first that blocks the screen.
pub(super) fn first_blocking(problems: Vec<diagnose::Problem>) -> diagnose::Problem {
    problems
        .into_iter()
        .find(|problem| problem.blocking)
        .unwrap_or_else(|| diagnose::unexplained(""))
}

pub(super) async fn handle_windows(
    state: &AppState,
    caller: &Principal,
    endpoint_path: &str,
    request_id: &str,
    params: &Map<String, Value>,
) -> Result<RoutedResponse, Refusal> {
    require_sharing_strict(state, params)?;
    let switch_id = params
        .get("windowId")
        .or_else(|| params.get("id"))
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    if switch_id.is_some() {
        if let Principal::Device { device_id } = caller {
            if !device_may_use_screen(&state.paths, device_id) {
                return Err(Refusal::forbidden(
                    "remoteScreenApprovalRequired",
                    "Allow this device on the computer before it switches windows.",
                ));
            }
        }
    }
    let response = windows::handle_windows_http(
        state,
        caller,
        endpoint_path.to_string(),
        request_id.to_string(),
        params,
    )
    .await;
    if let Some(wid) = switch_id {
        if response.response.status() == StatusCode::OK {
            helper::set_active_window(wid);
            broadcast_state_changed(state);
        }
    }
    Ok(response)
}

pub(super) async fn handle_displays(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> EndpointResult {
    let checked_epoch = require_sharing_strict(state, params)?;
    if matches!(caller, Principal::Session { .. }) {
        require_agent_access(state)?;
    }
    let switch_id = params.get("id").and_then(Value::as_u64);
    if switch_id.is_some() {
        if helper::is_window_scope_locked() {
            return Err(Refusal::forbidden(
                "remoteScreenScopeLocked",
                "This session is locked to a single window. Request full-display scope to switch displays.",
            ));
        }
        if let Principal::Device { device_id } = caller {
            if !device_may_use_screen(&state.paths, device_id) {
                return Err(Refusal::forbidden(
                    "remoteScreenApprovalRequired",
                    "Allow this device on the computer before it switches displays.",
                ));
            }
        }
    }
    // A phone asks for the list of an open screen, or before opening one: never start the helper
    // for it, which would tell the person here that an agent uses the screen.
    let target = if switch_id.is_none() && matches!(caller, Principal::Device { .. }) {
        match helper::active_target() {
            Some(target) => target,
            None => return Ok(windows::list_displays_once().await),
        }
    } else {
        // Switching displays requires a writable helper (`voxl` rejects `POST /displays` with 403
        // on `--read-only=true`), while listing displays stays read-only.
        ensure_helper_for_agent(state, switch_id.is_none(), Some(checked_epoch)).await?
    };
    if let Some(switch_id) = switch_id {
        let body = json!({ "id": switch_id });
        match helper::request_helper(&target, Method::POST, "/displays", Some(&body)).await {
            Ok((200, _, bytes)) => {
                helper::set_active_display(switch_id);
                broadcast_state_changed(state);
                Ok(serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "ok": true })))
            }
            Ok((_, _, bytes)) => Err(Refusal::new(
                StatusCode::BAD_REQUEST,
                "remoteScreenDisplaySwitchFailed",
                String::from_utf8_lossy(&bytes).into_owned(),
            )),
            Err(e) => Err(Refusal::new(
                StatusCode::BAD_GATEWAY,
                "remoteScreenFailed",
                e,
            )),
        }
    } else {
        match helper::request_helper(&target, Method::GET, "/displays", None).await {
            Ok((200, _, bytes)) => Ok(serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| json!({ "selected": 0, "available": [] }))),
            Ok((_, _, bytes)) => Err(Refusal::new(
                StatusCode::BAD_GATEWAY,
                "remoteScreenFailed",
                String::from_utf8_lossy(&bytes).into_owned(),
            )),
            Err(e) => Err(Refusal::new(
                StatusCode::BAD_GATEWAY,
                "remoteScreenFailed",
                e,
            )),
        }
    }
}

pub(super) async fn handle_screenshot(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> EndpointResult {
    let checked_epoch = require_sharing_strict(state, params)?;
    require_agent_access(state)?;
    require_unlocked(
        state,
        caller,
        "This computer is locked. Unlock it to capture the screen.",
    )
    .await?;
    let target = ensure_helper_for_agent(state, true, Some(checked_epoch)).await?;
    match helper::request_helper(&target, Method::GET, "/screenshot", None).await {
        Ok((200, headers, bytes)) => {
            let seq = headers
                .iter()
                .find(|(k, _)| k == "x-voxl-seq")
                .and_then(|(_, v)| v.parse::<u64>().ok());
            Ok(json!({
                "pngBase64": base64::engine::general_purpose::STANDARD.encode(&bytes),
                "bytes": bytes.len(),
                "seq": seq,
            }))
        }
        Ok((status, _, bytes)) => Err(Refusal::new(
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            "remoteScreenFailed",
            String::from_utf8_lossy(&bytes).into_owned(),
        )),
        Err(e) => Err(Refusal::new(
            StatusCode::BAD_GATEWAY,
            "remoteScreenFailed",
            e,
        )),
    }
}

pub(super) async fn handle_wait(state: &AppState, params: &Map<String, Value>) -> EndpointResult {
    let checked_epoch = require_sharing_strict(state, params)?;
    require_agent_access(state)?;
    let target = ensure_helper_for_agent(state, true, Some(checked_epoch)).await?;
    let mut query_parts: Vec<String> = Vec::new();
    if params.get("change").and_then(Value::as_bool) == Some(true) {
        query_parts.push("change=1".into());
    } else if let Some(idle) = params.get("idle").and_then(Value::as_u64) {
        query_parts.push(format!("idle={idle}"));
    }
    if let Some(since) = params.get("since").and_then(Value::as_u64) {
        query_parts.push(format!("since={since}"));
    }
    if let Some(timeout) = params.get("timeout").and_then(Value::as_u64) {
        query_parts.push(format!("timeout={timeout}"));
    }
    if let Some(region) = params
        .get("region")
        .and_then(Value::as_str)
        .filter(|r| r.bytes().all(|b| b.is_ascii_digit() || b == b','))
    {
        query_parts.push(format!("region={region}"));
    }
    let uri = if query_parts.is_empty() {
        "/wait".to_string()
    } else {
        format!("/wait?{}", query_parts.join("&"))
    };
    match helper::request_helper(&target, Method::GET, &uri, None).await {
        Ok((200, _, bytes)) => {
            Ok(serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "ok": true })))
        }
        Ok((status, _, bytes)) => Err(Refusal::new(
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            "remoteScreenFailed",
            String::from_utf8_lossy(&bytes).into_owned(),
        )),
        Err(e) => Err(Refusal::new(
            StatusCode::BAD_GATEWAY,
            "remoteScreenFailed",
            e,
        )),
    }
}

pub(super) async fn handle_input(
    state: &AppState,
    caller: &Principal,
    mut params: Map<String, Value>,
) -> EndpointResult {
    let checked_epoch = require_sharing_strict(state, &params)?;
    require_agent_access(state)?;
    require_unlocked(
        state,
        caller,
        "This computer is locked. Unlock it before controlling the screen.",
    )
    .await?;
    let target = ensure_helper_for_agent(state, false, Some(checked_epoch)).await?;
    params.remove("sharingEpoch");
    let payload = Value::Object(params);
    match helper::request_helper(&target, Method::POST, "/input", Some(&payload)).await {
        Ok((200, _, bytes)) => {
            Ok(serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "ok": true })))
        }
        Ok((status, _, bytes)) => Err(Refusal::new(
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
            "remoteScreenInputFailed",
            String::from_utf8_lossy(&bytes).into_owned(),
        )),
        Err(e) => Err(Refusal::new(
            StatusCode::BAD_GATEWAY,
            "remoteScreenFailed",
            e,
        )),
    }
}
