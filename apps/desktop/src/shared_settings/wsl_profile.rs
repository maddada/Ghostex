//! This Windows app's id in the settings copy it puts into WSL
//! (packages/settings-catalog/src/windows_app.rs, which has the reason).

use super::*;
use ghostex_settings_catalog::windows_app::{PROFILE_KEY, WindowsAppProfile};
use serde_json::{Map, Value};

fn profile_file() -> std::path::PathBuf {
    ghostex_storage_paths()
        .state_dir
        .join("wsl-settings-profile-v1.json")
}

fn saved_profile() -> Option<WindowsAppProfile> {
    let text = std::fs::read(profile_file()).ok()?;
    WindowsAppProfile::from_value(&serde_json::from_slice(&text).ok()?)
}

/// Once, at the start and before the first window: later the settings can't say anymore whether this
/// app used WSL before, or what its first start saved without the user.
pub fn decide_wsl_profile_once() {
    if saved_profile().is_some() {
        return;
    }
    let paths = ghostex_storage_paths();
    let settings = shared_sidebar_settings_snapshot().object().clone();
    let new = super::dark_look_default::setup_in_progress(
        &paths.state_dir,
        &paths.gxserver_state_dir().join("state.db"),
    );
    let profile = WindowsAppProfile {
        id: uuid::Uuid::new_v4().to_string(),
        used_wsl_before: settings
            .get("windowsTerminalBackend")
            .and_then(Value::as_str)
            == Some("wsl"),
        started_with: if new { settings } else { known_start(&paths) },
    };
    if let Err(error) = std::fs::write(profile_file(), profile.to_value().to_string()) {
        log::warn!("Could not save this app's id for WSL: {error}");
    }
}

/// What the first start of an app installed before this version is known to have saved.
fn known_start(paths: &ghostex_paths::GhostexPaths) -> Map<String, Value> {
    let mut start = Map::new();
    let new_install = std::fs::read_to_string(paths.native_mode_fresh_default_marker_file())
        .is_ok_and(|marker| marker.trim() == ghostex_paths::settings_file::SPACES_OPT_IN_INSTALL);
    if new_install {
        ghostex_settings_catalog::apply_fresh_install_native_defaults(&mut start);
        start.insert(
            ghostex_settings_catalog::spaces::SWITCH_KEY.into(),
            Value::Bool(ghostex_settings_catalog::spaces::NEW_PROFILE_ENABLED),
        );
    }
    start
}

/// `settings`, the bytes of the settings file, with this app's id in them. As they are when there is
/// no id or they don't parse.
pub fn with_wsl_profile(settings: Vec<u8>) -> Vec<u8> {
    let Some(profile) = saved_profile() else {
        return settings;
    };
    let Ok(Value::Object(mut object)) = serde_json::from_slice(&settings) else {
        return settings;
    };
    object.insert(PROFILE_KEY.into(), profile.to_value());
    serde_json::to_vec_pretty(&object).unwrap_or(settings)
}
