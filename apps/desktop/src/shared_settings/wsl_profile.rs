//! This Windows app's id in the settings copy it puts into WSL
//! (packages/settings-catalog/src/windows_app.rs, which has the reason).

use super::*;
use ghostex_settings_catalog::agents_in_terminal;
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
    // Unreadable settings can't say whether WSL was used: the next start decides.
    let Ok(read) = ghostex_paths::settings_file::read(&shared_sidebar_settings_path()) else {
        return;
    };
    let settings = read.object.unwrap_or_default();
    let used_wsl_before = settings
        .get("windowsTerminalBackend")
        .and_then(Value::as_str)
        == Some("wsl");
    let paths = ghostex_storage_paths();
    let new_install = std::fs::read_to_string(paths.native_mode_fresh_default_marker_file())
        .is_ok_and(|marker| marker.trim() == ghostex_paths::settings_file::SPACES_OPT_IN_INSTALL);
    let mut started_with = Map::new();
    if super::dark_look_default::setup_in_progress(
        &paths.state_dir,
        &paths.gxserver_state_dir().join("state.db"),
    ) {
        started_with = settings;
    } else if new_install {
        // Installed before this version: what its first start is known to have saved.
        started_with = known_start();
    }
    if !started_with.is_empty() {
        // And what the first setup saves without asking (`apply_first_run_defaults` in
        // app/window/onboarding/mod.rs).
        started_with.insert("automateViewTabHidden".into(), Value::Bool(false));
        started_with.insert(
            agents_in_terminal::KEY.into(),
            agents_in_terminal::Answer::Rarely.id().into(),
        );
    }
    let profile = WindowsAppProfile {
        id: uuid::Uuid::new_v4().to_string(),
        used_wsl_before,
        started_with,
    };
    if let Err(error) = std::fs::write(profile_file(), profile.to_value().to_string()) {
        log::warn!("Could not save this app's id for WSL: {error}");
    }
}

fn known_start() -> Map<String, Value> {
    let mut start = Map::new();
    ghostex_settings_catalog::apply_fresh_install_native_defaults(&mut start);
    start.insert(
        ghostex_settings_catalog::spaces::SWITCH_KEY.into(),
        Value::Bool(ghostex_settings_catalog::spaces::NEW_PROFILE_ENABLED),
    );
    ghostex_settings_catalog::flow::seed_new_install(
        &mut start,
        ghostex_settings_catalog::Platform::current(),
        false,
    );
    ghostex_settings_catalog::new_rail::seed_new_install(&mut start, false);
    ghostex_settings_catalog::new_views::seed_new_install(&mut start, false);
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
