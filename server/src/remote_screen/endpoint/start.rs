use axum::http::StatusCode;
use ghostex_gx_protocol::remote_screen::RemoteScreenAccessLevel;
use serde_json::{json, Map, Value};

use super::{
    agent::{first_blocking, recheck_permissions},
    broadcast_screen, broadcast_state_changed, non_empty_str, parse_optional_access_level,
    require_sharing_strict, EndpointReply, Refusal,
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

/// Resolves whether a `/api/remoteScreenStart` call should take exclusive control from an existing
/// viewer when the caller's grant allows control. Legacy 13.10.0 clients omit both `accessLevel`
/// and `takeControl`; let them take control so they keep pre-lease behavior.
pub(super) fn resolve_take_control(
    params: &Map<String, Value>,
    explicit_access: Option<RemoteScreenAccessLevel>,
) -> bool {
    if let Some(explicit) = params.get("takeControl").and_then(Value::as_bool) {
        return explicit;
    }
    if explicit_access.is_some() {
        return false;
    }
    true
}

/// Parses optional `accessLevel` and/or legacy `viewOnly` parameters on `/api/remoteScreenStart`.
pub(super) fn parse_requested_access(
    params: &Map<String, Value>,
) -> Result<Option<RemoteScreenAccessLevel>, String> {
    let explicit_level = parse_optional_access_level(params).map_err(Refusal::message_text)?;
    let explicit_view_only = match params.get("viewOnly") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(flag)) => Some(*flag),
        Some(_) => return Err("viewOnly must be a boolean.".to_string()),
    };
    if explicit_level == Some(RemoteScreenAccessLevel::Control) && explicit_view_only == Some(true)
    {
        return Err("accessLevel 'control' cannot be combined with viewOnly: true.".to_string());
    }
    Ok(explicit_level.or_else(|| {
        explicit_view_only.map(|v| {
            if v {
                RemoteScreenAccessLevel::View
            } else {
                RemoteScreenAccessLevel::Control
            }
        })
    }))
}

struct StartViewerGrant {
    viewer_device_id: Option<String>,
    viewer_name: Option<String>,
    is_device_principal: bool,
    granted_access_level: RemoteScreenAccessLevel,
    want_control: bool,
}

enum StartAccessOutcome {
    Granted(StartViewerGrant),
    PendingApproval(Value),
}

async fn resolve_start_viewer_grant(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
    explicit_access: Option<RemoteScreenAccessLevel>,
    replace_lease_id: Option<&str>,
) -> Result<StartAccessOutcome, Refusal> {
    let viewer_name_param = params
        .get("deviceName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 80)
        .map(str::to_string);

    let Principal::Device { device_id } = caller else {
        let want_control = !matches!(explicit_access, Some(RemoteScreenAccessLevel::View));
        let (viewer_device_id, default_name) = match caller {
            Principal::Owner { device_id } => (Some(device_id.clone()), "This computer"),
            _ => (None, "Local CLI"),
        };
        return Ok(StartAccessOutcome::Granted(StartViewerGrant {
            viewer_device_id,
            viewer_name: viewer_name_param.or_else(|| Some(default_name.to_string())),
            is_device_principal: false,
            granted_access_level: RemoteScreenAccessLevel::Control,
            want_control,
        }));
    };

    let display_name = viewer_name_param.unwrap_or_else(|| format!("Device {device_id}"));
    let stored_level =
        approvals::approved_device(&state.paths, device_id).map(|dev| dev.access_level);
    let live_lease_level =
        replace_lease_id.and_then(|id| helper::live_lease_granted_access(device_id, id));
    // A device admitted with "Allow once" is not persisted in `approved_devices`, so its active
    // lease (`leaseId` owned by this `device_id`) authorizes in-session restarts (Save data /
    // window switch / display switch) without re-prompting the computer or widening what was allowed.
    let existing_grant = stored_level.or(live_lease_level);
    let (granted, want) = if existing_grant.is_some_and(RemoteScreenAccessLevel::allows_control) {
        let want = !matches!(explicit_access, Some(RemoteScreenAccessLevel::View));
        (RemoteScreenAccessLevel::Control, want)
    } else if existing_grant.is_some()
        && !(explicit_access == Some(RemoteScreenAccessLevel::Control)
            && params.get("takeControl").and_then(Value::as_bool) != Some(false))
    {
        // Honor the existing view-only grant (persisted or live Allow-once lease) without
        // prompting. Only an explicit control-upgrade ask prompts the host owner.
        (RemoteScreenAccessLevel::View, false)
    } else if existing_grant.is_some() || gate::remote_screen_ask_once(&state.paths) {
        let requested = explicit_access.unwrap_or(RemoteScreenAccessLevel::Control);
        let wait_for_approval = params
            .get("waitForApproval")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let Some((pending, rx, created_or_upgraded)) =
            approvals::request_approval(&state.paths, device_id, &display_name, requested)
        else {
            return Err(Refusal::screen_off());
        };
        if created_or_upgraded {
            state.event_hub.broadcast(json!({
                "type": "remoteScreenApprovalRequested",
                "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                "serverId": state.metadata.server_id.clone(),
                "approvalId": pending.approval_id,
                "deviceId": pending.device_id,
                "deviceName": pending.device_name,
                "requestedAtMs": pending.requested_at_ms,
                "expiresAtMs": pending.expires_at_ms,
                "requestedAccessLevel": pending.requested_access_level.as_str(),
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
                "requestedAccessLevel": pending.requested_access_level.as_str(),
                "sharingEpoch": pending.generation,
            })));
        }
        let answer = tokio::time::timeout(approvals::APPROVAL_TIMEOUT, rx).await;
        // Sharing may have stopped during the wait, even after an Allow.
        if approvals::check_sharing_strict(&state.paths, Some(pending.generation)).is_err() {
            return Err(Refusal::screen_off());
        }
        match answer {
            Ok(Ok(outcome))
                if matches!(
                    outcome.decision,
                    ApprovalDecision::Always | ApprovalDecision::Once
                ) =>
            {
                let granted = outcome.access_level;
                let want = granted.allows_control()
                    && !matches!(explicit_access, Some(RemoteScreenAccessLevel::View));
                (granted, want)
            }
            Ok(Ok(_)) => {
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
    } else {
        let granted = explicit_access.unwrap_or(RemoteScreenAccessLevel::Control);
        (granted, granted.allows_control())
    };

    Ok(StartAccessOutcome::Granted(StartViewerGrant {
        viewer_device_id: Some(device_id.clone()),
        viewer_name: Some(display_name),
        is_device_principal: true,
        granted_access_level: granted,
        want_control: want,
    }))
}

pub(super) async fn handle_start(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<EndpointReply, Refusal> {
    let checked_epoch = require_sharing_strict(state, params)?;
    let explicit_access = parse_requested_access(params).map_err(Refusal::bad_request)?;
    let take_control = resolve_take_control(params, explicit_access);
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

    let grant = match resolve_start_viewer_grant(
        state,
        caller,
        params,
        explicit_access,
        replace_lease_id.as_deref(),
    )
    .await?
    {
        StartAccessOutcome::Granted(grant) => grant,
        StartAccessOutcome::PendingApproval(body) => return Ok(EndpointReply::Accepted(body)),
    };

    // Enforce the same window identity pin rule as snapshot/windows before launching a live
    // single-window capture (unknown/mismatched/stale targets fail closed as windowClosed).
    if let Some(wid) = window_id {
        match windows::resolve_window_pin_plan(params, Some(wid)) {
            WindowPinPlan::Closed(closed_wid) => {
                return Err(Refusal::new(
                    StatusCode::NOT_FOUND,
                    "remoteScreenWindowClosed",
                    format!("Window {closed_wid} is closed."),
                ));
            }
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
            | WindowPinPlan::None => {}
        }
    }

    let options = helper::StartOptions {
        granted_access_level: grant.granted_access_level,
        want_control: grant.want_control,
        take_control,
        is_device_principal: grant.is_device_principal,
        file_transfers: gate::remote_screen_file_transfer_enabled(&state.paths),
        sound: gate::remote_screen_sound_enabled(&state.paths),
        clipboard_setting: gate::remote_screen_clipboard_setting(&state.paths),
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
        "leaseId": info.control.lease_id,
        "viewOnly": !info.control.has_control,
        "accessLevel": info.control.access_level.as_str(),
        "grantedAccessLevel": info.control.granted_access_level.as_str(),
        "hasControl": info.control.has_control,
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
        "controlHolderLeaseId": info.control.control_holder_lease_id,
        "controlHolderName": info.control.control_holder_name,
        // What works only in part (watch without control); older viewers ignore it.
        "problems": info.problems.iter().map(diagnose::Problem::json).collect::<Vec<_>>(),
    })
}
