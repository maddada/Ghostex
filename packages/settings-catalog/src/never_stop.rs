//! Never stop for approvals: whether Native chats in Full permissions get their approval cards
//! answered at once, and who may turn that on.
//!
//! CDXC:NativeApprovals 2026-12-05 DECISION:
//! User, on issue #1187: "a real dangerously skip permissions mode + approve all commands right away in ghostex settings for native chats ... at their own risk". Built with the recommended answers of the Never stop page (Arch PM, "no design questions, build it"): (1) removing a whole home, system or project folder is still refused, and the chat goes on without it; (2) it turns on only after a confirm dialog and the system's own prompt (Touch ID, Windows Hello or the password) on one of the user's own devices: the desktop app's Settings window on that computer, or a paired phone after its Face ID or fingerprint. Every other write through gxserver's API (the CLI, an agent, another computer) may turn it off but never on; (3) the phone has the same switch. It counts as on only while `nativeNeverStopApprovalsConfirmedAt` is set beside it, so a saved `true` without it (a sync, an import, a hand edit) is off.
//! SEE-ALSO: server/src/server/never_stop.rs (what "on" does), server/src/settings_agent_writable.rs (the API refusal), apps/desktop/src/app/window/settings_modal/tabs/agents/never_stop_switch.rs (the switch, its dialog and prompt), apps/mobile/app/src/screens/machine-form/ComputerPage.tsx (the phone's switch).

use serde_json::{Map, Value};

/// The Settings > Agents switch.
pub const NEVER_STOP_SETTING: &str = "nativeNeverStopApprovals";
/// When the switch was last turned on after the confirm dialog and the system's prompt (an RFC
/// 3339 time); empty or missing means it was never confirmed.
pub const NEVER_STOP_CONFIRMED_SETTING: &str = "nativeNeverStopApprovalsConfirmedAt";

/// What a write through gxserver's API that would turn the switch on is told.
pub const TURN_ON_REFUSAL: &str = "\"Never stop for approvals\" turns on only in Settings > Agents in Ghostex on that computer, or on your paired phone, after Touch ID, Windows Hello, Face ID or your password there. It can be turned off from anywhere.";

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
