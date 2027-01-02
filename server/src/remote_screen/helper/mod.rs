//! The one running `ghostex-screen` helper, multi-viewer leases, per-viewer tickets and idle
//! shutdown.

mod idle_lock;
mod launch;
#[cfg(test)]
#[path = "tests.rs"]
mod lease_tests;
mod leases;
mod live;
mod recovery;
mod session;
mod start;
mod state;

pub(crate) use idle_lock::{
    reap_idle_leases, viewer_last_seen_ms,
    wait_capped_for_viewer_starts_and_take_pending_idle_lock, PENDING_IDLE_LOCK_WAIT_CAP,
};
#[cfg(test)]
pub(crate) use idle_lock::{
    take_pending_idle_lock, wait_for_viewer_starts_and_take_pending_idle_lock,
};
use launch::launch;
#[cfg(test)]
use launch::HELPER_PATH_VARIABLE;
pub(crate) use launch::{
    download_helper_again, fetch_helper, helper_available, helper_binary, helper_download,
    helper_opens_displays_by_id, helper_supports_fn_key, trail, use_logs_dir, wait_for_helper,
    want_helper,
};
pub(crate) use leases::{heartbeat_lease, kick_device, leave_computer_viewers, leave_lease};
pub(crate) use live::{
    live_stats, request_helper, set_session_mic_muted, sync_mic, sync_mic_off_thread,
    sync_policies, sync_quality, sync_sound,
};
pub(super) use recovery::{refresh, waiting};
#[cfg(test)]
use session::ViewerLease;
pub(crate) use session::{
    device_has_lease, device_owns_lease, is_window_scope_locked, resolve_ticket,
    set_active_display, set_active_window, touch_lease, HelperTarget, LeaseSignal, LeaveOutcome,
    ScreenSessionInfo, StartError, StartOptions, TicketTarget, ViewerSessionJoin,
};
use session::{LaunchSpec, RunningHelper};
pub(crate) use start::ensure_for_agent;
pub(super) use start::start_viewer;
pub(crate) use state::{
    active_target, current, last_stop, open_session_epoch, prune_stale_epoch, revoke_count,
    stop_all, stop_problem,
};
#[cfg(test)]
pub(crate) use state::{install_test_device_lease, stop};
use state::{
    lock_live_session, now_ms, prune_stale_epoch_locked, record_stop, running, NEXT_SESSION_ID,
    STARTING,
};
