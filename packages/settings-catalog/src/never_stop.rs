//! Never stop for approvals: whether Native chats in Full permissions get their approval cards
//! answered at once, and who may turn that on.
//!
//! CDXC:Permissions 2026-12-06 DECISION:
//! User: "i want to have a mode literally called skip permissinos which allows everything through but we show a notice that it's the users responsiblity". The switch is now part of Skip permissions (permission_level.rs): picking that level in the desktop app's onboarding or Settings > Permissions shows its notice, asks for Touch ID, Windows Hello or the password once, and turns this on with it; the other levels turn it off. Settings > Agents no longer has its own switch. The rules of the 2026-12-05 decision (issue #1187) still hold: removing a whole home, system or project folder is refused, a paired phone may turn it on after its Face ID or fingerprint, every other write through gxserver's API may turn it off but never on, and it counts as on only while `nativeNeverStopApprovalsConfirmedAt` is set beside it. Delete commands on Skip permissions now go to the supervisor first (server/src/server/delete_check.rs). Supersedes the 2026-12-05 decision's Settings > Agents switch and its own confirm dialog.
//! SEE-ALSO: server/src/server/never_stop.rs (what "on" does), server/src/settings_agent_writable.rs (the API refusal), apps/desktop/src/app/window/settings_modal/tabs/permissions.rs (the level cards), apps/mobile/app/src/screens/machine-form/ComputerPage.tsx (the phone's switch).

use serde_json::{Map, Value};

/// The switch Skip permissions turns on.
pub const NEVER_STOP_SETTING: &str = "nativeNeverStopApprovals";
/// When the switch was last turned on after the confirm dialog and the system's prompt (an RFC
/// 3339 time); empty or missing means it was never confirmed.
pub const NEVER_STOP_CONFIRMED_SETTING: &str = "nativeNeverStopApprovalsConfirmedAt";

/// What a write through gxserver's API that would turn the switch on is told.
pub const TURN_ON_REFUSAL: &str = "\"Never stop for approvals\" turns on only with Skip permissions in Settings > Agent Permissions in Ghostex on that computer, or on your paired phone, after Touch ID, Windows Hello, Face ID or your password there. It can be turned off from anywhere.";

/// Whether Native chats in Full permissions never stop for approvals: the switch is on and was
/// confirmed.
pub fn never_stop_on(settings: &Map<String, Value>) -> bool {
    settings.get(NEVER_STOP_SETTING) == Some(&Value::Bool(true))
        && settings
            .get(NEVER_STOP_CONFIRMED_SETTING)
            .and_then(Value::as_str)
            .is_some_and(|at| !at.trim().is_empty())
}

/// Whether writing `value` to `key` through the API would turn the switch on, or set its
/// confirmation: only turning it off passes, unless the caller is a paired phone that asked for
/// its own Face ID or fingerprint first (`caller_is_paired_phone`).
pub fn api_write_turns_on_never_stop(
    key: &str,
    value: &Value,
    caller_is_paired_phone: bool,
) -> bool {
    if caller_is_paired_phone {
        return false;
    }
    match key {
        NEVER_STOP_SETTING => value != &Value::Bool(false),
        NEVER_STOP_CONFIRMED_SETTING => value.as_str().is_none_or(|at| !at.trim().is_empty()),
        _ => false,
    }
}
