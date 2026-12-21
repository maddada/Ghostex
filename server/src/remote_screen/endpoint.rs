//! Remote screen HTTP endpoints:
//! - `/api/remoteScreenStart` (with ask-once per-device consent for remote devices)
//! - `/api/remoteScreenStop`
//! - `/api/remoteScreenStatus` (includes `locked`, platform, approvals, and option flags)
//! - `/api/remoteScreenApprovals`, `/api/remoteScreenApprove`, `/api/remoteScreenRevoke` (owner-only)
//! - `/api/remoteScreenResetPortalToken` (owner-only, Linux portal consent reset)
//! - `/api/remoteScreenDisplays` (list or switch displays)
//! - `/api/remoteScreenScreenshot`, `/api/remoteScreenWait`, `/api/remoteScreenInput` (opt-in agent access)

use axum::http::{Method, StatusCode};
use base64::Engine as _;
use serde_json::{json, Value};

use super::{
    approvals::{self, ApprovalDecision, ApprovalResolution},
    diagnose, gate, helper, lock, permissions,
    proxy::REMOTE_SCREEN_PROXY_PREFIX,
};
use crate::{
    constants::GXSERVER_PROTOCOL_VERSION,
    domain::params::read_domain_rpc_params,
    protocol::{rpc_error, rpc_success},
    security::Principal,
    server::{routed_json, AppState, RoutedResponse},
};

pub(crate) const REMOTE_SCREEN_START_ENDPOINT: &str = "/api/remoteScreenStart";
pub(crate) const REMOTE_SCREEN_STOP_ENDPOINT: &str = "/api/remoteScreenStop";
pub(crate) const REMOTE_SCREEN_STATUS_ENDPOINT: &str = "/api/remoteScreenStatus";
pub(crate) const REMOTE_SCREEN_APPROVALS_ENDPOINT: &str = "/api/remoteScreenApprovals";
pub(crate) const REMOTE_SCREEN_APPROVE_ENDPOINT: &str = "/api/remoteScreenApprove";
pub(crate) const REMOTE_SCREEN_REVOKE_ENDPOINT: &str = "/api/remoteScreenRevoke";
pub(crate) const REMOTE_SCREEN_RESET_PORTAL_TOKEN_ENDPOINT: &str =
    "/api/remoteScreenResetPortalToken";
/// Opens or checks the floating permission guide on this Mac (its own Settings asks).
pub(crate) const REMOTE_SCREEN_ASK_PERMISSIONS_ENDPOINT: &str = "/api/remoteScreenAskPermissions";
pub(crate) const REMOTE_SCREEN_DISPLAYS_ENDPOINT: &str = "/api/remoteScreenDisplays";
pub(crate) const REMOTE_SCREEN_SCREENSHOT_ENDPOINT: &str = "/api/remoteScreenScreenshot";
pub(crate) const REMOTE_SCREEN_WAIT_ENDPOINT: &str = "/api/remoteScreenWait";
pub(crate) const REMOTE_SCREEN_INPUT_ENDPOINT: &str = "/api/remoteScreenInput";

/// The smallest `maxPixels` a viewer may ask for (640x360).
const MIN_MAX_PIXELS: u64 = 640 * 360;

pub(crate) const REMOTE_SCREEN_ENDPOINTS: &[&str] = &[
    REMOTE_SCREEN_START_ENDPOINT,
    REMOTE_SCREEN_STOP_ENDPOINT,
    REMOTE_SCREEN_STATUS_ENDPOINT,
    REMOTE_SCREEN_APPROVALS_ENDPOINT,
    REMOTE_SCREEN_APPROVE_ENDPOINT,
    REMOTE_SCREEN_REVOKE_ENDPOINT,
    REMOTE_SCREEN_RESET_PORTAL_TOKEN_ENDPOINT,
    REMOTE_SCREEN_ASK_PERMISSIONS_ENDPOINT,
    REMOTE_SCREEN_DISPLAYS_ENDPOINT,
    REMOTE_SCREEN_SCREENSHOT_ENDPOINT,
    REMOTE_SCREEN_WAIT_ENDPOINT,
    REMOTE_SCREEN_INPUT_ENDPOINT,
];

/// Who may start, stop or read a screen session.
fn may_use_screen(caller: &Principal) -> bool {
    matches!(
        caller,
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
    )
}

/// Who may invoke gated agent screen tools (`screenshot`, `wait`, `input`, `displays`) when
/// `remoteScreenAgentAccess` is switched on.
fn may_use_agent_screen(caller: &Principal) -> bool {
    matches!(
        caller,
        Principal::Owner { .. }
            | Principal::Device { .. }
            | Principal::LocalAgent
            | Principal::Session { .. }
    )
}

/// Only the host computer's own owner app or local CLI may list or revoke remote screen devices.
fn may_manage_screen(caller: &Principal) -> bool {
    matches!(caller, Principal::Owner { .. } | Principal::LocalAgent)
}

/// Who may answer "Allow screen control?": the Ghostex app's owner session on this computer only.
///
/// CDXC:RemoteScreen 2026-12-06 WHY: the token file is readable by every agent running as the
/// user (`Principal::LocalAgent`), so with it any agent could answer Always allow for a device that
/// asked; and a paired phone (`Principal::Device`) is the kind of caller that asks, so it could
/// approve its own request. Unlike the door's `keeps_door` (server/src/security/policy.rs), the
/// token file never answers here, even before this computer has an owner device: the desktop
/// sends this call with its owner session (`is_door_call` in
/// apps/desktop/src/app/owner_security/mod.rs). Phones never call this endpoint.
fn may_answer_screen_request(caller: &Principal) -> bool {
    matches!(caller, Principal::Owner { .. })
}

/// `remoteScreenStateChanged`: the whole status, with the frame header every client checks.
pub(super) fn broadcast_state_changed(state: &AppState) {
    broadcast_screen(state, false);
}

pub(super) fn broadcast_screen(state: &AppState, guide: bool) {
    let mut payload = status_json(state);
    if guide {
        payload["openPermissionGuide"] = Value::Bool(true);
    }
    super::watch::LAST_RUNNING.store(
        payload.get("running").and_then(Value::as_bool) == Some(true),
        std::sync::atomic::Ordering::Relaxed,
    );
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("type".into(), Value::from("remoteScreenStateChanged"));
        obj.insert(
            "protocolVersion".into(),
            Value::from(GXSERVER_PROTOCOL_VERSION),
        );
        obj.insert(
            "serverId".into(),
            Value::from(state.metadata.server_id.clone()),
        );
    }
    state.event_hub.broadcast(payload);
}

async fn ensure_helper_for_agent(
    state: &AppState,
    viewer_name: String,
) -> Result<helper::HelperTarget, (StatusCode, &'static str, String)> {
    if let Some(target) = helper::active_target() {
        return Ok(target);
    }
    if cfg!(target_os = "macos") && helper::current().is_some() {
        // A display-list request from the phone must not replace its waiting ticket.
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            diagnose::NEEDS_SCREEN_RECORDING,
            "Waiting for screen access on the Mac.".into(),
        ));
    }
    let options = helper::StartOptions {
        view_only: false,
        file_transfers: gate::remote_screen_file_transfer_enabled(&state.paths),
        sound: gate::remote_screen_sound_enabled(&state.paths),
        display: None,
        max_pixels: None,
        viewer_device_id: None,
        viewer_name: Some(viewer_name),
    };
    match helper::start(&state.paths, options).await {
        Ok(_) => {
            broadcast_state_changed(state);
            helper::active_target().ok_or((
                StatusCode::INTERNAL_SERVER_ERROR,
                "remoteScreenFailed",
                "Screen helper started but is no longer reachable.".to_string(),
            ))
        }
        Err(helper::StartError::HelperMissing) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "remoteScreenHelperMissing",
            "This computer's Ghostex has no screen helper.".to_string(),
        )),
        Err(helper::StartError::Failed(message)) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "remoteScreenFailed",
            message,
        )),
        Err(helper::StartError::Diagnosed(problems)) => {
            diagnose::record(&state.paths, Some("Agent"), &problems);
            recheck_permissions(state, &problems).await;
            let problem = first_blocking(problems);
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                problem.code,
                problem.message(),
            ))
        }
    }
}

/// A start that a Mac's permissions stopped: checks them again, so Settings on that Mac and the
/// "still needs" line on your other devices say what is off now, not what an older check said.
async fn recheck_permissions(state: &AppState, problems: &[diagnose::Problem]) {
    if problems
        .iter()
        .any(|problem| problem.code == diagnose::NEEDS_SCREEN_RECORDING)
    {
        let _ = tokio::task::spawn_blocking(permissions::check_now).await;
        broadcast_state_changed(state);
    }
}

/// The problem a failed start answers with: the first that blocks the screen.
fn first_blocking(problems: Vec<diagnose::Problem>) -> diagnose::Problem {
    problems
        .into_iter()
        .find(|problem| problem.blocking)
        .unwrap_or_else(|| diagnose::unexplained(""))
}

/// An error answer for a start that failed, with the problem's `title`, `steps` and `fixSteps`
/// beside the usual `error` and `message`.
fn problem_response(
    endpoint_path: String,
    request_id: String,
    status: StatusCode,
    problem: &diagnose::Problem,
) -> RoutedResponse {
    let mut body =
        serde_json::to_value(rpc_error(problem.code, problem.message(), Some(request_id)))
            .unwrap_or_else(|_| json!({}));
    if let (Some(object), Value::Object(extra)) = (body.as_object_mut(), problem.json()) {
        for (key, value) in extra {
            if key != "code" {
                object.insert(key, value);
            }
        }
    }
    routed_json(Some(endpoint_path), status, body)
}

pub(crate) async fn handle_remote_screen_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let fail = |status, code: &str, message: String| {
        routed_json(
            Some(endpoint_path.clone()),
            status,
            rpc_error(code, message, Some(request_id.clone())),
        )
    };
    let screen_off = || {
        fail(
            StatusCode::FORBIDDEN,
            "remoteScreenOff",
            "Remote screen is off on this computer.".to_string(),
        )
    };
    let is_agent_route = matches!(
        endpoint_path.as_str(),
        REMOTE_SCREEN_DISPLAYS_ENDPOINT
            | REMOTE_SCREEN_SCREENSHOT_ENDPOINT
            | REMOTE_SCREEN_WAIT_ENDPOINT
            | REMOTE_SCREEN_INPUT_ENDPOINT
    );
    if is_agent_route {
        if !may_use_agent_screen(caller) {
            return fail(
                StatusCode::FORBIDDEN,
                "forbidden",
                "This caller cannot access the computer's screen.".to_string(),
            );
        }
    } else if !may_use_screen(caller) {
        return fail(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Only your own apps and paired phones can open this computer's screen.".to_string(),
        );
    }
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return fail(StatusCode::BAD_REQUEST, "badRequest", error.message),
    };
    let result = match endpoint_path.as_str() {
        REMOTE_SCREEN_STATUS_ENDPOINT => {
            let _ = tokio::task::spawn_blocking(permissions::current).await;
            status_json(state)
        }
        REMOTE_SCREEN_ASK_PERMISSIONS_ENDPOINT => {
            if !may_manage_screen(caller) {
                return fail(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Only this computer can ask for its own permissions.".to_string(),
                );
            }
            if params.get("probeGuide").and_then(Value::as_bool) == Some(true) {
                let previous = permissions::cached();
                let result = tokio::task::spawn_blocking(permissions::guide_probe)
                    .await
                    .unwrap_or_default();
                if previous != permissions::cached() {
                    broadcast_state_changed(state);
                }
                return routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                );
            }
            let now = tokio::task::spawn_blocking(permissions::check_now)
                .await
                .ok()
                .flatten();
            broadcast_screen(state, now.is_some_and(|p| !p.all_on()));
            status_json(state)
        }
        REMOTE_SCREEN_STOP_ENDPOINT => {
            let stopped = helper::stop();
            if stopped {
                broadcast_state_changed(state);
            }
            json!({ "stopped": stopped })
        }
        REMOTE_SCREEN_APPROVALS_ENDPOINT => {
            if !may_manage_screen(caller) {
                return fail(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Only this computer can manage screen approvals.".to_string(),
                );
            }
            approvals::snapshot_json(&state.paths)
        }
        REMOTE_SCREEN_APPROVE_ENDPOINT => {
            if !may_answer_screen_request(caller) {
                return fail(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Only the Ghostex app on this computer can answer screen requests.".to_string(),
                );
            }
            let Some(approval_id) = params
                .get("approvalId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return fail(
                    StatusCode::BAD_REQUEST,
                    "badRequest",
                    "Missing approvalId.".to_string(),
                );
            };
            let Some(decision) = params
                .get("decision")
                .and_then(Value::as_str)
                .and_then(ApprovalDecision::parse)
            else {
                return fail(
                    StatusCode::BAD_REQUEST,
                    "badRequest",
                    "Decision must be once, always, or decline.".to_string(),
                );
            };
            let expected_epoch =
                match super::state_machine::parse_expected_epoch(params.get("sharingEpoch")) {
                    Ok(epoch) => epoch,
                    Err(message) => {
                        return fail(StatusCode::BAD_REQUEST, "badRequest", message.to_string());
                    }
                };
            match approvals::resolve_approval(&state.paths, approval_id, decision, expected_epoch) {
                Ok(ApprovalResolution::SharingOff) => {
                    broadcast_state_changed(state);
                    return screen_off();
                }
                Ok(ApprovalResolution::Answered(info)) => {
                    broadcast_state_changed(state);
                    json!({
                        "resolved": true,
                        "approvalId": info.approval_id,
                        "deviceId": info.device_id,
                        "deviceName": info.device_name,
                    })
                }
                Ok(ApprovalResolution::NotFound) => {
                    return fail(
                        StatusCode::NOT_FOUND,
                        "notFound",
                        "That screen request has expired or was already handled.".to_string(),
                    )
                }
                Err(message) => return fail(StatusCode::INTERNAL_SERVER_ERROR, "failed", message),
            }
        }
        REMOTE_SCREEN_REVOKE_ENDPOINT => {
            if !may_manage_screen(caller) {
                return fail(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Only this computer can revoke approved screen devices.".to_string(),
                );
            }
            let Some(device_id) = params
                .get("deviceId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return fail(
                    StatusCode::BAD_REQUEST,
                    "badRequest",
                    "Missing deviceId.".to_string(),
                );
            };
            match approvals::revoke_device(&state.paths, device_id) {
                Ok(removed) => {
                    if helper::current()
                        .as_ref()
                        .and_then(|s| s.viewer_device_id.as_deref())
                        == Some(device_id)
                    {
                        helper::stop();
                    }
                    broadcast_state_changed(state);
                    json!({ "removed": removed, "deviceId": device_id })
                }
                Err(message) => return fail(StatusCode::INTERNAL_SERVER_ERROR, "failed", message),
            }
        }
        REMOTE_SCREEN_RESET_PORTAL_TOKEN_ENDPOINT => {
            if !may_manage_screen(caller) {
                return fail(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Only this computer can reset saved screen permissions.".to_string(),
                );
            }
            let cleared = gate::reset_portal_token(&state.paths);
            broadcast_state_changed(state);
            json!({ "cleared": cleared })
        }
        REMOTE_SCREEN_DISPLAYS_ENDPOINT => {
            if !gate::remote_screen_enabled(&state.paths) {
                return screen_off();
            }
            if matches!(caller, Principal::Session { .. })
                && !gate::remote_screen_agent_access_enabled(&state.paths)
            {
                return fail(
                    StatusCode::FORBIDDEN,
                    "remoteScreenAgentAccessOff",
                    "Agent access to the screen is off on this computer.".to_string(),
                );
            }
            let target = match ensure_helper_for_agent(state, "Agent".to_string()).await {
                Ok(t) => t,
                Err((status, code, msg)) => return fail(status, code, msg),
            };
            if let Some(switch_id) = params.get("id").and_then(Value::as_u64) {
                let body = json!({ "id": switch_id });
                match helper::request_helper(&target, Method::POST, "/displays", Some(&body)).await
                {
                    Ok((200, _, bytes)) => {
                        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "ok": true }))
                    }
                    Ok((_, _, bytes)) => {
                        return fail(
                            StatusCode::BAD_REQUEST,
                            "remoteScreenDisplaySwitchFailed",
                            String::from_utf8_lossy(&bytes).into_owned(),
                        )
                    }
                    Err(e) => return fail(StatusCode::BAD_GATEWAY, "remoteScreenFailed", e),
                }
            } else {
                match helper::request_helper(&target, Method::GET, "/displays", None).await {
                    Ok((200, _, bytes)) => serde_json::from_slice(&bytes)
                        .unwrap_or_else(|_| json!({ "selected": 0, "available": [] })),
                    Ok((_, _, bytes)) => {
                        return fail(
                            StatusCode::BAD_GATEWAY,
                            "remoteScreenFailed",
                            String::from_utf8_lossy(&bytes).into_owned(),
                        )
                    }
                    Err(e) => return fail(StatusCode::BAD_GATEWAY, "remoteScreenFailed", e),
                }
            }
        }
        REMOTE_SCREEN_SCREENSHOT_ENDPOINT => {
            if !gate::remote_screen_agent_access_enabled(&state.paths) {
                return fail(
                    StatusCode::FORBIDDEN,
                    "remoteScreenAgentAccessOff",
                    "Agent access to the screen is off on this computer.".to_string(),
                );
            }
            if lock::is_screen_locked() {
                return fail(
                    StatusCode::LOCKED,
                    "remoteScreenLocked",
                    "This computer is locked. Unlock it to capture the screen.".to_string(),
                );
            }
            let target = match ensure_helper_for_agent(state, "Agent".to_string()).await {
                Ok(t) => t,
                Err((status, code, msg)) => return fail(status, code, msg),
            };
            match helper::request_helper(&target, Method::GET, "/screenshot", None).await {
                Ok((200, headers, bytes)) => {
                    let seq = headers
                        .iter()
                        .find(|(k, _)| k == "x-voxl-seq")
                        .and_then(|(_, v)| v.parse::<u64>().ok());
                    json!({
                        "pngBase64": base64::engine::general_purpose::STANDARD.encode(&bytes),
                        "bytes": bytes.len(),
                        "seq": seq,
                    })
                }
                Ok((status, _, bytes)) => {
                    return fail(
                        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
                        "remoteScreenFailed",
                        String::from_utf8_lossy(&bytes).into_owned(),
                    )
                }
                Err(e) => return fail(StatusCode::BAD_GATEWAY, "remoteScreenFailed", e),
            }
        }
        REMOTE_SCREEN_WAIT_ENDPOINT => {
            if !gate::remote_screen_agent_access_enabled(&state.paths) {
                return fail(
                    StatusCode::FORBIDDEN,
                    "remoteScreenAgentAccessOff",
                    "Agent access to the screen is off on this computer.".to_string(),
                );
            }
            let target = match ensure_helper_for_agent(state, "Agent".to_string()).await {
                Ok(t) => t,
                Err((status, code, msg)) => return fail(status, code, msg),
            };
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
                    serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "ok": true }))
                }
                Ok((status, _, bytes)) => {
                    return fail(
                        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
                        "remoteScreenFailed",
                        String::from_utf8_lossy(&bytes).into_owned(),
                    )
                }
                Err(e) => return fail(StatusCode::BAD_GATEWAY, "remoteScreenFailed", e),
            }
        }
        REMOTE_SCREEN_INPUT_ENDPOINT => {
            if !gate::remote_screen_agent_access_enabled(&state.paths) {
                return fail(
                    StatusCode::FORBIDDEN,
                    "remoteScreenAgentAccessOff",
                    "Agent access to the screen is off on this computer.".to_string(),
                );
            }
            if lock::is_screen_locked() {
                return fail(
                    StatusCode::LOCKED,
                    "remoteScreenLocked",
                    "This computer is locked. Unlock it before controlling the screen.".to_string(),
                );
            }
            let target = match ensure_helper_for_agent(state, "Agent".to_string()).await {
                Ok(t) => t,
                Err((status, code, msg)) => return fail(status, code, msg),
            };
            let payload = Value::Object(params);
            match helper::request_helper(&target, Method::POST, "/input", Some(&payload)).await {
                Ok((200, _, bytes)) => {
                    serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "ok": true }))
                }
                Ok((status, _, bytes)) => {
                    return fail(
                        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
                        "remoteScreenInputFailed",
                        String::from_utf8_lossy(&bytes).into_owned(),
                    )
                }
                Err(e) => return fail(StatusCode::BAD_GATEWAY, "remoteScreenFailed", e),
            }
        }
        REMOTE_SCREEN_START_ENDPOINT => {
            if !gate::remote_screen_enabled(&state.paths) {
                return screen_off();
            }

            let viewer_name_param = params
                .get("deviceName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 80)
                .map(str::to_string);

            let (viewer_device_id, viewer_name) = match caller {
                Principal::Device { device_id } => {
                    let display_name = viewer_name_param
                        .clone()
                        .unwrap_or_else(|| format!("Device {device_id}"));
                    if gate::remote_screen_ask_once(&state.paths)
                        && !approvals::is_approved(&state.paths, device_id)
                    {
                        let wait_for_approval = params
                            .get("waitForApproval")
                            .and_then(Value::as_bool)
                            .unwrap_or(true);
                        let Some((pending, rx, created)) =
                            approvals::request_approval(&state.paths, device_id, &display_name)
                        else {
                            return screen_off();
                        };
                        if created {
                            state.event_hub.broadcast(json!({
                                "type": "remoteScreenApprovalRequested",
                                "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                                "serverId": state.metadata.server_id.clone(),
                                "approvalId": pending.approval_id,
                                "deviceId": pending.device_id,
                                "deviceName": pending.device_name,
                                "requestedAtMs": pending.requested_at_ms,
                                "expiresAtMs": pending.expires_at_ms,
                            }));
                            broadcast_state_changed(state);
                        }
                        if !wait_for_approval {
                            return routed_json(
                                Some(endpoint_path),
                                StatusCode::ACCEPTED,
                                rpc_success(
                                    request_id,
                                    json!({
                                        "pendingApproval": true,
                                        "approvalId": pending.approval_id,
                                        "deviceId": pending.device_id,
                                        "deviceName": pending.device_name,
                                        "expiresAtMs": pending.expires_at_ms,
                                    }),
                                ),
                            );
                        }
                        let answer = tokio::time::timeout(approvals::APPROVAL_TIMEOUT, rx).await;
                        // Sharing may have stopped during the wait, even after an Allow.
                        if !gate::remote_screen_enabled(&state.paths)
                            || approvals::generation(&state.paths) != pending.generation
                        {
                            return screen_off();
                        }
                        match answer {
                            Ok(Ok(ApprovalDecision::Always | ApprovalDecision::Once)) => {}
                            Ok(Ok(ApprovalDecision::Decline)) => {
                                return fail(
                                    StatusCode::FORBIDDEN,
                                    "remoteScreenDeclined",
                                    "Screen access was declined on this computer.".to_string(),
                                );
                            }
                            Ok(Err(_)) | Err(_) => {
                                approvals::remove_pending(&pending.approval_id);
                                broadcast_state_changed(state);
                                return fail(
                                    StatusCode::REQUEST_TIMEOUT,
                                    "remoteScreenApprovalTimeout",
                                    "No one approved the screen request in time.".to_string(),
                                );
                            }
                        }
                    }
                    (Some(device_id.clone()), Some(display_name))
                }
                Principal::Owner { device_id } => (
                    Some(device_id.clone()),
                    viewer_name_param.or_else(|| Some("This computer".to_string())),
                ),
                _ => (
                    None,
                    viewer_name_param.or_else(|| Some("Local CLI".to_string())),
                ),
            };

            let options = helper::StartOptions {
                view_only: params
                    .get("viewOnly")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                file_transfers: gate::remote_screen_file_transfer_enabled(&state.paths),
                sound: gate::remote_screen_sound_enabled(&state.paths),
                display: params
                    .get("display")
                    .and_then(|value| match value {
                        Value::String(text) => Some(text.trim().to_string()),
                        Value::Number(number) => Some(number.to_string()),
                        _ => None,
                    })
                    .filter(|text| {
                        !text.is_empty()
                            && text.len() <= 64
                            && text.bytes().all(|byte| {
                                byte.is_ascii_alphanumeric() || b"\\.-_:".contains(&byte)
                            })
                    }),
                // At least 640x360, so a bad value can't make the screen unreadable.
                max_pixels: params
                    .get("maxPixels")
                    .and_then(Value::as_u64)
                    .map(|pixels| pixels.max(MIN_MAX_PIXELS)),
                viewer_device_id,
                viewer_name,
            };
            let viewer = options.viewer_name.clone();
            // Probe only after the existing viewer approval gate. Keep the approved ticket
            // through setup, even when macOS cannot start capture yet.
            let grants = if cfg!(target_os = "macos") {
                tokio::task::spawn_blocking(permissions::check_now)
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            };
            let (status, problem) = match helper::start_viewer(&state.paths, options, grants).await
            {
                Ok(info) => {
                    diagnose::record(&state.paths, viewer.as_deref(), &info.problems);
                    broadcast_screen(state, grants.is_some_and(|p| !p.all_on()));
                    return routed_json(
                        Some(endpoint_path),
                        StatusCode::OK,
                        rpc_success(request_id, session_json(&info)),
                    );
                }
                Err(helper::StartError::HelperMissing) => {
                    (StatusCode::SERVICE_UNAVAILABLE, diagnose::helper_missing())
                }
                Err(helper::StartError::Failed(message)) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    diagnose::unexplained(&message),
                ),
                Err(helper::StartError::Diagnosed(problems)) => {
                    recheck_permissions(state, &problems).await;
                    (StatusCode::SERVICE_UNAVAILABLE, first_blocking(problems))
                }
            };
            diagnose::record(
                &state.paths,
                viewer.as_deref(),
                std::slice::from_ref(&problem),
            );
            return problem_response(endpoint_path, request_id, status, &problem);
        }
        _ => {
            return fail(
                StatusCode::NOT_FOUND,
                "notFound",
                "Unknown remote screen call.".to_string(),
            )
        }
    };
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}

fn session_json(info: &helper::ScreenSessionInfo) -> Value {
    json!({
        // The viewer page, relative to this gxserver; the ticket in it is the page's only key.
        "path": format!("{REMOTE_SCREEN_PROXY_PREFIX}{}/", info.ticket),
        "viewOnly": info.view_only,
        "startedAtMs": info.started_at_ms,
        "display": info.display,
        "maxPixels": info.max_pixels,
        "viewerDeviceId": info.viewer_device_id,
        "viewerName": info.viewer_name,
        // What works only in part (watch without control); older viewers ignore it.
        "problems": info.problems.iter().map(diagnose::Problem::json).collect::<Vec<_>>(),
    })
}

pub(super) fn status_json(state: &AppState) -> Value {
    let session = helper::current();
    let snap = approvals::status_snapshot(&state.paths);
    let cached_permissions = permissions::cached();
    json!({
        "enabled": snap.enabled,
        "sharingEpoch": snap.sharing_epoch,
        "helperInstalled": helper::helper_binary().is_some(),
        "running": session.is_some(),
        "locked": lock::is_screen_locked(),
        "viewOnly": session.as_ref().map(|info| info.view_only),
        "startedAtMs": session.as_ref().map(|info| info.started_at_ms),
        "viewerDeviceId": session.as_ref().and_then(|info| info.viewer_device_id.clone()),
        "viewerName": session.as_ref().and_then(|info| info.viewer_name.clone()),
        // What works only in part on the running stream now (watch.rs takes a problem off once it
        // is fixed); a viewer that opened it with one drops it when it leaves this list.
        "problems": session.as_ref().map(|info| {
            info.problems.iter().map(diagnose::Problem::json).collect::<Vec<_>>()
        }),
        "platform": gate::platform_label(),
        // macOS only: whether GhostexScreen may record the screen and use Accessibility.
        "permissions": cached_permissions,
        "portalTokenSaved": gate::portal_token_saved(&state.paths),
        "askOnce": gate::remote_screen_ask_once(&state.paths),
        "fileTransferEnabled": gate::remote_screen_file_transfer_enabled(&state.paths),
        // Viewers may hear this computer, and one of them has its sound on now.
        "soundEnabled": gate::remote_screen_sound_enabled(&state.paths),
        // `sharp`, `balanced` or `smooth` (gate.rs `Quality`); the viewer's top bar shows it.
        "quality": gate::remote_screen_quality(&state.paths).as_str(),
        "listening": session
            .as_ref()
            .is_some_and(|info| super::watch::listening(&info.ticket)),
        "agentAccessEnabled": gate::remote_screen_agent_access_enabled(&state.paths),
        "approvedDevices": approvals::list_approved(&state.paths),
        "pendingApprovals": snap.pending,
    })
}
