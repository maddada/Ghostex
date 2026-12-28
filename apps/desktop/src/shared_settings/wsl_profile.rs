//! This Windows app's id in the settings copy it puts into WSL
//! (packages/settings-catalog/src/windows_app.rs, which has the reason).

use super::*;
use ghostex_settings_catalog::windows_app::{PROFILE_KEY, WindowsAppProfile};

fn profile_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("wsl-settings-profile-v1")
}

/// At the start, before the user can choose WSL in the setup or in Settings: later the settings
/// can't say anymore whether this app used WSL before.
pub fn decide_wsl_profile_once() {
    let file = profile_file();
    if !matches!(file.try_exists(), Ok(false)) {
        return;
    }
    let used_wsl_before = shared_sidebar_settings_snapshot()
        .object()
        .get("windowsTerminalBackend")
        .and_then(serde_json::Value::as_str)
        == Some("wsl");
    let spaces_started_off =
        std::fs::read_to_string(ghostex_storage_paths().native_mode_fresh_default_marker_file())
            .is_ok_and(|marker| {
                marker.trim() == ghostex_paths::settings_file::SPACES_OPT_IN_INSTALL
            });
    let profile = WindowsAppProfile {
        id: uuid::Uuid::new_v4().to_string(),
        used_wsl_before,
        spaces_started_off,
    };
    if let Err(error) = std::fs::write(&file, profile.to_string()) {
        log::warn!("Could not save this app's id for WSL: {error}");
    }
}

/// `settings`, the bytes of the settings file, with this app's id in them. As they are when there is
/// no id or they don't parse.
pub fn with_wsl_profile(settings: Vec<u8>) -> Vec<u8> {
    let Some(profile) = std::fs::read_to_string(profile_file())
        .ok()
        .and_then(|text| WindowsAppProfile::parse(&text))
    else {
        return settings;
    };
    let Ok(serde_json::Value::Object(mut object)) = serde_json::from_slice(&settings) else {
        return settings;
    };
    object.insert(PROFILE_KEY.into(), profile.to_string().into());
    serde_json::to_vec_pretty(&object).unwrap_or(settings)
}
