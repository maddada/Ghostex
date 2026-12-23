use axum::http::StatusCode;
use ghostex_gx_protocol::remote_screen::{RemoteScreenLockStatus, RemoteScreenStopReason};
use serde_json::{json, Map, Value};

use super::{
    broadcast_state_changed, caller_lease_owner, non_empty_str, parse_epoch, record_audit,
    require_sharing_strict, EndpointResult, Refusal,
};
use crate::{
    remote_screen::{
        approvals, gate,
        helper::{self, ControlAction, ControlError},
        lock,
    },
    security::Principal,
    server::AppState,
};

/// Records a verified lock-on-end or explicit lock outcome in the hash-chained security audit log.
pub(in crate::remote_screen) fn audit_lock_outcome(context: &str, result: &lock::LockResult) {
    let outcome = match result.status {
        RemoteScreenLockStatus::Locked | RemoteScreenLockStatus::AlreadyLocked => {
            crate::audit::Outcome::Done
        }
        RemoteScreenLockStatus::Denied => crate::audit::Outcome::Refused(
            result
                .error
                .clone()
                .unwrap_or_else(|| "Lock refused.".to_string()),
        ),
        _ => crate::audit::Outcome::Failed(
            result
                .error
                .clone()
                .unwrap_or_else(|| "Lock could not be confirmed.".to_string()),
        ),
    };
    record_audit(
        "remoteScreen.lock",
        format!(
            "Lock {} on Remote screen ({context})",
            crate::connected_computers::this_computer_name()
        ),
        "Remote screen",
        outcome,
    );
}

async fn maybe_lock_after_end(
    state: &AppState,
    caller: &Principal,
    explicit_lock: bool,
    left: bool,
    stopped: bool,
    remaining_viewers: usize,
    removed_had_control_grant: bool,
    session_had_control_viewer: bool,
) -> Option<lock::LockResult> {
    let auto_lock = stopped
        && session_had_control_viewer
        && gate::remote_screen_lock_on_end_enabled(&state.paths);
    if !explicit_lock && !auto_lock {
        return None;
    }
    if explicit_lock {
        if matches!(caller, Principal::Device { .. }) && !gate::remote_screen_enabled(&state.paths)
        {
            let result = lock::LockResult {
                status: RemoteScreenLockStatus::Denied,
                locked: false,
                error: Some("Remote screen is off on this computer.".to_string()),
            };
            audit_lock_outcome("remote screen off denied", &result);
            return Some(result);
        }
        let authorized = match caller {
            Principal::Owner { .. } | Principal::LocalAgent => true,
            Principal::Device { device_id } => {
                removed_had_control_grant
                    || approvals::approved_device(&state.paths, device_id)
                        .is_some_and(|d| d.access_level.allows_control())
            }
            _ => false,
        };
        if !authorized {
            let result = lock::LockResult {
                status: RemoteScreenLockStatus::Denied,
                locked: false,
                error: Some("View-only sessions cannot lock this computer.".to_string()),
            };
            audit_lock_outcome("view-only denied", &result);
            return Some(result);
        }
        // A late leave/stop call for an already-ended session (`!left`)
        // must never lock the Mac while the user may already be working at it.
        if !left {
            return Some(lock::LockResult {
                status: RemoteScreenLockStatus::Skipped,
                locked: false,
                error: Some("The screen session had already ended.".to_string()),
            });
        }
        if remaining_viewers > 0 {
            return Some(lock::LockResult {
                status: RemoteScreenLockStatus::Skipped,
                locked: false,
                error: Some("Another viewer is still connected.".to_string()),
            });
        }
    }
    let result = tokio::task::spawn_blocking(lock::lock_screen_and_verify)
        .await
        .unwrap_or_else(|e| lock::LockResult {
            status: RemoteScreenLockStatus::Failed,
            locked: false,
            error: Some(e.to_string()),
        });
    let context = if explicit_lock {
        "session end"
    } else {
        "auto lock on end"
    };
    audit_lock_outcome(context, &result);
    Some(result)
}

pub(super) async fn handle_stop_or_leave(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
    allow_force_stop: bool,
) -> EndpointResult {
    let explicit_lock = params.get("lock").and_then(Value::as_bool) == Some(true);
    let force = allow_force_stop && params.get("force").and_then(Value::as_bool) == Some(true);
    let lease_id = non_empty_str(params, "leaseId");
    let ticket = non_empty_str(params, "ticket");

    let outcome = if allow_force_stop
        && !matches!(caller, Principal::Device { .. })
        && (force || (lease_id.is_none() && ticket.is_none()))
    {
        let (stopped, had_control) = helper::stop_all(RemoteScreenStopReason::HostStopped);
        helper::LeaveOutcome {
            left: stopped,
            stopped,
            remaining_viewers: 0,
            removed_had_control_grant: true,
            session_had_control_viewer: had_control,
        }
    } else {
        // Paired devices leaving via legacy `/api/remoteScreenStop {}` only end their own lease
        // so they cannot terminate other active viewers' streams.
        let (caller_device_id, enforce_owner) = if allow_force_stop {
            match caller {
                Principal::Device { device_id } => (Some(device_id.as_str()), true),
                _ => (None, false),
            }
        } else {
            caller_lease_owner(caller)
        };
        helper::leave_lease(lease_id, ticket, caller_device_id, enforce_owner)
            .map_err(|msg| Refusal::forbidden("forbidden", msg))?
    };

    let lock_result = maybe_lock_after_end(
        state,
        caller,
        explicit_lock,
        outcome.left,
        outcome.stopped,
        outcome.remaining_viewers,
        outcome.removed_had_control_grant,
        outcome.session_had_control_viewer,
    )
    .await;
    if outcome.stopped || outcome.left || lock_result.as_ref().is_some_and(|r| r.locked) {
        broadcast_state_changed(state);
    }
    Ok(stop_response_json(
        outcome.stopped,
        outcome.left,
        outcome.remaining_viewers,
        explicit_lock,
        lock_result.as_ref(),
    ))
}

pub(super) fn handle_heartbeat(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> EndpointResult {
    let expected_epoch = parse_epoch(params)?;
    // Heartbeat belongs to an already-open session: check its epoch first so a poll with no open
    // session never uses the unreadable grace, and a mismatched epoch is rejected without touching
    // the grace clock.
    let Some(session_epoch) = helper::open_session_epoch() else {
        approvals::check_sharing_strict(&state.paths, expected_epoch)?;
        return Err(Refusal::not_found(
            "That screen session has ended or expired.",
        ));
    };
    if expected_epoch.is_some_and(|requested| requested != session_epoch) {
        return Err(Refusal::forbidden(
            "remoteScreenOff",
            "Remote screen was turned off and on again. Reopen the screen to continue.",
        ));
    }
    approvals::check_sharing_epoch(&state.paths, Some(session_epoch))?;

    let lease_id = non_empty_str(params, "leaseId");
    let ticket = non_empty_str(params, "ticket");
    let (caller_device_id, enforce_owner) = caller_lease_owner(caller);
    let hb = helper::heartbeat_lease(lease_id, ticket, caller_device_id, enforce_owner)
        .map_err(|msg| Refusal::forbidden("forbidden", msg))?
        .ok_or_else(|| Refusal::not_found("That screen session has ended or expired."))?;
    Ok(json!({
        "ok": true,
        "leaseId": hb.control.lease_id,
        "accessLevel": hb.control.access_level.as_str(),
        "grantedAccessLevel": hb.control.granted_access_level.as_str(),
        "hasControl": hb.control.has_control,
        "viewOnly": !hb.control.has_control,
        "expiresAtMs": hb.expires_at_ms,
        "idleTimeoutSecs": gate::remote_screen_idle_timeout_secs(&state.paths),
        "locked": lock::is_screen_locked(),
        "viewerCount": hb.viewer_count,
        "controlHolderLeaseId": hb.control.control_holder_lease_id,
        "controlHolderName": hb.control.control_holder_name,
    }))
}

pub(super) async fn handle_control(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> EndpointResult {
    require_sharing_strict(state, params)?;
    let action = match params
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("status")
    {
        "acquire" => ControlAction::Acquire {
            take_control: params
                .get("takeControl")
                .or_else(|| params.get("force"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
        "release" => ControlAction::Release,
        "status" => ControlAction::Status,
        _ => {
            return Err(Refusal::bad_request(
                "action must be acquire, release, or status.",
            ));
        }
    };
    let lease_id = non_empty_str(params, "leaseId");
    let ticket = non_empty_str(params, "ticket");
    let (caller_device_id, enforce_owner) = caller_lease_owner(caller);
    match helper::manage_control(
        &state.paths,
        lease_id,
        ticket,
        caller_device_id,
        enforce_owner,
        action,
    )
    .await
    {
        Ok(outcome) => {
            if outcome.changed {
                broadcast_state_changed(state);
            }
            Ok(json!({
                "leaseId": outcome.control.lease_id,
                "accessLevel": outcome.control.access_level.as_str(),
                "grantedAccessLevel": outcome.control.granted_access_level.as_str(),
                "hasControl": outcome.control.has_control,
                "viewOnly": !outcome.control.has_control,
                "changed": outcome.changed,
                "controlHolderLeaseId": outcome.control.control_holder_lease_id,
                "controlHolderName": outcome.control.control_holder_name,
            }))
        }
        Err(ControlError::NotFound) => {
            Err(Refusal::not_found("That screen session has ended or expired."))
        }
        Err(ControlError::Forbidden) => Err(Refusal::forbidden(
            "forbidden",
            "You can only change control on your own screen session.",
        )),
        Err(ControlError::ViewOnly) => Err(Refusal::forbidden(
            "remoteScreenViewOnly",
            "This device only has view-only access. Request control approval from the computer first.",
        )),
        Err(ControlError::HeldByOther { holder_name }) => Err(Refusal::new(
            StatusCode::CONFLICT,
            "remoteScreenControlHeld",
            format!("{holder_name} is controlling this screen right now."),
        )
        .with_field("controlHolderName", Value::from(holder_name))),
        Err(ControlError::UpgradeFailed(msg)) => Err(Refusal::internal("remoteScreenFailed", msg)),
    }
}

pub(super) async fn handle_lock(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> EndpointResult {
    let expected_epoch = parse_epoch(params)?;
    if matches!(caller, Principal::Device { .. }) || expected_epoch.is_some() {
        approvals::check_sharing_strict(&state.paths, expected_epoch)?;
    }
    let allowed = match caller {
        Principal::Owner { .. } | Principal::LocalAgent => true,
        Principal::Device { device_id } => {
            helper::device_has_control_lease(device_id) == Some(true)
                || approvals::approved_device(&state.paths, device_id)
                    .is_some_and(|d| d.access_level.allows_control())
        }
        _ => false,
    };
    if !allowed {
        let denied = lock::LockResult {
            status: RemoteScreenLockStatus::Denied,
            locked: false,
            error: Some("View-only devices cannot lock this computer.".to_string()),
        };
        audit_lock_outcome("explicit lock denied", &denied);
        return Err(Refusal::forbidden(
            "remoteScreenViewOnly",
            "View-only devices cannot lock this computer.",
        ));
    }
    let lock_result = tokio::task::spawn_blocking(lock::lock_screen_and_verify)
        .await
        .unwrap_or_else(|e| lock::LockResult {
            status: RemoteScreenLockStatus::Failed,
            locked: false,
            error: Some(e.to_string()),
        });
    audit_lock_outcome("explicit lock", &lock_result);
    if lock_result.locked {
        broadcast_state_changed(state);
    }
    Ok(json!({
        "lockStatus": lock_result.status,
        "locked": lock_result.locked,
        "lockError": lock_result.error,
    }))
}

fn stop_response_json(
    stopped: bool,
    left: bool,
    remaining_viewers: usize,
    explicit_lock: bool,
    lock_result: Option<&lock::LockResult>,
) -> Value {
    let lock_status = lock_result
        .map(|r| r.status)
        .unwrap_or(RemoteScreenLockStatus::NotRequested);
    let locked = lock_result.is_some_and(|r| r.locked);
    let lock_error = lock_result.and_then(|r| r.error.clone());
    json!({
        "stopped": stopped,
        "left": left,
        "remainingViewers": remaining_viewers,
        "lockRequested": explicit_lock || lock_result.is_some(),
        "lockStatus": lock_status,
        "locked": locked,
        "lockError": lock_error,
    })
}
