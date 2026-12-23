use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths::GxserverPaths;

#[cfg(target_os = "linux")]
use super::linux;
#[cfg(target_os = "macos")]
use super::macos;
#[cfg(windows)]
use super::windows;

/// Shared settings switch: allow viewers to send their microphone to this computer (off by default).
pub(crate) const REMOTE_SCREEN_MIC_SETTING: &str = "remoteScreenMic";

/// HTTP routes registered in `endpoint`.
pub(crate) const REMOTE_SCREEN_MIC_STATUS_ENDPOINT: &str = "/api/remoteScreenMicStatus";
pub(crate) const REMOTE_SCREEN_MIC_INSTALL_ENDPOINT: &str = "/api/remoteScreenMicInstall";
pub(crate) const REMOTE_SCREEN_MIC_RELOAD_ENDPOINT: &str = "/api/remoteScreenMicReload";
pub(crate) const REMOTE_SCREEN_MIC_UNINSTALL_ENDPOINT: &str = "/api/remoteScreenMicUninstall";
/// Owner-only session-scoped mute toggle for the desktop share bar: sends `mic off` to the helper
/// without changing the persisted `remoteScreenMic` setting.
pub(crate) const REMOTE_SCREEN_MIC_MUTE_ENDPOINT: &str = "/api/remoteScreenMicMute";

/// Session-only microphone mute toggled from the desktop share bar; never persisted to settings
/// and automatically cleared when the remote screen session stops.
static SESSION_MUTED: AtomicBool = AtomicBool::new(false);

/// Serializes unit tests that mutate the process-global `SESSION_MUTED` flag across modules.
#[cfg(test)]
pub(crate) static SESSION_MUTE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Helper launch flag (`apps/screen-helper/src/main.rs`).
pub(crate) const HELPER_MIC_FLAG: &str = "--ghostex-mic=";

/// Wire status of this computer's virtual microphone backend, shared with `gx-protocol`.
pub(crate) use ghostex_gx_protocol::remote_screen::RemoteScreenMicDriver as MicDriverStatus;

/// Result of an install, reload, or uninstall request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MicActionOutcome {
    /// `"installed"` | `"reloaded"` | `"reloadNeeded"` | `"uninstalled"` | `"cancelled"` | `"unsupported"` | `"failed"`
    pub outcome: String,
    pub message: String,
    pub status: MicDriverStatus,
}

/// Reads `remoteScreenMic` fresh from shared settings (defaults to `false`).
pub(crate) fn mic_enabled(paths: &GxserverPaths) -> bool {
    crate::shared_settings_file::read_shared_settings(paths)
        .as_ref()
        .and_then(|settings| settings.get(REMOTE_SCREEN_MIC_SETTING))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Returns whether the host muted the phone microphone for the current sharing session only
/// (desktop share bar Mute button). Never modifies the persisted `remoteScreenMic` setting.
pub(crate) fn session_muted() -> bool {
    SESSION_MUTED.load(Ordering::Acquire)
}

/// Sets or clears the session-only microphone mute; returns `true` if the state changed.
/// Callers should sync stdin (`helper_stdin_sync_lines`) and broadcast `remoteScreenStateChanged`
/// whenever this returns `true`.
pub(crate) fn set_session_muted(muted: bool) -> bool {
    SESSION_MUTED.swap(muted, Ordering::AcqRel) != muted
}

/// Clears session-only mute so a subsequent session starts with the user's saved setting.
pub(crate) fn reset_session_mute() {
    SESSION_MUTED.store(false, Ordering::Release);
}

/// Launch flags for `ghostex-screen` (`helper`). On Linux, brings up the userspace PipeWire
/// source on demand when `remoteScreenMic` is enabled.
pub(crate) fn helper_start_args(paths: &GxserverPaths) -> Vec<String> {
    let setting_on = mic_enabled(paths);
    let effective = setting_on && !session_muted();
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut args = vec![format!("{HELPER_MIC_FLAG}{effective}")];
    #[cfg(target_os = "linux")]
    if setting_on {
        if let Ok(fifo) = linux::ensure_pipe_source(paths) {
            args.push(format!("--microphone-fifo={}", fifo.display()));
        }
    }
    args
}

/// Stdin control lines to synchronize a running `ghostex-screen` helper when settings or the
/// session-only mute toggle change.
pub(crate) fn helper_stdin_sync_lines(paths: &GxserverPaths) -> Vec<String> {
    let setting_on = mic_enabled(paths);
    let effective = setting_on && !session_muted();
    let mut lines = Vec::new();
    if effective {
        #[cfg(target_os = "linux")]
        if let Ok(fifo) = linux::ensure_pipe_source(paths) {
            lines.push(format!("mic-fifo {}\n", fifo.display()));
        }
        lines.push("mic on\n".to_string());
    } else {
        lines.push("mic off\n".to_string());
        // Only tear down the Linux PipeWire source when the setting itself is turned off,
        // not during a temporary session-only mute (so unmuting in-session resumes cleanly).
        #[cfg(target_os = "linux")]
        if !setting_on {
            linux::cleanup_pipe_source(paths);
        }
    }
    lines
}

/// Cleans up session-only mute and any managed per-session virtual microphone resource when sharing
/// genuinely stops (last viewer left, stop all, idle timeout, or helper exit).
pub(crate) fn on_helper_stopped(paths: &GxserverPaths) {
    reset_session_mute();
    #[cfg(target_os = "linux")]
    linux::cleanup_pipe_source(paths);
    #[cfg(not(target_os = "linux"))]
    let _ = paths;
}

/// Inspects the current platform's virtual microphone driver / source status without prompting.
pub(crate) fn status(paths: &GxserverPaths) -> MicDriverStatus {
    #[cfg(target_os = "macos")]
    {
        let _ = paths;
        macos::status()
    }
    #[cfg(target_os = "linux")]
    {
        linux::status(paths)
    }
    #[cfg(windows)]
    {
        let _ = paths;
        windows::status()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = paths;
        MicDriverStatus {
            platform: std::env::consts::OS.to_string(),
            backend: "none".to_string(),
            install_hint: Some("Virtual microphone is not supported on this platform.".into()),
            ..Default::default()
        }
    }
}

/// Installs or sets up this platform's virtual microphone (interactive user approval on macOS;
/// userspace PipeWire module load on Linux; guided check on Windows).
pub(crate) fn install(paths: &GxserverPaths) -> MicActionOutcome {
    #[cfg(target_os = "macos")]
    {
        let _ = paths;
        macos::install()
    }
    #[cfg(target_os = "linux")]
    {
        linux::install(paths)
    }
    #[cfg(windows)]
    {
        let _ = paths;
        windows::install()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        MicActionOutcome {
            outcome: "unsupported".into(),
            message: "Virtual microphone installation is not supported on this platform.".into(),
            status: status(paths),
        }
    }
}

/// Reloads Core Audio on macOS so an already-installed driver loads without reinstalling.
pub(crate) fn reload(paths: &GxserverPaths) -> MicActionOutcome {
    #[cfg(target_os = "macos")]
    {
        let _ = paths;
        macos::reload()
    }
    #[cfg(target_os = "linux")]
    {
        linux::install(paths)
    }
    #[cfg(windows)]
    {
        let _ = paths;
        windows::install()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        MicActionOutcome {
            outcome: "unsupported".into(),
            message: "Virtual microphone reload is not supported on this platform.".into(),
            status: status(paths),
        }
    }
}

/// Removes the managed virtual microphone driver / PipeWire module.
pub(crate) fn uninstall(paths: &GxserverPaths) -> MicActionOutcome {
    #[cfg(target_os = "macos")]
    {
        let _ = paths;
        macos::uninstall()
    }
    #[cfg(target_os = "linux")]
    {
        linux::uninstall(paths)
    }
    #[cfg(windows)]
    {
        let _ = paths;
        windows::uninstall()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        MicActionOutcome {
            outcome: "unsupported".into(),
            message: "Virtual microphone removal is not supported on this platform.".into(),
            status: status(paths),
        }
    }
}
