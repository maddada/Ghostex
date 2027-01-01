use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use super::{
    agent::{first_blocking, recheck_permissions},
    broadcast_screen, broadcast_state_changed, non_empty_str, require_sharing_strict,
    EndpointReply, Refusal,
};
use crate::{
    constants::GXSERVER_PROTOCOL_VERSION,
    remote_screen::{
        approvals::{self, ApprovalDecision},
        diagnose, gate, helper, permissions,
        proxy::REMOTE_SCREEN_PROXY_PREFIX,
        windows::{self, WindowPinPlan, WindowVerifyOutcome},
    },
    security::Principal,
    server::AppState,
};

/// The smallest `maxPixels` a viewer may ask for (640x360).
const MIN_MAX_PIXELS: u64 = 640 * 360;

struct StartViewerGrant {
    viewer_device_id: Option<String>,
    viewer_name: Option<String>,
    is_device_principal: bool,
    /// `helper::revoke_count` as this caller was allowed.
    revoke_count: u64,
}

enum StartAccessOutcome {
    Granted(StartViewerGrant),
    PendingApproval(Value),
}

async fn resolve_start_viewer_grant(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
    replace_lease_id: Option<&str>,
) -> Result<StartAccessOutcome, Refusal> {
    let viewer_name_param = params
        .get("deviceName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 80)
        .map(str::to_string);

    let mut revoke_count = helper::revoke_count();
    let Principal::Device { device_id } = caller else {
        let (viewer_device_id, default_name) = match caller {
            Principal::Owner { device_id } => (Some(device_id.clone()), "This computer"),
            _ => (None, "Local CLI"),
        };
        return Ok(StartAccessOutcome::Granted(StartViewerGrant {
            viewer_device_id,
            viewer_name: viewer_name_param.or_else(|| Some(default_name.to_string())),
            is_device_principal: false,
            revoke_count,
        }));
    };

    let display_name = viewer_name_param.unwrap_or_else(|| format!("Device {device_id}"));
    // A device admitted with "Allow once" is not saved as approved, so its own live lease lets it
    // restart its session (Save data, another window or display) without asking again.
    let allowed = !gate::remote_screen_ask_once(&state.paths)
        || approvals::is_approved(&state.paths, device_id)
        || replace_lease_id.is_some_and(|id| helper::device_owns_lease(device_id, id));
    if !allowed {
        let wait_for_approval = params
            .get("waitForApproval")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let Some((pending, rx, created)) =
            approvals::request_approval(&state.paths, device_id, &display_name)
        else {
            return Err(Refusal::screen_off());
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
                "sharingEpoch": pending.generation,
            }));
            broadcast_state_changed(state);
        }
        if !wait_for_approval {
            return Ok(StartAccessOutcome::PendingApproval(json!({
                "pendingApproval": true,
                "approvalId": pending.approval_id,
                "deviceId": pending.device_id,
                "deviceName": pending.device_name,
                "expiresAtMs": pending.expires_at_ms,
                "sharingEpoch": pending.generation,
            })));
        }
        let answer = tokio::time::timeout(approvals::APPROVAL_TIMEOUT, rx).await;
        // Sharing may have stopped during the wait, even after an Allow.
        if approvals::check_sharing_strict(&state.paths, Some(pending.generation)).is_err() {
            return Err(Refusal::screen_off());
        }
        match answer {
            Ok(Ok(ApprovalDecision::Always | ApprovalDecision::Once)) => {
                revoke_count = helper::revoke_count();
            }
            Ok(Ok(ApprovalDecision::Decline)) => {
                return Err(Refusal::forbidden(
                    "remoteScreenDeclined",
                    "Screen access was declined on this computer.",
                ));
            }
            Ok(Err(_)) | Err(_) => {
                approvals::remove_pending(&pending.approval_id);
                broadcast_state_changed(state);
                return Err(Refusal::new(
                    StatusCode::REQUEST_TIMEOUT,
                    "remoteScreenApprovalTimeout",
                    "No one approved the screen request in time.",
                ));
            }
        }
    }

    Ok(StartAccessOutcome::Granted(StartViewerGrant {
        viewer_device_id: Some(device_id.clone()),
        viewer_name: Some(display_name),
        is_device_principal: true,
        revoke_count,
    }))
}

pub(super) async fn handle_start(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<EndpointReply, Refusal> {
    let checked_epoch = require_sharing_strict(state, params)?;
    let replace_lease_id = non_empty_str(params, "leaseId").map(str::to_string);
    let window_id = match params.get("windowId") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_u64().and_then(|v| u32::try_from(v).ok()) {
            Some(id) if id > 0 => Some(id),
            _ => return Err(Refusal::bad_request("windowId must be a positive integer.")),
        },
    };
    let lock_window_scope = match params.get("lockWindowScope") {
        None | Some(Value::Null) => window_id.is_some(),
        Some(Value::Bool(flag)) => *flag && window_id.is_some(),
        Some(_) => return Err(Refusal::bad_request("lockWindowScope must be a boolean.")),
    };

    let grant = match resolve_start_viewer_grant(state, caller, params, replace_lease_id.as_deref())
        .await?
    {
        StartAccessOutcome::Granted(grant) => grant,
        StartAccessOutcome::PendingApproval(body) => return Ok(EndpointReply::Accepted(body)),
    };

    let window_plan = window_id.map(|wid| windows::resolve_window_pin_plan(params, Some(wid)));
    // A window already known to be closed needs no helper to say so.
    if let Some(WindowPinPlan::Closed(closed_wid)) = &window_plan {
        return Err(Refusal::new(
            StatusCode::NOT_FOUND,
            "remoteScreenWindowClosed",
            format!("Window {closed_wid} is closed."),
        ));
    }

    // The first start on this computer downloads the screen helper; the window check, the
    // permission check and the start itself all need it.
    if let Err(error) = helper::fetch_helper().await {
        let (status, problem) = match error {
            helper::StartError::Diagnosed(problems) => {
                (StatusCode::SERVICE_UNAVAILABLE, first_blocking(problems))
            }
            _ => (StatusCode::SERVICE_UNAVAILABLE, diagnose::helper_missing()),
        };
        diagnose::record(
            &state.paths,
            grant.viewer_name.as_deref(),
            std::slice::from_ref(&problem),
        );
        return Err(Refusal::from_problem(status, &problem));
    }

    // Enforce the same window identity pin rule as snapshot/windows before launching a live
    // single-window capture (unknown/mismatched/stale targets fail closed as windowClosed).
    if let Some(plan) = window_plan {
        match plan {
            WindowPinPlan::Verify {
                window_id: verified_wid,
                expected_pid,
                expected_bundle_id,
                require_verify: true,
            } => {
                match windows::verify_window(
                    &state.paths,
                    verified_wid,
                    expected_pid,
                    expected_bundle_id.as_deref(),
                )
                .await
                {
                    Ok(WindowVerifyOutcome::Live(_)) => {}
                    Ok(WindowVerifyOutcome::Closed | WindowVerifyOutcome::Mismatch) => {
                        crate::session_needs_you::window::drop_and_clear_closed_window(
                            state,
                            verified_wid,
                        );
                        return Err(Refusal::new(
                            StatusCode::NOT_FOUND,
                            "remoteScreenWindowClosed",
                            format!("Window {verified_wid} is closed."),
                        ));
                    }
                    Ok(WindowVerifyOutcome::Protected) => {
                        crate::session_needs_you::window::drop_and_clear_closed_window(
                            state,
                            verified_wid,
                        );
                        return Err(Refusal::new(
                            StatusCode::FORBIDDEN,
                            "remoteScreenWindowProtected",
                            format!("Window {verified_wid} is protected and cannot be shared."),
                        ));
                    }
                    Err(err) => {
                        let (status, code, msg) = err.into_http_parts();
                        return Err(Refusal::new(status, code, msg));
                    }
                }
            }
            WindowPinPlan::Verify {
                require_verify: false,
                ..
            }
            // Closed was answered above.
            | WindowPinPlan::Closed(_)
            | WindowPinPlan::None => {}
        }
    }

    let options = helper::StartOptions {
        is_device_principal: grant.is_device_principal,
        file_transfers: gate::remote_screen_file_transfer_enabled(&state.paths),
        sound: gate::remote_screen_sound_enabled(&state.paths),
        clipboard_setting: gate::remote_screen_clipboard_setting(&state.paths),
        shares_clipboard: gate::remote_screen_shares_clipboard(&state.paths),
        mic: gate::remote_screen_mic_enabled(&state.paths),
        idle_timeout: gate::remote_screen_idle_timeout(&state.paths),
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
                    && text
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"\\.-_:".contains(&byte))
            }),
        window_id,
        lock_window_scope,
        // At least 640x360, so a bad value can't make the screen unreadable.
        max_pixels: params
            .get("maxPixels")
            .and_then(Value::as_u64)
            .map(|pixels| pixels.max(MIN_MAX_PIXELS)),
        viewer_device_id: grant.viewer_device_id,
        viewer_name: grant.viewer_name,
        replace_lease_id,
        knows_clipboard_switch: params.get("clipboardSwitch").and_then(Value::as_bool)
            == Some(true),
        revoke_count: grant.revoke_count,
    };
    let viewer = options.viewer_name.clone();
    // Probe only after the existing viewer approval gate. Keep the approved ticket through setup,
    // even when macOS cannot start capture yet.
    let grants = if cfg!(target_os = "macos") {
        tokio::task::spawn_blocking(permissions::check_now)
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let (status, problem) =
        match helper::start_viewer(&state.paths, options, grants, checked_epoch).await {
            Ok(info) => {
                diagnose::record(&state.paths, viewer.as_deref(), &info.problems);
                broadcast_screen(state, grants.is_some_and(|p| !p.all_on()));
                let mut body = session_json(&info);
                if let Some(obj) = body.as_object_mut() {
                    obj.insert("sharingEpoch".into(), Value::from(checked_epoch));
                }
                return Ok(EndpointReply::Ok(body));
            }
            Err(helper::StartError::SharingOff) => return Err(Refusal::screen_off()),
            Err(helper::StartError::Revoked) => {
                return Err(Refusal::forbidden(
                    "remoteScreenDeclined",
                    "Sharing was stopped on this computer while the screen was opening.",
                ));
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
    Err(Refusal::from_problem(status, &problem))
}

fn session_json(info: &helper::ViewerSessionJoin) -> Value {
    json!({
        // The viewer page, relative to this gxserver; the ticket in it is the page's only key.
        "path": format!("{REMOTE_SCREEN_PROXY_PREFIX}{}/", info.ticket),
        "leaseId": info.lease_id,
        // Every viewer may control; the field stays for clients that knew it.
        "viewOnly": false,
        "startedAtMs": info.started_at_ms,
        "expiresAtMs": info.expires_at_ms,
        "idleTimeoutSecs": info.idle_timeout_secs,
        "display": info.display,
        "windowId": info.window_id,
        "scope": info.scope,
        "windowScopeLocked": info.window_scope_locked,
        "maxPixels": info.max_pixels,
        "viewerDeviceId": info.viewer_device_id,
        "viewerName": info.viewer_name,
        "viewerCount": info.viewer_count,
        // What works only in part (watch without control); older viewers ignore it.
        "problems": info.problems.iter().map(diagnose::Problem::json).collect::<Vec<_>>(),
    })
}
