//! Remote screen's status: what `/api/remoteScreenStatus` answers and what the
//! `remoteScreenStateChanged` frame carries (server/src/remote_screen/endpoint.rs `status_json`).
//!
//! CDXC:RemoteScreen 2026-12-06 SEE-ALSO: server/src/remote_screen/endpoint.rs (`status_json`,
//! the frame), apps/desktop/src/app/remote_screen_state.rs (the shared-screen bar, the ask-once
//! prompt and the Open screen entries), apps/mobile/app/src/remoteScreen/ (the phone).

use serde::{Deserialize, Deserializer, Serialize};

use crate::event::EventHeader;

pub const REMOTE_SCREEN_STATE_CHANGED_EVENT_TYPE: &str = "remoteScreenStateChanged";

/// What a device may do when it opens this computer's screen.
///
/// Backward compatibility: records and responses from older gxservers omit `accessLevel`, which
/// reads as [`Self::Control`] so pre-existing always-allowed devices keep working. An unknown
/// non-null string value fails closed to [`Self::View`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteScreenAccessLevel {
    /// Watch only: mouse, keyboard, clipboard writes, file upload, display switching and
    /// microphone are refused by the host.
    View,
    /// Watch and control (default for legacy approved records without `accessLevel`).
    #[default]
    Control,
}

impl RemoteScreenAccessLevel {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "view" => Some(Self::View),
            "control" => Some(Self::Control),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Control => "control",
        }
    }

    pub const fn is_view_only(self) -> bool {
        matches!(self, Self::View)
    }

    pub const fn allows_control(self) -> bool {
        matches!(self, Self::Control)
    }

    /// The narrower of two access levels (`View` caps `Control`).
    pub const fn min_level(self, other: Self) -> Self {
        match (self, other) {
            (Self::Control, Self::Control) => Self::Control,
            _ => Self::View,
        }
    }
}

fn deserialize_access_level<'de, D>(deserializer: D) -> Result<RemoteScreenAccessLevel, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(raw) = Option::<String>::deserialize(deserializer)? else {
        return Ok(RemoteScreenAccessLevel::Control);
    };
    Ok(RemoteScreenAccessLevel::parse(&raw).unwrap_or(RemoteScreenAccessLevel::View))
}

fn deserialize_opt_access_level<'de, D>(
    deserializer: D,
) -> Result<Option<RemoteScreenAccessLevel>, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(raw) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    Ok(Some(
        RemoteScreenAccessLevel::parse(&raw).unwrap_or(RemoteScreenAccessLevel::View),
    ))
}

fn deserialize_opt_scope<'de, D>(deserializer: D) -> Result<Option<RemoteScreenScope>, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(value) = Option::<serde_json::Value>::deserialize(deserializer)? else {
        return Ok(None);
    };
    Ok(Some(
        serde_json::from_value(value).unwrap_or(RemoteScreenScope::Unknown),
    ))
}

/// What part of the computer is being shared.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RemoteScreenScope {
    #[serde(rename_all = "camelCase")]
    Display {
        #[serde(default, deserialize_with = "crate::de::lenient_opt_u64")]
        display_id: Option<u64>,
        #[serde(default)]
        name: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Window {
        #[serde(deserialize_with = "crate::de::lenient_u64")]
        window_id: u64,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        app_name: Option<String>,
    },
    #[serde(other)]
    Unknown,
}

/// Virtual microphone backend status (`server/src/remote_screen/mic.rs` `MicDriverStatus`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenMicDriver {
    /// `"macos"`, `"linux"`, or `"windows"`.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub platform: String,
    /// `"ghostex-driver"`, `"pipewire"`, `"virtual-cable"`, or `"none"`.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub backend: String,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub ready: bool,
    pub device_name: Option<String>,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub driver_installed: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub driver_loaded: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub driver_bundled: bool,
    pub installed_version: Option<String>,
    pub bundled_version: Option<String>,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub update_available: bool,
    pub fallback_device: Option<String>,
    pub pipewire_fifo: Option<String>,
    pub install_hint: Option<String>,
    pub setup_url: Option<String>,
}

/// One active viewer's lease on the running remote screen session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenViewerLease {
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub lease_id: String,
    pub device_id: Option<String>,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub device_name: String,
    /// Current effective level (`Control` only while this lease holds the exclusive control lock).
    #[serde(deserialize_with = "deserialize_access_level")]
    pub access_level: RemoteScreenAccessLevel,
    /// Maximum level authorized for this lease (used to tell view-only grants from released control).
    #[serde(deserialize_with = "deserialize_access_level")]
    pub granted_access_level: RemoteScreenAccessLevel,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub has_control: bool,
    #[serde(deserialize_with = "crate::de::lenient_u64")]
    pub started_at_ms: u64,
    #[serde(deserialize_with = "crate::de::lenient_u64")]
    pub expires_at_ms: u64,
}

/// Why the most recent remote screen session ended, so viewers can show an honest receipt instead
/// of guessing why the stream closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteScreenStopReason {
    HostStopped,
    AllViewersLeft,
    IdleTimeout,
    Revoked,
    SharingDisabled,
    HelperExited,
    PermissionRevoked,
    #[serde(other)]
    Other,
}

/// Outcome of locking the host computer on session end or via `/api/remoteScreenLock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteScreenLockStatus {
    NotRequested,
    /// Host triggered the lock and confirmed `is_screen_locked() == true`.
    Locked,
    /// Host was already locked before the lock request ran.
    AlreadyLocked,
    /// Host ran the lock trigger, but `is_screen_locked()` did not confirm lock within the timeout.
    Unknown,
    /// Host could not invoke the OS lock trigger.
    Failed,
    /// Caller was not authorized to lock the host (e.g. a view-only device).
    Denied,
    /// Lock was skipped because another viewer is still actively connected.
    Skipped,
    #[serde(other)]
    Other,
}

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
    #[serde(deserialize_with = "deserialize_access_level")]
    pub requested_access_level: RemoteScreenAccessLevel,
}

/// A device answered with Always allow.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenApprovedDevice {
    pub device_id: String,
    pub device_name: String,
    #[serde(deserialize_with = "crate::de::lenient_u64")]
    pub approved_at_ms: u64,
    #[serde(deserialize_with = "deserialize_access_level")]
    pub access_level: RemoteScreenAccessLevel,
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

    /// What is still off, in words for a person on another computer, which does not know the
    /// Mac's version: both names of the input row (`macos_privacy_names(None)`).
    pub fn missing_words(self) -> Option<&'static str> {
        match (self.screen_recording, self.accessibility) {
            (true, true) => None,
            (false, false) => Some(
                "Screen & System Audio Recording and Accessibility (Device Control and Data Access on macOS 27)",
            ),
            (false, true) => Some("Screen & System Audio Recording"),
            (true, false) => Some("Accessibility (Device Control and Data Access on macOS 27)"),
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

/// The names System Settings > Privacy & Security gives the two rows GhostexScreen needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MacPrivacyNames {
    /// The screen (and its sound) row.
    pub screen_recording: &'static str,
    /// The mouse and keyboard row.
    pub accessibility: &'static str,
}

/// The names of the two rows on a Mac running this major version of macOS; `None` when the
/// version is unknown (another computer's), which names the input row both ways.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: macOS 15 renamed Screen Recording to Screen & System Audio
/// Recording, and macOS 27 renamed Accessibility to Device Control and Data Access (the system's
/// own permission table on 27.3; Jump Desktop's permission page says the same), so steps that said
/// "Privacy & Security > Accessibility" sent people to a row that is no longer there.
pub fn macos_privacy_names(macos_major: Option<u32>) -> MacPrivacyNames {
    match macos_major {
        Some(major) if major >= 27 => MacPrivacyNames {
            screen_recording: "Screen & System Audio Recording",
            accessibility: "Device Control and Data Access",
        },
        Some(major) if major >= 15 => MacPrivacyNames {
            screen_recording: "Screen & System Audio Recording",
            accessibility: "Accessibility",
        },
        Some(_) => MacPrivacyNames {
            screen_recording: "Screen Recording",
            accessibility: "Accessibility",
        },
        None => MacPrivacyNames {
            screen_recording: "Screen & System Audio Recording",
            accessibility: "Accessibility (Device Control and Data Access on macOS 27)",
        },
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
    /// True while the running session currently has no active control holder (view-only).
    pub view_only: Option<bool>,
    /// Effective access level of the running stream (`None` while nothing runs, or from an older
    /// gxserver).
    #[serde(deserialize_with = "deserialize_opt_access_level")]
    pub access_level: Option<RemoteScreenAccessLevel>,
    pub viewer_device_id: Option<String>,
    pub viewer_name: Option<String>,
    /// Lease id, device id and name of the single viewer currently holding exclusive control.
    pub control_holder_lease_id: Option<String>,
    pub control_holder_name: Option<String>,
    /// Number of active viewer leases on the running stream (`0` while not running).
    #[serde(deserialize_with = "crate::de::lenient_u64")]
    pub viewer_count: u64,
    /// Active viewer leases with bounded metadata (never secrets or tickets).
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub viewers: Vec<RemoteScreenViewerLease>,
    /// When the running stream started (the start's `startedAtMs`), so a viewer knows the
    /// `problems` are its stream's.
    #[serde(deserialize_with = "crate::de::lenient_opt_u64")]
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
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub open_permission_guide: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub file_transfer_enabled: bool,
    /// Viewers may hear this computer (absent from a gxserver without sound).
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub sound_enabled: bool,
    /// Explicit clipboard transfer permission (`remoteScreenClipboard`, off by default).
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub clipboard_enabled: bool,
    /// Phone-to-computer virtual microphone permission (`remoteScreenMic`, off by default).
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub mic_enabled: bool,
    /// True while this computer muted the viewer microphone for the current sharing session only
    /// without changing `remoteScreenMic`. Only this computer can undo it.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub mic_muted: bool,
    /// A viewer is currently streaming microphone audio into this computer.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub mic_active: bool,
    /// Virtual microphone backend status (`server/src/remote_screen/mic.rs` `MicDriverStatus`).
    pub mic_driver: Option<RemoteScreenMicDriver>,
    /// Lock this computer automatically when the last remote screen session ends
    /// (`remoteScreenLockOnEnd`, off by default).
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub lock_on_end_enabled: bool,
    /// Idle timeout in seconds before an unwatched helper stops automatically.
    #[serde(deserialize_with = "crate::de::lenient_opt_u64")]
    pub idle_timeout_secs: Option<u64>,
    /// Why the most recent session stopped, and when.
    pub last_stop_reason: Option<RemoteScreenStopReason>,
    /// Active capture scope (whole display or single window).
    #[serde(default, deserialize_with = "deserialize_opt_scope")]
    pub scope: Option<RemoteScreenScope>,
    /// Active single-window capture target ID when capturing a single window.
    pub window_id: Option<u32>,
    /// True when the active stream is locked to a single window and requires an explicit scope
    /// upgrade before showing a full display.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub window_scope_locked: bool,
    /// Host setting (`remoteScreenNotificationTarget`): `"windowOnly"` (default) or
    /// `"fullDisplayZoom"`.
    pub notification_target_mode: Option<String>,
    /// `sharp`, `balanced` or `smooth`: the picture while things move (`remoteScreenQuality`);
    /// `None` from a gxserver without the setting.
    pub quality: Option<String>,
    /// A viewer has its sound on right now.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub listening: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub agent_access_enabled: bool,
    /// True while a background agent helper (screenshot, wait, input, display switch) is running
    /// without a human viewer lease, so the host keeps the shared-screen bar and Stop sharing
    /// button visible without inflating `viewers` or `running`.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub agent_active: bool,
    /// True while an active background agent helper is writable (input or display switch).
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub agent_controlling: bool,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_rows_are_named_as_the_mac_names_them() {
        let names = macos_privacy_names(Some(27));
        assert_eq!(names.screen_recording, "Screen & System Audio Recording");
        assert_eq!(names.accessibility, "Device Control and Data Access");
        let names = macos_privacy_names(Some(26));
        assert_eq!(names.accessibility, "Accessibility");
        let names = macos_privacy_names(Some(14));
        assert_eq!(names.screen_recording, "Screen Recording");
        // Unknown version (another computer's): both names, so either Mac finds the row.
        let names = macos_privacy_names(None);
        assert!(names.accessibility.contains("Accessibility"));
        assert!(names
            .accessibility
            .contains("Device Control and Data Access"));
        let off = RemoteScreenPermissions {
            screen_recording: true,
            accessibility: false,
        };
        assert!(off
            .missing_words()
            .is_some_and(|words| words.contains("Device Control and Data Access")));
    }
    use serde_json::json;

    #[test]
    fn legacy_status_and_approved_devices_default_cleanly() {
        let legacy = json!({
            "enabled": true,
            "helperInstalled": true,
            "running": true,
            "locked": false,
            "viewerDeviceId": "dev-1",
            "viewerName": "Phone",
            "startedAtMs": 1000,
            "platform": "macos",
            "approvedDevices": [
                { "deviceId": "dev-1", "deviceName": "Phone", "approvedAtMs": 500 }
            ],
            "pendingApprovals": [
                { "approvalId": "a1", "deviceId": "dev-2", "deviceName": "iPad", "requestedAtMs": 900, "expiresAtMs": 960 }
            ]
        });
        let status: RemoteScreenStatus = serde_json::from_value(legacy).unwrap();
        assert!(status.enabled);
        assert!(status.running);
        assert_eq!(status.approved_devices.len(), 1);
        assert_eq!(
            status.approved_devices[0].access_level,
            RemoteScreenAccessLevel::Control
        );
        assert_eq!(
            status.pending_approvals[0].requested_access_level,
            RemoteScreenAccessLevel::Control
        );
        assert!(!status.clipboard_enabled);
        assert!(!status.mic_enabled);
        assert!(!status.mic_active);
        assert!(!status.lock_on_end_enabled);
        assert_eq!(status.viewer_count, 0);
        assert!(status.viewers.is_empty());
        assert_eq!(status.scope, None);
        assert!(!status.agent_active);
        assert!(!status.agent_controlling);
    }

    #[test]
    fn unknown_access_level_fails_closed_to_view_and_unknown_variants_survive() {
        let payload = json!({
            "enabled": true,
            "accessLevel": "future-mode",
            "lastStopReason": "someFutureReason",
            "scope": { "kind": "futureKind", "id": 7 },
            "approvedDevices": [
                { "deviceId": "d1", "deviceName": "A", "approvedAtMs": 1, "accessLevel": "view" },
                { "deviceId": "d2", "deviceName": "B", "approvedAtMs": 2, "accessLevel": "bogus" },
                { "deviceId": "d3", "deviceName": "C", "approvedAtMs": 3, "accessLevel": null }
            ]
        });
        let status: RemoteScreenStatus = serde_json::from_value(payload).unwrap();
        assert_eq!(status.access_level, Some(RemoteScreenAccessLevel::View));
        assert_eq!(status.last_stop_reason, Some(RemoteScreenStopReason::Other));
        assert_eq!(status.scope, Some(RemoteScreenScope::Unknown));
        assert_eq!(
            status.approved_devices[0].access_level,
            RemoteScreenAccessLevel::View
        );
        assert_eq!(
            status.approved_devices[1].access_level,
            RemoteScreenAccessLevel::View
        );
        assert_eq!(
            status.approved_devices[2].access_level,
            RemoteScreenAccessLevel::Control
        );
    }

    #[test]
    fn full_status_round_trips_scope_windows_and_leases() {
        let payload = json!({
            "enabled": true,
            "running": true,
            "viewOnly": false,
            "accessLevel": "control",
            "controlHolderLeaseId": "lease-1",
            "controlHolderName": "Phone",
            "viewerCount": 2,
            "viewers": [
                {
                    "leaseId": "lease-1",
                    "deviceId": "dev-1",
                    "deviceName": "Phone",
                    "accessLevel": "control",
                    "grantedAccessLevel": "control",
                    "hasControl": true,
                    "startedAtMs": 1000,
                    "expiresAtMs": 91000
                },
                {
                    "leaseId": "lease-2",
                    "deviceId": "dev-2",
                    "deviceName": "iPad",
                    "accessLevel": "view",
                    "grantedAccessLevel": "view",
                    "hasControl": false,
                    "startedAtMs": 2000,
                    "expiresAtMs": 92000
                }
            ],
            "clipboardEnabled": true,
            "micEnabled": true,
            "micActive": true,
            "micDriver": {
                "platform": "macos",
                "backend": "ghostex-driver",
                "ready": true,
                "deviceName": "Ghostex Microphone",
                "driverInstalled": true,
                "driverLoaded": true,
                "driverBundled": true,
                "installedVersion": "1.0.0",
                "bundledVersion": "1.0.0",
                "updateAvailable": false
            },
            "lockOnEndEnabled": true,
            "idleTimeoutSecs": 90,
            "lastStopReason": "idleTimeout",
            "scope": { "kind": "window", "windowId": 42, "title": "Finder", "appName": "Finder" },
            "windowId": 42,
            "windowScopeLocked": true,
            "notificationTargetMode": "windowOnly",
            "agentActive": true,
            "agentControlling": true
        });
        let status: RemoteScreenStatus = serde_json::from_value(payload).unwrap();
        assert_eq!(status.viewer_count, 2);
        assert_eq!(status.viewers.len(), 2);
        assert!(status.viewers[0].has_control);
        assert!(!status.viewers[1].has_control);
        assert!(status.clipboard_enabled);
        assert!(status.mic_enabled);
        assert!(status.mic_active);
        let driver = status.mic_driver.as_ref().unwrap();
        assert_eq!(driver.backend, "ghostex-driver");
        assert!(driver.ready);
        assert_eq!(driver.device_name.as_deref(), Some("Ghostex Microphone"));
        assert!(status.lock_on_end_enabled);
        assert_eq!(status.idle_timeout_secs, Some(90));
        assert_eq!(
            status.last_stop_reason,
            Some(RemoteScreenStopReason::IdleTimeout)
        );
        assert_eq!(
            status.scope,
            Some(RemoteScreenScope::Window {
                window_id: 42,
                title: Some("Finder".into()),
                app_name: Some("Finder".into()),
            })
        );
        assert_eq!(status.window_id, Some(42));
        assert!(status.window_scope_locked);
        assert_eq!(
            status.notification_target_mode.as_deref(),
            Some("windowOnly")
        );
        assert!(status.agent_active);
        assert!(status.agent_controlling);
    }
}
