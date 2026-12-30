//! Remote screen's status: what `/api/remoteScreenStatus` answers and what the
//! `remoteScreenStateChanged` frame carries (server/src/remote_screen/endpoint.rs `status_json`).
//!
//! CDXC:RemoteScreen 2026-12-06 SEE-ALSO: server/src/remote_screen/endpoint.rs (`status_json`,
//! the frame), apps/desktop/src/app/remote_screen_state.rs (the shared-screen bar, the ask-once
//! prompt and the Open screen entries), apps/mobile/app/src/remoteScreen/ (the phone).

use serde::{Deserialize, Deserializer, Serialize};

use crate::download_failure::DownloadFailureReason;
use crate::event::EventHeader;

pub const REMOTE_SCREEN_STATE_CHANGED_EVENT_TYPE: &str = "remoteScreenStateChanged";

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
    /// Caller may not lock the host (sharing is off).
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

    /// The rows that are still off, as a Mac with this macOS names them.
    pub fn missing_rows(self, macos: Option<MacosVersion>) -> Vec<&'static str> {
        let names = macos_privacy_names(macos);
        [
            (self.screen_recording, names.screen_recording),
            (self.accessibility, names.accessibility),
        ]
        .into_iter()
        .filter_map(|(on, name)| (!on).then_some(name))
        .collect()
    }
}

/// A Mac's macOS version, as far as the names of its privacy rows depend on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MacosVersion {
    pub major: u32,
    /// `None` when a Ghostex that knows only the major part said it.
    pub minor: Option<u32>,
}

impl MacosVersion {
    /// Reads macOS's own spelling, such as `27.3` or `27.2.1`.
    pub fn parse(version: &str) -> Option<Self> {
        let mut parts = version.trim().split('.');
        Some(Self {
            major: parts.next()?.parse().ok()?,
            minor: parts.next().and_then(|minor| minor.parse().ok()),
        })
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

/// The names of the two rows on a Mac running this macOS; without a version (another computer's
/// that doesn't say) the input row has every name it can have there.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: macOS 15 renamed Screen Recording to Screen & System Audio
/// Recording, and macOS 27 renamed Accessibility to Device Control and Data Access, so steps that
/// said "Privacy & Security > Accessibility" sent people to a row that is no longer there. macOS
/// 27.3 split that row (its release notes, support.apple.com/149699): apps that control the Mac are
/// under System & App Protection Override, and Accessibility is only for assistive technologies
/// with Apple's entitlement, which neither Ghostex nor GhostexScreen has.
pub fn macos_privacy_names(macos: Option<MacosVersion>) -> MacPrivacyNames {
    let screen_recording = match macos {
        Some(MacosVersion { major: ..15, .. }) => "Screen Recording",
        _ => "Screen & System Audio Recording",
    };
    let accessibility = match macos.map(|macos| (macos.major, macos.minor)) {
        Some((..27, _)) => "Accessibility",
        Some((27, Some(..3))) => "Device Control and Data Access",
        Some((27, None)) => {
            "Device Control and Data Access (System & App Protection Override since macOS 27.3)"
        }
        Some(_) => "System & App Protection Override",
        None => {
            "Accessibility (Device Control and Data Access on macOS 27, System & App Protection Override since 27.3)"
        }
    };
    MacPrivacyNames {
        screen_recording,
        accessibility,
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

/// The screen helper's download, while a computer has none to use yet (it arrives the first time
/// Remote screen is used there; server/src/first_use.rs).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenHelperDownload {
    /// `waiting` (it starts when Remote screen is turned on or opened), `downloading`,
    /// `installing` or `failed`.
    pub phase: String,
    /// While it downloads.
    pub percent: Option<u8>,
    pub size_bytes: Option<u64>,
    /// Why it failed (`DownloadFailureReason::code`).
    pub reason: Option<String>,
}

impl RemoteScreenHelperDownload {
    /// One line about it, for that computer's Settings and a viewer's checklist.
    pub fn line(&self, computer: &str) -> String {
        match self.phase.as_str() {
            "downloading" => format!(
                "The screen sharing part is loading on {computer} ({}%).",
                self.percent.unwrap_or(0)
            ),
            "installing" => format!("The screen sharing part is loading on {computer}."),
            "failed" => format!(
                "The screen sharing part didn't download on {computer}. {}",
                DownloadFailureReason::from_code(self.reason.as_deref()).sentence_without_details()
            ),
            _ => format!(
                "The screen sharing part loads on {computer} the first time its screen is opened."
            ),
        }
    }
}

/// One computer's Remote screen status. Every field is optional on the wire, so an older or newer
/// gxserver's answer still reads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteScreenStatus {
    /// The computer's `remoteScreenEnabled` switch.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub enabled: bool,
    /// Nobody has turned that switch on or off there yet, so the desktop that connects turns it on
    /// (server/src/remote_screen/switch.rs, `byDefault`). `false` from an older gxserver.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub never_chosen: bool,
    /// Monotonic sharing epoch from the host (`switch_offs` generation), fencing stale approval
    /// answers and retry buffers across off/on cycles. `None` from an older gxserver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing_epoch: Option<u64>,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub helper_installed: bool,
    /// Set while the helper is still to come; `None` once it is there, and from an older gxserver.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub helper_download: Option<RemoteScreenHelperDownload>,
    /// Someone sees the screen right now.
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub running: bool,
    #[serde(deserialize_with = "crate::de::null_as_default")]
    pub locked: bool,
    pub viewer_device_id: Option<String>,
    pub viewer_name: Option<String>,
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
    /// That Mac's macOS, such as `27.3`; `None` elsewhere and from an older gxserver.
    pub macos_version: Option<String>,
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
    /// The screen helper ended by itself (`helperExited`): what failed, with its report, and when
    /// (this gxserver's clock, as `started_at_ms`). Absent from an older gxserver.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_problem: Option<RemoteScreenProblem>,
    #[serde(
        deserialize_with = "crate::de::lenient_opt_u64",
        skip_serializing_if = "Option::is_none"
    )]
    pub stop_problem_at_ms: Option<u64>,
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
        let on = |version: &str| macos_privacy_names(MacosVersion::parse(version));
        for (version, input) in [
            ("26.4", "Accessibility"),
            ("27.0", "Device Control and Data Access"),
            ("27.2.1", "Device Control and Data Access"),
            ("27.3", "System & App Protection Override"),
            ("27.10", "System & App Protection Override"),
            ("28.0", "System & App Protection Override"),
        ] {
            assert_eq!(on(version).accessibility, input, "{version}");
        }
        assert_eq!(
            on("27.0").screen_recording,
            "Screen & System Audio Recording"
        );
        assert_eq!(on("14.7").screen_recording, "Screen Recording");
        // Unknown version (another computer's): every name, so any Mac's user finds the row.
        let unknown = macos_privacy_names(None).accessibility;
        for version in ["26.0", "27.0", "27.3"] {
            assert!(unknown.contains(on(version).accessibility));
        }
        // Only the major part is known: both names of macOS 27.
        let only_27 = on("27").accessibility;
        assert!(only_27.contains(on("27.0").accessibility));
        assert!(only_27.contains(on("27.3").accessibility));
        let off = RemoteScreenPermissions {
            screen_recording: true,
            accessibility: false,
        };
        assert_eq!(
            off.missing_rows(MacosVersion::parse("27.3")),
            ["System & App Protection Override"]
        );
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
    fn access_levels_of_another_version_and_unknown_variants_are_read() {
        let payload = json!({
            "enabled": true,
            "accessLevel": "view",
            "lastStopReason": "someFutureReason",
            "scope": { "kind": "futureKind", "id": 7 },
            "approvedDevices": [
                { "deviceId": "d1", "deviceName": "A", "approvedAtMs": 1, "accessLevel": "view" },
                { "deviceId": "d2", "deviceName": "B", "approvedAtMs": 2, "accessLevel": "bogus" },
                { "deviceId": "d3", "deviceName": "C", "approvedAtMs": 3, "accessLevel": null }
            ]
        });
        let status: RemoteScreenStatus = serde_json::from_value(payload).unwrap();
        assert_eq!(status.last_stop_reason, Some(RemoteScreenStopReason::Other));
        assert_eq!(status.scope, Some(RemoteScreenScope::Unknown));
        assert_eq!(status.approved_devices.len(), 3);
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
