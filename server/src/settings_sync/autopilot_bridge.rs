//! Autopilot's Sync switch (Settings > Sync > Autopilot): its shared settings travel as one
//! `autopilot/config` entry.
//!
//! CDXC:Autopilot 2026-12-19 WHY:
//! Only the choices of how Autopilot answers sync (what it answers and after how long, the hard limits, GitHub commands, the supervisor model). Turning Autopilot on, which projects and sessions it covers, its allowed folders and using banked limit resets name this computer's own projects, folders and accounts, so they stay on each computer, like the permission level (CDXC:Permissions 2026-12-12 in categories.rs).

use serde_json::{Map, Value};

use crate::autopilot::{read_config, update_config, AutopilotConfig};
use crate::server::AppState;

pub(super) const AUTOPILOT_CATEGORY: &str = "autopilot";
pub(super) const AUTOPILOT_KEY: &str = "autopilot/config";

/// The config fields that sync, by their saved names.
const SHARED: &[&str] = &[
    "tier",
    "limits",
    "answerQuestions",
    "answerAfterMinutes",
    "answerLivePages",
    "answerLivePagesAfterMinutes",
    "answerApprovals",
    "answerApprovalsSet",
    "readOnlyLeavePlan",
    "leaveFlaggedRemovals",
    "flaggedRemovals",
    "ghCommands",
    "supervisor",
    "supervisorPick",
    "supervisorFallbacks",
    "sweepSeconds",
    "checkupMinutes",
];

fn shared_of(config: &AutopilotConfig) -> Value {
    let all = serde_json::to_value(config).unwrap_or_default();
    let mut shared = Map::new();
    for key in SHARED {
        if let Some(value) = all.get(*key) {
            shared.insert((*key).to_string(), value.clone());
        }
    }
    Value::Object(shared)
}

/// This computer's shared Autopilot settings, and whether they are all still the defaults.
pub(super) fn autopilot_value(state: &AppState) -> (Value, bool) {
    let value = shared_of(&read_config(&state.paths));
    let default = value == shared_of(&AutopilotConfig::default());
    (value, default)
}

/// Saves the shared settings another computer synced, leaving this computer's own ones alone.
pub(super) fn write_autopilot(state: &AppState, value: Option<&Value>) {
    let incoming = match value {
        Some(Value::Object(incoming)) => incoming.clone(),
        _ => match shared_of(&AutopilotConfig::default()) {
            Value::Object(defaults) => defaults,
            _ => return,
        },
    };
    let result = update_config(&state.paths, |config| {
        let mut merged = serde_json::to_value(&*config).unwrap_or_default();
        let Some(object) = merged.as_object_mut() else {
            return;
        };
        for key in SHARED {
            if let Some(value) = incoming.get(*key) {
                object.insert((*key).to_string(), value.clone());
            }
        }
        if let Ok(next) = serde_json::from_value::<AutopilotConfig>(merged) {
            *config = next;
        }
    });
    if let Err(error) = result {
        eprintln!("settings sync could not save Autopilot's settings: {error}");
    }
}
