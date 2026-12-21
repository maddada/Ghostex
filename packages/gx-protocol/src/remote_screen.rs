//! Remote screen's status: what `/api/remoteScreenStatus` answers and what the
//! `remoteScreenStateChanged` frame carries (server/src/remote_screen/endpoint.rs `status_json`).
//!
//! CDXC:RemoteScreen 2026-12-06 SEE-ALSO: server/src/remote_screen/endpoint.rs (`status_json`,
//! the frame), apps/desktop/src/app/remote_screen_state.rs (the shared-screen bar, the ask-once
//! prompt and the Open screen entries), apps/mobile/app/src/remoteScreen/ (the phone).

use serde::{Deserialize, Serialize};

use crate::event::EventHeader;

pub const REMOTE_SCREEN_STATE_CHANGED_EVENT_TYPE: &str = "remoteScreenStateChanged";

/// A device that asked to see this computer's screen and waits for the ask-once answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenPendingApproval {
    pub approval_id: String,
    pub device_id: String,
    pub device_name: String,
    #[serde(deserialize_with = "crate::de::lenient_u64")]
    pub requested_at_ms: u64,
    #[serde(deserialize_with = "crate::de::lenient_u64")]
    pub expires_at_ms: u64,
}

/// A device answered with Always allow.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenApprovedDevice {
    pub device_id: String,
    pub device_name: String,
    #[serde(deserialize_with = "crate::de::lenient_u64")]
    pub approved_at_ms: u64,
}

/// What macOS lets the screen helper (GhostexScreen) do on that Mac.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenPermissions {
    /// Viewers can see the screen.
    pub screen_recording: bool,
    /// Viewers can use the mouse and keyboard.
    pub accessibility: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenPermission {
    Recording,
    Accessibility,
}

impl RemoteScreenPermissions {
    /// CDXC:RemoteScreen 2026-12-20 DECISION: the Mac guide and the waiting
    /// viewer follow the same order, skipping either grant already on.
    pub fn next_missing(self) -> Option<ScreenPermission> {
        match (self.screen_recording, self.accessibility) {
            (false, _) => Some(ScreenPermission::Recording),
            (true, false) => Some(ScreenPermission::Accessibility),
            (true, true) => None,
        }
    }

    pub fn all_on(self) -> bool {
        self.next_missing().is_none()
    }

    /// What is still off, in words for a person, as System Settings names it since macOS 15 (one
    /// switch covers the screen and its sound).
    pub fn missing_words(self) -> Option<&'static str> {
        match (self.screen_recording, self.accessibility) {
            (true, true) => None,
            (false, false) => Some("Screen & System Audio Recording and Accessibility"),
            (false, true) => Some("Screen & System Audio Recording"),
            (true, false) => Some("Accessibility"),
        }
    }

    /// The line another computer shows beside Open screen while something is off.
    pub fn hint(self, name: &str) -> Option<String> {
        let missing = self.missing_words()?;
        let effect = if self.screen_recording {
            "you can see it but not control it"
        } else {
            "you can't see its screen"
        };
        Some(format!(
            "{name} still needs {missing} turned on for GhostexScreen, in System Settings > Privacy & Security on {name}. Until then {effect}."
        ))
    }
}

/// Why a screen works only in part (watch without control), with the computer's own steps
/// (server/src/remote_screen/diagnose.rs `Problem::json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenProblem {
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub code: String,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub blocking: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub title: String,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub steps: String,
    pub fix_steps: Option<String>,
}

/// One computer's Remote screen status. Every field is optional on the wire, so an older or newer
/// gxserver's answer still reads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenStatus {
    /// The computer's `remoteScreenEnabled` switch (off by default).
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub enabled: bool,
    /// Monotonic sharing epoch from the host (`switch_offs` generation), fencing stale approval
    /// answers and retry buffers across off/on cycles. `None` from an older gxserver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing_epoch: Option<u64>,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub helper_installed: bool,
    /// Someone sees the screen right now.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub running: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub locked: bool,
    pub viewer_device_id: Option<String>,
    pub viewer_name: Option<String>,
    /// When the running stream started (the start's `startedAtMs`), so a viewer knows the
    /// `problems` are its stream's.
    pub started_at_ms: Option<u64>,
    /// What works only in part on the running stream now; `None` while nothing runs, or from a
    /// gxserver that doesn't say.
    pub problems: Option<Vec<RemoteScreenProblem>>,
    /// `macos`, `windows`, `linux-wayland-wlroots`, `linux-wayland-portal` or `linux-x11`.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub platform: String,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub portal_token_saved: bool,
    /// macOS only, from a gxserver new enough to check: GhostexScreen's Screen Recording and
    /// Accessibility (server/src/remote_screen/permissions.rs).
    pub permissions: Option<RemoteScreenPermissions>,
    /// One-shot event for the host Mac only. Never set on a status read.
    pub open_permission_guide: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub file_transfer_enabled: bool,
    /// Viewers may hear this computer (absent from a gxserver without sound).
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub sound_enabled: bool,
    /// `sharp`, `balanced` or `smooth`: the picture while things move (`remoteScreenQuality`);
    /// `None` from a gxserver without the setting.
    pub quality: Option<String>,
    /// A viewer has its sound on right now.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub listening: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub agent_access_enabled: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub approved_devices: Vec<RemoteScreenApprovedDevice>,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub pending_approvals: Vec<RemoteScreenPendingApproval>,
}

/// `remoteScreenStateChanged`: the status after a start, a stop, an answer, a switch or a lock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteScreenStateChangedFrame {
    #[serde(flatten)]
    pub header: EventHeader,
    #[serde(flatten)]
    pub status: RemoteScreenStatus,
}
