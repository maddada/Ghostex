//! Remote screen: watch and control this computer from another computer or a phone. The screen
//! itself is streamed by the separate `ghostex-screen` helper (apps/screen-helper); gxserver
//! starts it, stops it, asks once before a device may use the screen, tracks each viewer's lease and
//! idle timeout, and carries its page and stream through the link the viewer already has.

pub(crate) mod approvals;
mod diagnose;
mod endpoint;
mod gate;
mod helper;
mod lock;
pub(crate) mod mic;
mod permissions;
mod proxy;
mod report;
pub(crate) mod snapshot;
mod state_machine;
mod switch;
mod watch;
pub(crate) mod windows;

pub(crate) use endpoint::{
    device_may_use_screen, handle_remote_screen_http, REMOTE_SCREEN_APPROVE_ENDPOINT,
    REMOTE_SCREEN_ENDPOINTS,
};
pub(crate) use gate::remote_screen_enabled;
pub(crate) use helper::{
    helper_opens_displays_by_id, helper_supports_fn_key, trail as helper_trail,
};
#[cfg(target_os = "linux")]
pub(crate) use lock::is_screen_locked;
pub(crate) use proxy::handle_remote_screen_proxy;
pub(crate) use switch::dispatch as remote_screen_switch;
pub use switch::REMOTE_SCREEN_SWITCH_ENDPOINT;
pub(crate) use watch::{helper_download_changed, note_settings_changed, start_remote_screen_watch};

/// A device was removed from this computer: its saved Allow goes and its open screen closes now.
pub(crate) fn forget_device(paths: &crate::paths::GxserverPaths, device_id: &str) {
    if let Err(error) = approvals::revoke_device(paths, device_id) {
        eprintln!("[gxserver] could not remove a device's Remote screen access: {error}");
    }
    helper::kick_device(device_id);
}

/// How many of its two permissions GhostexScreen lacked when it was last asked. Never asks it.
pub(crate) fn permissions_known_missing() -> Option<usize> {
    let now = permissions::cached()?;
    let given = [now.screen_recording, now.accessibility];
    Some(given.iter().filter(|given| !**given).count())
}

/// Whether somebody uses this computer's screen from another device now (an agent's own screenshots
/// do not count).
pub(crate) fn controlled_now() -> bool {
    helper::current().is_some_and(|session| !session.viewers.is_empty())
}
