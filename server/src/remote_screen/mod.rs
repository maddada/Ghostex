//! Remote screen: watch and control this computer from another computer or a phone. The screen
//! itself is streamed by the separate `ghostex-screen` helper (apps/screen-helper); gxserver
//! starts it, stops it, enforces per-device ask-once consent (`view` vs `control`), tracks
//! multi-viewer leases with exclusive control and idle timeouts, and carries its page and stream
//! through the link the viewer already has.

pub(crate) mod approvals;
mod diagnose;
mod endpoint;
mod gate;
mod helper;
mod lock;
pub(crate) mod mic;
mod permissions;
mod proxy;
pub(crate) mod snapshot;
mod state_machine;
mod switch;
mod watch;
pub(crate) mod windows;

pub(crate) use endpoint::{
    device_may_control_with_lease, handle_remote_screen_http, REMOTE_SCREEN_APPROVE_ENDPOINT,
    REMOTE_SCREEN_ENDPOINTS,
};
pub(crate) use gate::remote_screen_enabled;
#[cfg(target_os = "linux")]
pub(crate) use lock::is_screen_locked;
pub(crate) use helper::{
    device_has_control_lease, helper_opens_displays_by_id, helper_supports_fn_key,
};
pub(crate) use proxy::handle_remote_screen_proxy;
pub(crate) use switch::{dispatch as remote_screen_switch, REMOTE_SCREEN_SWITCH_ENDPOINT};
pub(crate) use watch::{note_settings_changed, start_remote_screen_watch};

/// Whether somebody controls this computer's screen from another device now (watching alone does
/// not count).
pub(crate) fn controlled_now() -> bool {
    helper::current().is_some_and(|session| !session.view_only)
}
