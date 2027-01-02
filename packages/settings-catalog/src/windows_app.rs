//! Which Windows app a WSL settings file came from. The app copies its settings file over the one in
//! WSL (apps/desktop/src/windows_terminal_backend/platform/settings_mirror.rs) and says in the copy
//! whose it is, so settings sync there knows a new app's values from changes the user made.
//!
//! CDXC:SettingsSync 2026-12-28 WHY:
//! A freshly installed Windows app over a WSL Ghostex that was already in use replaced its settings file. Sync there read every value that differed as an edit, and a missing one as the default, so all synced settings went back to their defaults on every computer, and Unsend and Spaces went off. The id travels inside the copy because a second file could be read before or after the copy it is about.
//! SEE-ALSO: server/src/settings_sync/settings_file_owner.rs.

use serde_json::{json, Map, Value};

/// The key in the WSL copy. It is never in the app's own settings file, and never synced.
pub const PROFILE_KEY: &str = "windowsAppProfile";

#[derive(Clone, Debug, PartialEq)]
pub struct WindowsAppProfile {
    pub id: String,
    /// This app already used WSL before it had an id, so the file it replaces is its own.
    pub used_wsl_before: bool,
    /// What its first start saved by itself: a value still the same is not the user's choice.
    pub started_with: Map<String, Value>,
}

impl WindowsAppProfile {
    pub fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_str()?.to_string(),
            used_wsl_before: value.get("usedWslBefore") == Some(&Value::Bool(true)),
            started_with: (value.get("startedWith").and_then(Value::as_object))
                .cloned()
                .unwrap_or_default(),
        })
    }

    pub fn to_value(&self) -> Value {
        json!({
            "id": self.id,
            "usedWslBefore": self.used_wsl_before,
            "startedWith": self.started_with,
        })
    }
}
