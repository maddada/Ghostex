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

/// Whether a locked screen keeps this caller from a screenshot, clicks or typing. This computer's own agents are not kept away while they may use the screen; paired phones and the person's app are.
///
/// CDXC:RemoteScreen 2026-12-31 DECISION: User, on agents and a locked computer: "Let agents deal with it. It's not my problem. If the agent takes a screenshot and sees, for example, on the lock screen or however, he's going to tell the user to unlock or whatever. [...] I don't want to block agents from doing stuff unnecessarily at all, especially when we have skip permissions, no block as much as possible." This supersedes refusing agents on a locked computer.
pub(super) fn lock_refuses(paths: &crate::paths::GxserverPaths, caller: &Principal) -> bool {
    let own_agent = matches!(caller, Principal::LocalAgent | Principal::Session { .. });
    !(own_agent && gate::remote_screen_agent_access_enabled(paths))
}

/// Only the host computer's own owner app or local CLI may list or revoke remote screen devices.
pub(super) fn may_manage_screen(caller: &Principal) -> bool {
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

/// Whether this paired device may use the computer's screen: it is watching now, it was answered
/// Always allow, or this computer does not ask. Shared by the window and display switches, the lock
/// and Freefall.
pub(crate) fn device_may_use_screen(paths: &crate::paths::GxserverPaths, device_id: &str) -> bool {
    helper::device_has_lease(device_id)
        || !gate::remote_screen_ask_once(paths)
        || screen_approvals::is_approved(paths, device_id)
}

pub(super) fn caller_lease_owner(caller: &Principal) -> (Option<&str>, bool) {
    match caller {
        Principal::Device { device_id } => (Some(device_id.as_str()), true),
        Principal::Owner { device_id } => (Some(device_id.as_str()), false),
        _ => (None, false),
    }
}
