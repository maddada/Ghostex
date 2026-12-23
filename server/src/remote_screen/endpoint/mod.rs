//! Remote screen HTTP endpoints, split by concern.

mod access;
mod agent;
mod approvals;
mod leases;
mod microphone;
mod refusal;
mod router;
mod start;
mod status;
#[cfg(test)]
mod tests;

pub(crate) use access::device_may_control_with_lease;
use access::{
    caller_lease_owner, device_may_control, may_answer_screen_request, may_manage_screen,
    record_audit,
};
pub(in crate::remote_screen) use leases::audit_lock_outcome;
pub(in crate::remote_screen) use microphone::{cached_mic_driver, refresh_mic_driver_cache};
use refusal::{
    non_empty_str, parse_epoch, parse_optional_access_level, require_sharing_strict, EndpointReply,
    EndpointResult, Refusal,
};
pub(crate) use router::{
    handle_remote_screen_http, REMOTE_SCREEN_APPROVE_ENDPOINT, REMOTE_SCREEN_ENDPOINTS,
};
#[cfg(test)]
pub(in crate::remote_screen) use router::{
    REMOTE_SCREEN_CONTROL_ENDPOINT, REMOTE_SCREEN_DISPLAYS_ENDPOINT,
    REMOTE_SCREEN_HEARTBEAT_ENDPOINT, REMOTE_SCREEN_INPUT_ENDPOINT, REMOTE_SCREEN_LEAVE_ENDPOINT,
    REMOTE_SCREEN_LOCK_ENDPOINT, REMOTE_SCREEN_REVOKE_ENDPOINT, REMOTE_SCREEN_SCREENSHOT_ENDPOINT,
    REMOTE_SCREEN_START_ENDPOINT, REMOTE_SCREEN_STOP_ENDPOINT, REMOTE_SCREEN_WAIT_ENDPOINT,
};
pub(in crate::remote_screen) use status::{broadcast_screen, broadcast_state_changed, status_json};
