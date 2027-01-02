//! When and why a paired phone's event socket ended, written to the gxserver log.
//!
//! CDXC:RemoteMachines 2026-12-04 WHY:
//! An iPhone kept showing "Couldn't reach" while the computer's log said nothing between one Easy Connect link and the
//! next hours later (issue #1163): a phone that vanishes from the network leaves its socket open here, because nothing
//! is sent that would fail and sshd forwards no close. A paired phone's socket (the one that names its device) is now
//! pinged every 30 s, closed after two minutes without a word from the phone, and its end is logged with the stream,
//! how long it lived, how long the phone had been silent and why it ended. The phone's WebSocket answers pings by
//! itself on every app version, so no phone needs an update. Sockets opened with the main token (older phones, the
//! desktop) are not pinged. A cut, a failed write, an overflow or the silence is a warning, written whatever the
//! diagnostics switches say; a close the phone asked for is routine (`gxserver.requests`).

use std::time::{Duration, Instant};

use serde_json::json;

use super::ws::EventStreamMode;
use super::AppState;
use crate::logging::{DiagnosticLogScenario, GxserverLogInput, LogLevel};

/// How often a paired phone's socket is pinged.
pub(crate) const PHONE_PING_EVERY: Duration = Duration::from_secs(30);
/// How long a paired phone's socket may stay silent (no pong, no message) before it is closed.
pub(crate) const PHONE_SILENT_LIMIT: Duration = Duration::from_secs(120);

/// Why a phone's socket ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PhoneLinkEnd {
    /// The phone sent a close frame.
    ClosedByPhone,
    /// The connection ended without a close frame, or reading failed (`error`).
    Cut { error: Option<String> },
    /// Writing to the phone failed.
    SendFailed,
    /// The phone answered nothing for `PHONE_SILENT_LIMIT`.
    NoAnswer,
    /// The phone fell behind the events sent to it.
    Overflow,
    /// The phone was unpaired.
    Revoked,
    /// The phone sent a message this socket refused.
    Refused,
}

impl PhoneLinkEnd {
    fn reason(&self) -> &'static str {
        match self {
            Self::ClosedByPhone => "closedByPhone",
            Self::Cut { .. } => "cut",
            Self::SendFailed => "sendFailed",
            Self::NoAnswer => "noAnswer",
            Self::Overflow => "overflow",
            Self::Revoked => "revoked",
            Self::Refused => "refused",
        }
    }

    fn routine(&self) -> bool {
        matches!(self, Self::ClosedByPhone | Self::Revoked)
    }
}

pub(crate) fn stream_name(mode: EventStreamMode) -> &'static str {
    match mode {
        EventStreamMode::Full => "full",
        EventStreamMode::SessionChat => "sessionChat",
        EventStreamMode::Notifications => "notifications",
        EventStreamMode::SessionsList => "sessionsList",
        EventStreamMode::Freefall => "freefall",
    }
}

/// One `phoneLink` line for a paired phone's socket that ended.
pub(crate) fn record_phone_link_end(
    state: &AppState,
    device_id: &str,
    mode: EventStreamMode,
    end: &PhoneLinkEnd,
    opened_at: Instant,
    last_heard_at: Instant,
) {
    let now = Instant::now();
    let device: String = device_id.chars().take(8).collect();
    let entry = GxserverLogInput {
        level: if end.routine() {
            LogLevel::Info
        } else {
            LogLevel::Warn
        },
        event: "phoneLink".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: Some(now.saturating_duration_since(opened_at).as_millis()),
        error: match end {
            PhoneLinkEnd::Cut { error } => error.clone(),
            _ => None,
        },
        details: Some(json!({
            "phase": "ended",
            "reason": end.reason(),
            "stream": stream_name(mode),
            "device": device,
            "silentMs": now.saturating_duration_since(last_heard_at).as_millis() as u64,
        })),
    };
    let _ = if end.routine() {
        state
            .logger
            .log_routine(DiagnosticLogScenario::ApiRequests, entry)
    } else {
        state.logger.log(entry)
    };
}
