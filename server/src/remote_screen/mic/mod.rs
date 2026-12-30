//! Virtual microphone management for Remote screen (phone microphone -> computer microphone).

pub(crate) mod input_route;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod signature;
mod status;
pub(crate) mod voice_shortcuts;
#[cfg(windows)]
mod windows;

/// Whether the driver's folder is on this Mac; its signature isn't checked.
pub(crate) fn installed_on_this_mac() -> bool {
    cfg!(target_os = "macos") && std::path::Path::new(signature::MACOS_DRIVER_INSTALL_PATH).exists()
}

#[cfg(test)]
pub(crate) use status::SESSION_MUTE_TEST_LOCK;
pub(crate) use status::{
    helper_start_args, helper_stdin_sync_lines, install, mic_enabled, on_helper_stopped, reload,
    reset_session_mute, session_muted, set_session_muted, status, uninstall, MicActionOutcome,
    MicDriverStatus, REMOTE_SCREEN_MIC_INSTALL_ENDPOINT, REMOTE_SCREEN_MIC_MUTE_ENDPOINT,
    REMOTE_SCREEN_MIC_RELOAD_ENDPOINT, REMOTE_SCREEN_MIC_STATUS_ENDPOINT,
    REMOTE_SCREEN_MIC_UNINSTALL_ENDPOINT,
};
