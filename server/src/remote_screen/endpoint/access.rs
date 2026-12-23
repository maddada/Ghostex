use crate::{
    remote_screen::{approvals as screen_approvals, gate, helper},
    security::Principal,
};

/// Who may start, stop or read a screen session.
pub(super) fn may_use_screen(caller: &Principal) -> bool {
    matches!(
        caller,
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
    )
}

/// Who may invoke gated agent screen tools (`screenshot`, `wait`, `input`, `displays`) when
/// `remoteScreenAgentAccess` is switched on.
pub(super) fn may_use_agent_screen(caller: &Principal) -> bool {
    matches!(
        caller,
        Principal::Owner { .. }
            | Principal::Device { .. }
            | Principal::LocalAgent
            | Principal::Session { .. }
    )
}

/// Only the host computer's own owner app or local CLI may list or revoke remote screen devices.
pub(super) fn may_manage_screen(caller: &Principal) -> bool {
    matches!(caller, Principal::Owner { .. } | Principal::LocalAgent)
}

/// Who may answer "Allow screen control?" or change a device's approved `accessLevel`: the
/// Ghostex app's owner session on this computer only.
///
/// CDXC:RemoteScreen 2026-12-06 WHY: the token file is readable by every agent running as the
/// user (`Principal::LocalAgent`), so with it any agent could answer Always allow for a device that
/// asked; and a paired phone (`Principal::Device`) is the kind of caller that asks, so it could
/// approve its own request. Unlike the door's `keeps_door` (server/src/security/policy.rs), the
/// token file never answers here, even before this computer has an owner device: the desktop
/// sends this call with its owner session (`is_door_call` in
/// apps/desktop/src/app/owner_security/mod.rs). Phones never call this endpoint.
pub(super) fn may_answer_screen_request(caller: &Principal) -> bool {
    matches!(caller, Principal::Owner { .. })
}

pub(super) fn record_audit(
    action: &'static str,
    description: String,
    target: impl Into<String>,
    outcome: crate::audit::Outcome,
) {
    crate::audit::record(
        crate::audit::Action::new(action, description).target(target.into()),
        crate::audit::Actor::current(),
        outcome,
        None,
    );
}

/// Canonical "may this paired device control the computer" check shared across window switching,
/// display switching, and Freefall command gating.
pub(crate) fn device_may_control_with_lease(
    paths: &crate::paths::GxserverPaths,
    device_id: &str,
    active_lease_has_control: Option<bool>,
) -> bool {
    match active_lease_has_control {
        Some(has_control) => has_control,
        None => {
            if gate::remote_screen_ask_once(paths) {
                screen_approvals::approved_device(paths, device_id)
                    .is_some_and(|d| d.access_level.allows_control())
            } else {
                screen_approvals::approved_device(paths, device_id)
                    .map(|d| d.access_level.allows_control())
                    .unwrap_or(true)
            }
        }
    }
}

pub(super) fn device_may_control(paths: &crate::paths::GxserverPaths, device_id: &str) -> bool {
    device_may_control_with_lease(
        paths,
        device_id,
        helper::device_has_control_lease(device_id),
    )
}

pub(super) fn caller_lease_owner(caller: &Principal) -> (Option<&str>, bool) {
    match caller {
        Principal::Device { device_id } => (Some(device_id.as_str()), true),
        Principal::Owner { device_id } => (Some(device_id.as_str()), false),
        _ => (None, false),
    }
}
