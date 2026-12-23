use serde_json::{json, Map, Value};

use super::{
    broadcast_state_changed, may_answer_screen_request, may_manage_screen, non_empty_str,
    parse_epoch, parse_optional_access_level, record_audit, EndpointResult, Refusal,
};
use crate::{
    remote_screen::{
        approvals::{self, ApprovalDecision, ApprovalResolution},
        gate, helper,
    },
    security::Principal,
    server::AppState,
};

pub(super) fn handle_approvals(state: &AppState, caller: &Principal) -> EndpointResult {
    if !may_manage_screen(caller) {
        return Err(Refusal::forbidden(
            "forbidden",
            "Only this computer can manage screen approvals.",
        ));
    }
    Ok(approvals::snapshot_json(&state.paths))
}

pub(super) fn handle_approve(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> EndpointResult {
    if !may_answer_screen_request(caller) {
        return Err(Refusal::forbidden(
            "forbidden",
            "Only the Ghostex app on this computer can answer screen requests.",
        ));
    }
    let expected_epoch = parse_epoch(params)?;
    let access_override = parse_optional_access_level(params)?;
    // Owner-only accessLevel update for an already-approved device (`deviceId` + `accessLevel`,
    // no `approvalId`). Reuses `REMOTE_SCREEN_APPROVE_ENDPOINT` so it stays behind the existing
    // owner door session (`DOOR_SESSION_ENDPOINTS`).
    let Some(approval_id) = non_empty_str(params, "approvalId") else {
        let device_id = non_empty_str(params, "deviceId")
            .ok_or_else(|| Refusal::bad_request("Missing approvalId or deviceId."))?;
        let access_level = access_override
            .ok_or_else(|| Refusal::bad_request("Missing accessLevel (view or control)."))?;
        return match approvals::set_device_access(
            &state.paths,
            device_id,
            access_level,
            expected_epoch,
        )
        .map_err(|msg| Refusal::internal("failed", msg))?
        {
            approvals::AccessChangeResolution::SharingOff => {
                broadcast_state_changed(state);
                Err(Refusal::screen_off())
            }
            approvals::AccessChangeResolution::Updated(device) => {
                helper::apply_device_access_change(device_id, access_level);
                record_audit(
                    "remoteScreen.accessChange",
                    format!(
                        "Set Remote screen access for {} to {}",
                        device.device_name,
                        access_level.as_str()
                    ),
                    device.device_id.clone(),
                    crate::audit::Outcome::Done,
                );
                broadcast_state_changed(state);
                Ok(json!({ "updated": true, "device": device }))
            }
            approvals::AccessChangeResolution::NotFound => Err(Refusal::not_found(
                "That device is not in the approved devices list or sharing changed.",
            )),
        };
    };

    let decision = params
        .get("decision")
        .and_then(Value::as_str)
        .and_then(ApprovalDecision::parse)
        .ok_or_else(|| Refusal::bad_request("Decision must be once, always, or decline."))?;
    match approvals::resolve_approval(
        &state.paths,
        approval_id,
        decision,
        access_override,
        expected_epoch,
    )
    .map_err(|msg| Refusal::internal("failed", msg))?
    {
        ApprovalResolution::SharingOff => {
            broadcast_state_changed(state);
            Err(Refusal::screen_off())
        }
        ApprovalResolution::Answered(info, effective_access) => {
            let outcome = if decision == ApprovalDecision::Decline {
                crate::audit::Outcome::Denied
            } else {
                crate::audit::Outcome::Done
            };
            record_audit(
                "remoteScreen.approve",
                format!(
                    "Answered Remote screen request for {} ({:?}, {})",
                    info.device_name,
                    decision,
                    effective_access.as_str()
                ),
                info.device_id.clone(),
                outcome,
            );
            broadcast_state_changed(state);
            Ok(json!({
                "resolved": true,
                "approvalId": info.approval_id,
                "deviceId": info.device_id,
                "deviceName": info.device_name,
                "accessLevel": effective_access.as_str(),
            }))
        }
        ApprovalResolution::NotFound => Err(Refusal::not_found(
            "That screen request has expired or was already handled.",
        )),
    }
}

pub(super) fn handle_revoke(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> EndpointResult {
    if !may_manage_screen(caller) {
        return Err(Refusal::forbidden(
            "forbidden",
            "Only this computer can revoke approved screen devices.",
        ));
    }
    let device_id = non_empty_str(params, "deviceId")
        .ok_or_else(|| Refusal::bad_request("Missing deviceId."))?;
    let removed = approvals::revoke_device(&state.paths, device_id)
        .map_err(|msg| Refusal::internal("failed", msg))?;
    let (disconnected_leases, stopped) = helper::kick_device(device_id);
    if removed || disconnected_leases > 0 {
        record_audit(
            "remoteScreen.revoke",
            format!("Revoked Remote screen access for {device_id}"),
            device_id,
            crate::audit::Outcome::Done,
        );
    }
    broadcast_state_changed(state);
    Ok(json!({
        "removed": removed,
        "deviceId": device_id,
        "stopped": stopped,
    }))
}

pub(super) fn handle_reset_portal_token(state: &AppState, caller: &Principal) -> EndpointResult {
    if !may_manage_screen(caller) {
        return Err(Refusal::forbidden(
            "forbidden",
            "Only this computer can reset saved screen permissions.",
        ));
    }
    let cleared = gate::reset_portal_token(&state.paths);
    broadcast_state_changed(state);
    Ok(json!({ "cleared": cleared }))
}
