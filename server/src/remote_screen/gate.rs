//! Remote screen settings gates, platform info, and Linux portal restore-token management.

use std::path::PathBuf;

use serde_json::Value;

use crate::paths::GxserverPaths;

/// The master switch in the shared settings file (off by default).
pub(crate) const REMOTE_SCREEN_SETTING: &str = "remoteScreenEnabled";
/// Ask once per remote device before sharing (defaults to true).
pub(crate) const REMOTE_SCREEN_ASK_ONCE_SETTING: &str = "remoteScreenAskOnce";
/// Allow file upload/download through the remote screen viewer (defaults to true).
pub(crate) const REMOTE_SCREEN_FILE_TRANSFER_SETTING: &str = "remoteScreenFileTransfer";
/// Let viewers hear this computer (defaults to true; a viewer starts muted and nothing is captured
/// until it turns sound on).
pub(crate) const REMOTE_SCREEN_SOUND_SETTING: &str = "remoteScreenSound";
/// Allow agents to take screenshots and drive input (off by default).
pub(crate) const REMOTE_SCREEN_AGENT_ACCESS_SETTING: &str = "remoteScreenAgentAccess";

const PORTAL_TOKEN_FILE: &str = "remote-screen-portal-token";

fn read_bool_setting(paths: &GxserverPaths, key: &str, default: bool) -> bool {
    crate::shared_settings_file::read_shared_settings(paths)
        .as_ref()
        .and_then(|settings| settings.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(default)
}

/// Read fresh from the settings file on every call, so turning it off ends new starts at once.
pub(crate) fn remote_screen_enabled(paths: &GxserverPaths) -> bool {
    read_bool_setting(paths, REMOTE_SCREEN_SETTING, false)
}

pub(crate) fn remote_screen_ask_once(paths: &GxserverPaths) -> bool {
    read_bool_setting(paths, REMOTE_SCREEN_ASK_ONCE_SETTING, true)
}

pub(crate) fn remote_screen_file_transfer_enabled(paths: &GxserverPaths) -> bool {
    read_bool_setting(paths, REMOTE_SCREEN_FILE_TRANSFER_SETTING, true)
}

pub(crate) fn remote_screen_sound_enabled(paths: &GxserverPaths) -> bool {
    read_bool_setting(paths, REMOTE_SCREEN_SOUND_SETTING, true)
}

pub(crate) fn remote_screen_agent_access_enabled(paths: &GxserverPaths) -> bool {
    remote_screen_enabled(paths)
        && read_bool_setting(paths, REMOTE_SCREEN_AGENT_ACCESS_SETTING, false)
}

pub(crate) fn portal_token_path(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join(PORTAL_TOKEN_FILE)
}

pub(crate) fn portal_token_saved(paths: &GxserverPaths) -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string(portal_token_path(paths))
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = paths;
        false
    }
}

pub(crate) fn reset_portal_token(paths: &GxserverPaths) -> bool {
    let path = portal_token_path(paths);
    if path.exists() {
        std::fs::remove_file(&path).is_ok()
    } else {
        false
    }
}

pub(crate) fn platform_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(target_os = "linux")]
    {
        // What the helper sees: gxserver's own display, else the desktop session's.
        let overrides = crate::platform::linux_desktop_env::desktop_display_overrides();
        let var = |key: &str| {
            overrides
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
                .or_else(|| std::env::var(key).ok())
                .unwrap_or_default()
        };
        if !var("WAYLAND_DISPLAY").is_empty() {
            let desktop = var("XDG_CURRENT_DESKTOP").to_ascii_lowercase();
            if desktop.contains("hyprland") || desktop.contains("sway") {
                "linux-wayland-wlroots"
            } else {
                "linux-wayland-portal"
            }
        } else {
            "linux-x11"
        }
    }
}
