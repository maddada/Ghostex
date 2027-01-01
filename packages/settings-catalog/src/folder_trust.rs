//! Trust project folders automatically: whether Ghostex marks a session's folder trusted for its
//! agent before it starts, and who may turn that on.
//!
//! CDXC:Permissions 2026-12-06 DECISION:
//! User: "for all stuff like trusting a folder, allow copying a file, switching from plan mode to edit mode, etc we just approve those automatically". The switch is part of the permission level (permission_level.rs): on with Ask for risky things and Skip permissions, off with Ask for everything, and shown as Trust project and worktree folders under Settings > Agent Permissions > Fine-tune this level. Picking a level or flipping the switch in the desktop app's own Settings or onboarding sets it with `trustProjectFoldersConfirmedAt`, without the system's prompt; only Skip permissions asks for that. It still counts as on only while the confirmed time is set beside it, and gxserver's API (the CLI, another computer, an agent) may turn it off but never on; a paired phone may turn it on as part of picking a level on its Settings > Permissions (Q720). Supersedes the 2026-11-14 decision that turning it on needed Touch ID, Windows Hello or the password.
//! SEE-ALSO: server/src/agent_folder_trust/launch.rs (what "on" does), server/src/settings_agent_writable.rs (the API refusal), apps/desktop/src/app/window/settings_modal/tabs/permissions.rs (the switch).

use serde_json::{Map, Value};

/// The Settings > Permissions switch.
pub const TRUST_PROJECT_FOLDERS_SETTING: &str = "trustProjectFoldersAutomatically";
/// When the switch was last turned on after the system's prompt on this computer (an RFC 3339
/// time); empty or missing means it was never confirmed here.
pub const TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING: &str = "trustProjectFoldersConfirmedAt";

/// What a write through gxserver's API that would turn the switch on is told.
pub const TURN_ON_REFUSAL: &str = "\"Trust project and worktree folders\" turns on only in Settings > Agent Permissions or onboarding in Ghostex on that computer. It can be turned off from anywhere.";

/// Whether Ghostex trusts project folders for agents on its own: the switch is on and was
/// confirmed on this computer.
pub fn trust_project_folders_on(settings: &Map<String, Value>) -> bool {
    settings.get(TRUST_PROJECT_FOLDERS_SETTING) == Some(&Value::Bool(true))
        && settings
            .get(TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING)
            .and_then(Value::as_str)
            .is_some_and(|at| !at.trim().is_empty())
}

/// Whether writing `value` to `key` through the API would turn the switch on, or set its
/// confirmation: only turning it off passes.
pub fn api_write_turns_on_folder_trust(key: &str, value: &Value) -> bool {
    match key {
        TRUST_PROJECT_FOLDERS_SETTING => value != &Value::Bool(false),
        TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING => {
            value.as_str().is_none_or(|at| !at.trim().is_empty())
        }
        _ => false,
    }
}
