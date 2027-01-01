//! Remote screen settings gates, platform info, and Linux portal restore-token management.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::paths::GxserverPaths;

/// The master switch in the shared settings file: off until somebody turns it on, or until another
/// of the user's computers connects (`switch.rs`, `byDefault`).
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
/// Clipboard on phones: a paired phone may copy from and paste to this computer (off by default;
/// computers always may).
pub(crate) const REMOTE_SCREEN_CLIPBOARD_SETTING: &str = "remoteScreenClipboard";
/// For computers; [`REMOTE_SCREEN_CLIPBOARD_SETTING`] is for phones.
pub(crate) const REMOTE_SCREEN_SHARE_CLIPBOARD_SETTING: &str = "remoteScreenShareClipboard";
/// Allow a viewer to send microphone audio into this computer's virtual microphone (off by default).
pub(crate) const REMOTE_SCREEN_MIC_SETTING: &str = "remoteScreenMic";
/// Lock this computer automatically when the last remote screen session ends (off by default).
pub(crate) const REMOTE_SCREEN_LOCK_ON_END_SETTING: &str = "remoteScreenLockOnEnd";
/// Fixed idle timeout in seconds before an unwatched helper stops automatically.
pub(crate) const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 90;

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

/// Checked variant of [`remote_screen_enabled`] that returns `Err` when the settings file cannot
/// be read, so callers keeping a live session alive never mistake a transient read error for the
/// switch being turned off.
pub(crate) fn remote_screen_enabled_checked(paths: &GxserverPaths) -> std::io::Result<bool> {
    let settings = crate::shared_settings_file::read_shared_settings_checked(paths)?;
    Ok(settings
        .as_ref()
        .and_then(|s| s.get(REMOTE_SCREEN_SETTING))
        .and_then(Value::as_bool)
        .unwrap_or(false))
}

/// Says that somebody turned the switch on or off here once. It has a file of its own because the
/// settings file can lose an "off": a damaged one starts on defaults or on an older copy.
fn chosen_mark(paths: &GxserverPaths) -> std::path::PathBuf {
    paths.root_dir.join("remote-screen-chosen")
}

/// Nobody has turned the switch on or off yet. A file that can't be read answers `false`, so what
/// may be an "off" is never taken for "not chosen". Looked at with every status, on every change and
/// at each start, so the mark is there from the first choice on.
pub(crate) fn remote_screen_never_chosen(paths: &GxserverPaths) -> bool {
    let mark = chosen_mark(paths);
    if !matches!(mark.try_exists(), Ok(false)) {
        return false;
    }
    let Ok(settings) = crate::shared_settings_file::read_shared_settings_checked(paths) else {
        return false;
    };
    // How often it was switched off is counted beside the settings, so that says it too.
    let Ok(offs) = super::approvals::generation_checked(paths) else {
        return false;
    };
    let chosen = offs > 0
        || settings
            .as_ref()
            .is_some_and(|settings| settings.get(REMOTE_SCREEN_SETTING).is_some());
    if chosen {
        // Not written now: the next look tries again.
        let _ = std::fs::write(&mark, "");
    }
    !chosen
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

/// Raw `remoteScreenClipboard` setting from disk (`None` when the user has never explicitly saved
/// it).
pub(crate) fn remote_screen_clipboard_setting(paths: &GxserverPaths) -> Option<bool> {
    crate::shared_settings_file::read_shared_settings(paths)
        .as_ref()
        .and_then(|settings| settings.get(REMOTE_SCREEN_CLIPBOARD_SETTING))
        .and_then(Value::as_bool)
}

/// Whether this computer shares its clipboard with a computer that views it (`remoteScreenShareClipboard`).
pub(crate) fn remote_screen_shares_clipboard(paths: &GxserverPaths) -> bool {
    read_bool_setting(paths, REMOTE_SCREEN_SHARE_CLIPBOARD_SETTING, true)
}

pub(crate) fn remote_screen_clipboard_enabled(paths: &GxserverPaths) -> bool {
    remote_screen_clipboard_setting(paths).unwrap_or(false)
}

pub(crate) fn remote_screen_mic_enabled(paths: &GxserverPaths) -> bool {
    read_bool_setting(paths, REMOTE_SCREEN_MIC_SETTING, false)
}

pub(crate) fn remote_screen_lock_on_end_enabled(paths: &GxserverPaths) -> bool {
    read_bool_setting(paths, REMOTE_SCREEN_LOCK_ON_END_SETTING, false)
}

pub(crate) fn remote_screen_idle_timeout_secs(_paths: &GxserverPaths) -> u64 {
    DEFAULT_IDLE_TIMEOUT_SECS
}

pub(crate) fn remote_screen_idle_timeout(_paths: &GxserverPaths) -> Duration {
    Duration::from_secs(DEFAULT_IDLE_TIMEOUT_SECS)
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
/// counts as room (`ClientLinkCtl::roomy` in its hub.rs).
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

/// This Mac's macOS version, such as `27.3` (`kern.osproductversion`); `None` elsewhere.
pub(crate) fn macos_product_version() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut buffer = [0u8; 64];
        let mut size = buffer.len();
        // SAFETY: sysctlbyname writes at most `size` bytes into the buffer and the new size back.
        let status = unsafe {
            libc::sysctlbyname(
                c"kern.osproductversion".as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if status != 0 {
            return None;
        }
        let text = std::str::from_utf8(&buffer[..size.min(buffer.len())]).ok()?;
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// `macos_product_version` for the names of this Mac's privacy rows.
pub(crate) fn macos_version() -> Option<ghostex_gx_protocol::remote_screen::MacosVersion> {
    ghostex_gx_protocol::remote_screen::MacosVersion::parse(&macos_product_version()?)
}

/// Keep the screen from locking (Settings > Power & Sleep > Power, `keepAwakeScreenUnlocked`): the
/// phone's locked card suggests it only while it is off, since it stops only a lock by itself.
pub(crate) fn keeps_screen_unlocked(paths: &GxserverPaths) -> bool {
    read_bool_setting(paths, "keepAwakeScreenUnlocked", false)
}

/// Whether Keep Awake can keep a display for Remote screen with the lid closed: Prevent lid-close
/// sleep (off unless turned on) and Keep Remote screen available with the lid closed (on unless
/// turned off), both in Settings > Power & Sleep > Power User Flags.
pub(crate) fn closed_lid_mode(paths: &GxserverPaths) -> super::diagnose::ClosedLidMode {
    use super::diagnose::ClosedLidMode;
    if !read_bool_setting(paths, "keepAwakePreventLidSleep", false) {
        ClosedLidMode::Off
    } else if !read_bool_setting(paths, "keepAwakeRemoteDisplay", true) {
        ClosedLidMode::NoDisplayHold
    } else {
        ClosedLidMode::On
    }
}

/// Reads the environment the helper sees: gxserver's own display, else the desktop session's.
#[cfg(target_os = "linux")]
fn desktop_var() -> impl Fn(&str) -> String {
    let overrides = crate::platform::linux_desktop_env::desktop_display_overrides();
    move |key| {
        overrides
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
            .or_else(|| std::env::var(key).ok())
            .unwrap_or_default()
    }
}

/// The desktop being shared, for a problem's report: `sway (Wayland)`.
#[cfg(target_os = "linux")]
pub(crate) fn desktop_label() -> String {
    let var = desktop_var();
    let desktop = var("XDG_CURRENT_DESKTOP");
    let desktop = if desktop.is_empty() {
        "unknown"
    } else {
        &desktop
    };
    let session = if !var("WAYLAND_DISPLAY").is_empty() {
        "Wayland"
    } else if !var("DISPLAY").is_empty() {
        "X11"
    } else {
        "no display found"
    };
    format!("{desktop} ({session})")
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
        let var = desktop_var();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_default_stays_on_between_computers_and_off_for_phones() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        let settings_path = crate::shared_settings_file::shared_settings_path(&paths);

        // Unset: computers keep clipboard on, phones stay off by default.
        std::fs::write(&settings_path, r#"{"remoteScreenEnabled":true}"#).unwrap();
        assert_eq!(remote_screen_clipboard_setting(&paths), None);
        assert!(!remote_screen_clipboard_enabled(&paths));

        // Explicitly off: both computers and phones are blocked.
        std::fs::write(
            &settings_path,
            r#"{"remoteScreenEnabled":true,"remoteScreenClipboard":false}"#,
        )
        .unwrap();
        assert_eq!(remote_screen_clipboard_setting(&paths), Some(false));

        // Explicitly on: both computers and phones are allowed.
        std::fs::write(
            &settings_path,
            r#"{"remoteScreenEnabled":true,"remoteScreenClipboard":true}"#,
        )
        .unwrap();
        assert_eq!(remote_screen_clipboard_setting(&paths), Some(true));
    }

    #[cfg(unix)]
    #[test]
    fn remote_screen_enabled_checked_distinguishes_missing_off_and_unreadable() {
        use std::os::unix::fs::PermissionsExt as _;

        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        let settings_path = crate::shared_settings_file::shared_settings_path(&paths);

        // Missing file -> Ok(false).
        assert_eq!(remote_screen_enabled_checked(&paths).unwrap(), false);

        // Explicitly enabled -> Ok(true).
        std::fs::write(&settings_path, r#"{"remoteScreenEnabled":true}"#).unwrap();
        assert_eq!(remote_screen_enabled_checked(&paths).unwrap(), true);

        // Temporarily unreadable -> Err (must NOT report Ok(false)).
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let refused = remote_screen_enabled_checked(&paths);
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(refused.is_err());
    }

    /// The computer that connects turns Remote screen on only while nobody chose: an "off", and a
    /// file it can't read, must never count as that.
    #[cfg(unix)]
    #[test]
    fn an_off_somebody_chose_is_never_taken_for_not_chosen() {
        use std::os::unix::fs::PermissionsExt as _;

        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        std::fs::create_dir_all(&paths.root_dir).unwrap();
        let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
        assert!(remote_screen_never_chosen(&paths));
        for (saved, never) in [
            (r#"{"remoteScreenQuality":"sharp"}"#, true),
            (r#"{"remoteScreenEnabled":false}"#, false),
            (r#"{"remoteScreenEnabled":true}"#, false),
        ] {
            std::fs::write(&settings_path, saved).unwrap();
            let _ = std::fs::remove_file(chosen_mark(&paths));
            assert_eq!(remote_screen_never_chosen(&paths), never, "{saved}");
        }
        // The file lost the choice (it was damaged, or an older copy came back).
        std::fs::write(&settings_path, "{}").unwrap();
        assert!(!remote_screen_never_chosen(&paths));
        std::fs::remove_file(chosen_mark(&paths)).unwrap();
        assert!(remote_screen_never_chosen(&paths));
        // An "off" is counted in a file of its own as it is saved, also where it was never on: nobody
        // looked before the settings file lost it.
        let offs = settings_path.with_file_name("native-sidebar-settings.json.offs");
        let off = br#"{"remoteScreenEnabled":false}"#;
        ghostex_paths::settings_file::save(&settings_path, off).unwrap();
        std::fs::write(&settings_path, "{}").unwrap();
        assert!(!remote_screen_never_chosen(&paths));
        std::fs::remove_file(&offs).unwrap();
        std::fs::remove_file(chosen_mark(&paths)).unwrap();
        std::fs::write(&settings_path, r#"{"remoteScreenEnabled":false}"#).unwrap();
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable = remote_screen_never_chosen(&paths);
        std::fs::set_permissions(&settings_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!unreadable);
    }
}
