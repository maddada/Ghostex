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
/// How the stream trades frames for sharpness while big areas move ([`Quality`], balanced by default).
pub(crate) const REMOTE_SCREEN_QUALITY_SETTING: &str = "remoteScreenQuality";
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

/// What viewers see while big areas of this screen move (`remoteScreenQuality`).
///
/// CDXC:RemoteScreen 2026-12-18 DECISION: the user, of a scrolled page that turned into blocks and
/// settled once still: "if we can have settings for this please". Settings > Devices > Remote
/// screen has Picture while things move: Sharp, Balanced (the default) or Smooth, and the viewer's
/// top bar changes it for the computer it shows. Each holds frames back while a quarter of the
/// screen or more changes (scrolling, a moved window), so each frame gets the bits of the ones it
/// replaces: up to 15, 30 or 60 a second. Typing and small changes still go out at once.
///
/// CDXC:RemoteScreen 2026-12-22 DECISION: asked "May Balanced go above 30 fps on a fast
/// connection?" (Q2231), the user picked "Yes, up to 60 when there is room": it drops back to 30
/// when the connection is slow, and Sharp and Smooth stay as they are. The helper decides what
/// counts as room (`RateCtl::roomy` in its video.rs).
///
/// CDXC:RemoteScreen 2026-12-22 WHY: the helper runs its own `screen` preset. x264's `ultrafast`
/// (voxl's default) turned scrolled text into blocks: 24 dB on fast scrolled 4K text at 8 Mbit/s
/// and 30 frames, where `superfast` gave 29.6 dB, but `superfast` needs about 20 ms a 4K frame, too
/// long for 60 frames. `screen` is `ultrafast` with the four choices that cost it the text (CABAC,
/// one subpixel step, small intra blocks, the 8x8 transform): 28.9 dB there, and 1.5 to 2 dB above
/// `superfast` at 30 Mbit/s, in about half the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Quality {
    Sharp,
    Balanced,
    Smooth,
}

impl Quality {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "sharp" => Self::Sharp,
            "balanced" => Self::Balanced,
            "smooth" => Self::Smooth,
            _ => return None,
        })
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Sharp => "sharp",
            Self::Balanced => "balanced",
            Self::Smooth => "smooth",
        }
    }

    /// The helper's `--motion-framerate`: the most frames a second while big areas change, 0
    /// for none beyond the stream's own 60.
    pub(crate) fn motion_framerate(self) -> u32 {
        match self {
            Self::Sharp => 15,
            Self::Balanced => 30,
            Self::Smooth => 0,
        }
    }

    /// The helper's `--roomy-motion-framerate`: the same limit while the connection has room to
    /// spare.
    pub(crate) fn roomy_motion_framerate(self) -> u32 {
        match self {
            Self::Sharp => self.motion_framerate(),
            Self::Balanced | Self::Smooth => 0,
        }
    }
}

pub(crate) fn remote_screen_quality(paths: &GxserverPaths) -> Quality {
    crate::shared_settings_file::read_shared_settings(paths)
        .as_ref()
        .and_then(|settings| settings.get(REMOTE_SCREEN_QUALITY_SETTING))
        .and_then(Value::as_str)
        .and_then(Quality::parse)
        .unwrap_or(Quality::Balanced)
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
