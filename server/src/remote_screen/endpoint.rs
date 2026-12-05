//! Remote screen HTTP endpoints:
//! - `/api/remoteScreenStart` (with ask-once per-device consent for remote devices)
//! - `/api/remoteScreenStop`
//! - `/api/remoteScreenStatus`
//! - `/api/remoteScreenApprovals` (owner-only)
//! - `/api/remoteScreenApprove` (owner-only)
//! - `/api/remoteScreenRevoke` (owner-only)
//! - `/api/remoteScreenResetPortalToken` (owner-only, Linux portal consent reset)

use axum::http::StatusCode;
use serde_json::{json, Value};

use super::{
    approvals::{self, ApprovalDecision},
    gate, helper,
    proxy::REMOTE_SCREEN_PROXY_PREFIX,
};
use crate::{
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
];

/// Who may start, stop or read a screen session.
fn may_use_screen(caller: &Principal) -> bool {
    matches!(
        caller,
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
    )
}

/// Only the host computer's own owner app or local CLI may approve/revoke remote screen devices.
fn may_manage_screen(caller: &Principal) -> bool {
    matches!(caller, Principal::Owner { .. } | Principal::LocalAgent)
}

fn broadcast_state_changed(state: &AppState) {
    let enabled = gate::remote_screen_enabled(&state.paths);
    let mut payload = status_json(state, enabled);
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("type".into(), Value::from("remoteScreenStateChanged"));
    }
    state.event_hub.broadcast(payload);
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
    if !may_use_screen(caller) {
        return fail(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Only your own apps and paired phones can open this computer's screen.".to_string(),
        );
    }
    let enabled = gate::remote_screen_enabled(&state.paths);
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return fail(StatusCode::BAD_REQUEST, "badRequest", error.message),
    };
    let result = match endpoint_path.as_str() {
        REMOTE_SCREEN_STATUS_ENDPOINT => status_json(state, enabled),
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
            if !may_manage_screen(caller) {
                return fail(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Only this computer can approve screen requests.".to_string(),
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
            match approvals::resolve_approval(&state.paths, approval_id, decision) {
                Ok(Some(info)) => {
                    broadcast_state_changed(state);
                    json!({
                        "resolved": true,
                        "approvalId": info.approval_id,
                        "deviceId": info.device_id,
                        "deviceName": info.device_name,
                    })
                }
                Ok(None) => {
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
        REMOTE_SCREEN_START_ENDPOINT => {
            if !enabled {
                return fail(
                    StatusCode::FORBIDDEN,
                    "remoteScreenOff",
                    "Remote screen is off on this computer.".to_string(),
                );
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
                        let (pending, rx, created) =
                            approvals::request_approval(device_id, &display_name);
                        if created {
                            state.event_hub.broadcast(json!({
                                "type": "remoteScreenApprovalRequested",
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
                        match tokio::time::timeout(approvals::APPROVAL_TIMEOUT, rx).await {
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
            match helper::start(&state.paths, options).await {
                Ok(info) => {
                    broadcast_state_changed(state);
                    session_json(&info)
                }
                Err(helper::StartError::HelperMissing) => {
                    return fail(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "remoteScreenHelperMissing",
                        "This computer's Ghostex has no screen helper.".to_string(),
                    )
                }
                Err(helper::StartError::Failed(message)) => {
                    return fail(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "remoteScreenFailed",
                        message,
                    )
                }
            }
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
    })
}

fn status_json(state: &AppState, enabled: bool) -> Value {
    let session = helper::current();
    json!({
        "enabled": enabled,
        "helperInstalled": helper::helper_binary().is_some(),
        "running": session.is_some(),
        "viewOnly": session.as_ref().map(|info| info.view_only),
        "startedAtMs": session.as_ref().map(|info| info.started_at_ms),
        "viewerDeviceId": session.as_ref().and_then(|info| info.viewer_device_id.clone()),
        "viewerName": session.as_ref().and_then(|info| info.viewer_name.clone()),
        "platform": gate::platform_label(),
        "portalTokenSaved": gate::portal_token_saved(&state.paths),
        "askOnce": gate::remote_screen_ask_once(&state.paths),
        "fileTransferEnabled": gate::remote_screen_file_transfer_enabled(&state.paths),
        "agentAccessEnabled": gate::remote_screen_agent_access_enabled(&state.paths),
        "approvedDevices": approvals::list_approved(&state.paths),
        "pendingApprovals": approvals::list_pending(),
    })
}
