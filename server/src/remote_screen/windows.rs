//! Remote screen window enumeration, verification, switching (`/api/remoteScreenWindows`),
//! and the server-side notification-target mode setting (`remoteScreenNotificationTarget`).
//!
//! CDXC:RemoteScreen 2026-12-21 WHY:
//! By default (`windowOnly`), tapping a waiting-window notification opens only the waiting
//! window (its fresh snapshot first, then that single window live on request; the rest of the
//! computer stays hidden). Showing the whole display zoomed to that window (`fullDisplayZoom`)
//! is an explicit opt-in setting, never the default.

use std::process::Stdio;
use std::time::{Duration, Instant};

use axum::http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{approvals, diagnose, gate, helper};
use crate::paths::GxserverPaths;
use crate::protocol::{rpc_error, rpc_success};
use crate::security::Principal;
use crate::server::{routed_json, AppState, RoutedResponse};

/// Endpoint path registered in `endpoint.rs`.
pub(crate) const REMOTE_SCREEN_WINDOWS_ENDPOINT: &str = "/api/remoteScreenWindows";

/// Shared-settings key controlling how notification taps open Remote screen.
/// Defaults to `"windowOnly"`; `"fullDisplayZoom"` is the opt-in alternative.
pub(crate) const REMOTE_SCREEN_NOTIFICATION_TARGET_SETTING: &str = "remoteScreenNotificationTarget";

/// Timeout for one-shot `ghostex-screen --list-windows` invocations.
#[cfg(target_os = "macos")]
const LIST_WINDOWS_TIMEOUT: Duration = Duration::from_secs(10);

/// Upper bound on stdout captured from a one-shot helper command (32 MiB covers 4K PNG base64
/// snapshots and large window lists while bounding memory).
const MAX_ONESHOT_STDOUT_BYTES: usize = 32 * 1024 * 1024;
/// Upper bound on stderr retained from a one-shot helper command (excess bytes are still drained
/// so the child can never block on a full kernel pipe).
const MAX_ONESHOT_STDERR_BYTES: usize = 256 * 1024;

/// Reads a child pipe completely until EOF on a dedicated reader thread so the child process
/// never blocks on the OS 64 KB pipe buffer. Retains at most `max_bytes` and reports overflow.
fn drain_pipe<R: std::io::Read>(
    mut reader: R,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool), String> {
    let mut out = Vec::new();
    let mut overflow = false;
    let mut buf = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return Ok((out, overflow)),
            Ok(n) => {
                if !overflow {
                    let remaining = max_bytes.saturating_sub(out.len());
                    if n <= remaining {
                        out.extend_from_slice(&buf[..n]);
                    } else {
                        out.extend_from_slice(&buf[..remaining]);
                        overflow = true;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Runs a one-shot helper subprocess while draining both stdout and stderr concurrently until exit
/// or `timeout`. Prevents the 64 KB pipe deadlock when a snapshot or window list exceeds one pipe
/// buffer, and kills the child cleanly on timeout so reader threads always terminate.
pub(crate) fn run_oneshot_command(
    mut cmd: std::process::Command,
    timeout: Duration,
    timeout_message: &str,
) -> Result<Vec<u8>, String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start subprocess: {e}"))?;

    let stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "Subprocess stdout pipe unavailable.".to_string())?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "Subprocess stderr pipe unavailable.".to_string())?;

    let stdout_reader =
        std::thread::spawn(move || drain_pipe(stdout_pipe, MAX_ONESHOT_STDOUT_BYTES));
    let stderr_reader =
        std::thread::spawn(move || drain_pipe(stderr_pipe, MAX_ONESHOT_STDERR_BYTES));

    let deadline = Instant::now() + timeout;
    let timed_out = loop {
        match child.try_wait() {
            Ok(Some(_)) => break false,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break true;
            }
        }
    };

    let stdout_res = stdout_reader
        .join()
        .map_err(|_| "Subprocess stdout reader thread panicked.".to_string())?;
    let _ = stderr_reader.join();

    if timed_out {
        return Err(timeout_message.to_string());
    }
    let (bytes, overflow) = stdout_res?;
    if overflow {
        return Err("Screen helper output exceeded maximum allowed size.".to_string());
    }
    Ok(bytes)
}

/// macOS bundles representing lock screens or system authentication sheets that must never
/// be advertised or captured as shareable windows.
const PROTECTED_MAC_BUNDLES: &[&str] = &[
    "com.apple.loginwindow",
    "com.apple.SecurityAgent",
    "com.apple.LocalAuthentication.UIAgent",
    "com.apple.ScreenSaver.Engine",
];

/// How tapping a waiting-window notification opens this computer's screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum NotificationTargetMode {
    /// Default: open only the waiting window (fresh snapshot, then single-window live stream;
    /// the rest of the computer stays hidden).
    #[default]
    WindowOnly,
    /// Opt-in: open the full display containing the waiting window, zoomed onto its bounds.
    FullDisplayZoom,
}

impl NotificationTargetMode {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "windowOnly" | "window_only" | "window" => Some(Self::WindowOnly),
            "fullDisplayZoom" | "full_display_zoom" | "displayZoom" => Some(Self::FullDisplayZoom),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::WindowOnly => "windowOnly",
            Self::FullDisplayZoom => "fullDisplayZoom",
        }
    }
}

/// Reads the host's notification-target setting fresh from shared settings on every call.
pub(crate) fn remote_screen_notification_target(paths: &GxserverPaths) -> NotificationTargetMode {
    crate::shared_settings_file::read_shared_settings(paths)
        .as_ref()
        .and_then(|settings| settings.get(REMOTE_SCREEN_NOTIFICATION_TARGET_SETTING))
        .and_then(Value::as_str)
        .and_then(NotificationTargetMode::parse)
        .unwrap_or(NotificationTargetMode::WindowOnly)
}

pub(crate) fn is_protected_bundle_id(bundle_id: &str) -> bool {
    PROTECTED_MAC_BUNDLES
        .iter()
        .any(|p| p.eq_ignore_ascii_case(bundle_id.trim()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowBounds {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteScreenWindow {
    pub(crate) id: u32,
    pub(crate) display_id: u32,
    pub(crate) app_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bundle_id: Option<String>,
    pub(crate) title: String,
    pub(crate) pid: u32,
    pub(crate) bounds: WindowBounds,
    pub(crate) on_screen: bool,
    pub(crate) active: bool,
    pub(crate) protected: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct WindowListResult {
    pub(crate) windows: Vec<RemoteScreenWindow>,
    pub(crate) selected_window_id: Option<u32>,
    pub(crate) selected_scope: Option<String>,
    pub(crate) window_capture_supported: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WindowVerifyOutcome {
    Live(RemoteScreenWindow),
    Closed,
    Protected,
    Mismatch,
}

#[derive(Clone, Debug)]
pub(crate) enum WindowError {
    HelperMissing,
    NeedsScreenRecording(String),
    Failed(String),
}

impl WindowError {
    pub(crate) fn into_http_parts(self) -> (StatusCode, &'static str, String) {
        match self {
            Self::HelperMissing => (
                StatusCode::SERVICE_UNAVAILABLE,
                "remoteScreenHelperMissing",
                "This computer's Ghostex has no screen helper.".to_string(),
            ),
            Self::NeedsScreenRecording(msg) => (
                StatusCode::SERVICE_UNAVAILABLE,
                diagnose::NEEDS_SCREEN_RECORDING,
                msg,
            ),
            Self::Failed(msg) => (StatusCode::BAD_GATEWAY, "remoteScreenFailed", msg),
        }
    }
}

/// Checks whether `caller` is permitted to read or switch windows. Unlike agent screenshot
/// tools, owners and approved paired devices do not require `remoteScreenAgentAccess`.
/// Enforces optional `expected_epoch` (`sharingEpoch`) and rejects stale pre-off/on "Allow once"
/// leases while accepting omitted `sharingEpoch` (`None`) from older phones.
pub(crate) fn authorize_screen_caller(
    paths: &GxserverPaths,
    caller: &Principal,
    allow_agent_session: bool,
    expected_epoch: Option<u64>,
) -> Result<u64, (StatusCode, &'static str, String)> {
    let sharing_epoch = approvals::check_sharing_strict(paths, expected_epoch)?;
    match caller {
        Principal::Owner { .. } | Principal::LocalAgent => {}
        Principal::Device { device_id } => {
            let has_active_lease = helper::device_has_lease(device_id);
            if gate::remote_screen_ask_once(paths)
                && !approvals::is_approved(paths, device_id)
                && !has_active_lease
            {
                return Err((
                    StatusCode::FORBIDDEN,
                    "remoteScreenApprovalRequired",
                    "This device must be approved on the computer before accessing windows or snapshots."
                        .to_string(),
                ));
            }
        }
        Principal::Session { .. } if allow_agent_session => {
            if !gate::remote_screen_agent_access_enabled(paths) {
                return Err((
                    StatusCode::FORBIDDEN,
                    "remoteScreenAgentAccessOff",
                    "Agent access to the screen is off on this computer.".to_string(),
                ));
            }
        }
        _ => {
            return Err((
                StatusCode::FORBIDDEN,
                "forbidden",
                "Only your own apps and approved paired phones can inspect this computer's screen."
                    .to_string(),
            ));
        }
    }
    // CDXC:RemoteScreen 2026-12-31 WHY: a lock keeps no agent's session from the window list (the DECISION on `lock_refuses` in endpoint/access.rs). The token file stays refused here: a phone connected over SSH without a key of its own signs with it too, and phones do ask for windows.
    if !matches!(caller, Principal::Session { .. }) && super::watch::locked() {
        return Err((
            StatusCode::LOCKED,
            "remoteScreenLocked",
            "This computer is locked. Unlock it to inspect windows or capture a snapshot."
                .to_string(),
        ));
    }
    Ok(sharing_epoch)
}

/// Enumerates live windows on this computer.
pub(crate) async fn list_windows(_paths: &GxserverPaths) -> Result<WindowListResult, WindowError> {
    #[cfg(target_os = "macos")]
    {
        helper::fetch_helper().await.map_err(|error| match error {
            helper::StartError::Diagnosed(problems) => WindowError::Failed(
                problems
                    .first()
                    .map(diagnose::Problem::message)
                    .unwrap_or_default(),
            ),
            _ => WindowError::HelperMissing,
        })?;
        list_windows_macos().await
    }
    // Single-window capture is currently macOS-only; never offer windows that cannot be shared.
    #[cfg(not(target_os = "macos"))]
    {
        Ok(WindowListResult {
            windows: Vec::new(),
            selected_window_id: None,
            selected_scope: None,
            window_capture_supported: false,
        })
    }
}

#[cfg(target_os = "macos")]
async fn list_windows_macos() -> Result<WindowListResult, WindowError> {
    // Prefer the already-running loopback helper when unlocked so we avoid spawning a process.
    if let Some(target) = helper::active_target() {
        if let Ok((200, _, bytes)) =
            helper::request_helper(&target, Method::GET, "/windows", None).await
        {
            if let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) {
                let scope_locked = parsed
                    .get("scopeLocked")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !scope_locked {
                    return parse_helper_windows_payload(&parsed);
                }
            }
        }
    }
    // Fall back to one-shot `ghostex-screen --list-windows` (uses GhostexScreen.app's TCC identity).
    tokio::task::spawn_blocking(run_helper_list_windows)
        .await
        .map_err(|e| WindowError::Failed(e.to_string()))?
}

/// This computer's displays (`{ selected, available }`) without starting a screen session, for a
/// phone that picks a still picture. Empty where one can't be taken (Linux, Windows).
pub(crate) async fn list_displays_once() -> Value {
    #[cfg(target_os = "macos")]
    if let Ok(Ok(payload)) = tokio::task::spawn_blocking(read_helper_window_list).await {
        if let Some(displays) = payload.get("displays") {
            return displays.clone();
        }
    }
    json!({ "selected": 0, "available": [] })
}

#[cfg(target_os = "macos")]
fn run_helper_list_windows() -> Result<WindowListResult, WindowError> {
    parse_helper_windows_payload(&read_helper_window_list()?)
}

#[cfg(target_os = "macos")]
fn read_helper_window_list() -> Result<Value, WindowError> {
    helper::wait_for_helper(Duration::from_secs(60));
    let Some(binary) = helper::helper_binary() else {
        return Err(WindowError::HelperMissing);
    };
    let mut cmd = crate::platform::process::background_command(&binary);
    cmd.arg("--list-windows");
    let raw = run_oneshot_command(
        cmd,
        LIST_WINDOWS_TIMEOUT,
        "Timed out listing macOS windows.",
    )
    .map_err(WindowError::Failed)?;
    let stdout = String::from_utf8_lossy(&raw);
    let line = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    let payload: Value = serde_json::from_str(line)
        .map_err(|e| WindowError::Failed(format!("Invalid window list from screen helper: {e}")))?;
    if payload.get("ok").and_then(Value::as_bool) == Some(false) {
        let code = payload.get("error").and_then(Value::as_str).unwrap_or("");
        let msg = payload
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Failed to list windows.")
            .to_string();
        if code == "needsScreenRecording" {
            return Err(WindowError::NeedsScreenRecording(msg));
        }
        return Err(WindowError::Failed(msg));
    }
    Ok(payload)
}

#[cfg(any(target_os = "macos", test))]
fn parse_helper_windows_payload(payload: &Value) -> Result<WindowListResult, WindowError> {
    let windows: Vec<RemoteScreenWindow> = payload
        .get("windows")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| WindowError::Failed(format!("Decode windows: {e}")))?
        .unwrap_or_default();
    let selected_window_id = payload
        .get("selectedWindowId")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    let selected_scope = payload
        .pointer("/source/kind")
        .and_then(Value::as_str)
        .map(str::to_string);
    let window_capture_supported = payload
        .get("windowCaptureSupported")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let windows = if window_capture_supported {
        windows
    } else {
        Vec::new()
    };
    Ok(WindowListResult {
        windows,
        selected_window_id,
        selected_scope,
        window_capture_supported,
    })
}

/// Fail-closed window identity matcher: every provided pin (`expected_pid`, `expected_bundle_id`)
/// must match the live window (`win.pid == 0` or missing `win.bundle_id` never satisfy a pin).
pub(crate) fn window_matches_identity(
    win: &RemoteScreenWindow,
    expected_pid: Option<u32>,
    expected_bundle_id: Option<&str>,
) -> bool {
    if let Some(pid) = expected_pid {
        if pid == 0 || win.pid != pid {
            return false;
        }
    }
    if let Some(expected_bundle) = expected_bundle_id.filter(|b| !b.trim().is_empty()) {
        let matches = win
            .bundle_id
            .as_deref()
            .is_some_and(|actual| actual.eq_ignore_ascii_case(expected_bundle));
        if !matches {
            return false;
        }
    }
    true
}

/// Verifies whether `window_id` is currently live, not protected, and matches optional
/// identity pins (`expected_pid`, `expected_bundle_id`) so recycled IDs never mismatch apps.
pub(crate) fn verify_window_in_list(
    windows: &[RemoteScreenWindow],
    window_id: u32,
    expected_pid: Option<u32>,
    expected_bundle_id: Option<&str>,
) -> WindowVerifyOutcome {
    let Some(win) = windows.iter().find(|w| w.id == window_id) else {
        return WindowVerifyOutcome::Closed;
    };
    if win.protected || win.bundle_id.as_deref().is_some_and(is_protected_bundle_id) {
        return WindowVerifyOutcome::Protected;
    }
    if !window_matches_identity(win, expected_pid, expected_bundle_id) {
        return WindowVerifyOutcome::Mismatch;
    }
    WindowVerifyOutcome::Live(win.clone())
}

/// Unified window identity verification plan shared by `/api/remoteScreenSnapshot`,
/// `/api/remoteScreenWindows`, and `/api/remoteScreenStart`: one rule for every way in,
/// and any unknown, stale, unpinned, or conflicting target is treated as closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WindowPinPlan {
    /// No window target requested (caller may handle explicit display or `targetUnverified`).
    None,
    /// Stale/unrecorded/unpinned/conflicting window target: must fail closed as windowClosed.
    Closed(u32),
    /// Target resolved; verify live against `(expected_pid, expected_bundle_id)` whenever
    /// `require_verify` is true (or the caller needs window metadata/switch).
    Verify {
        window_id: u32,
        expected_pid: Option<u32>,
        expected_bundle_id: Option<String>,
        require_verify: bool,
    },
}

pub(crate) fn resolve_window_pin_plan(
    params: &Map<String, Value>,
    explicit_window_id: Option<u32>,
) -> WindowPinPlan {
    let notification_id = params
        .get("notificationId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let client_pid = params
        .get("expectedPid")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0);
    let client_bundle = params
        .get("expectedBundleId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Some(nid) = notification_id {
        // Notification tap: look up ONLY this notification's recorded target (never cross-fall
        // back to another notification on `session_id`).
        let recorded = crate::notification_feed::screen_target::target_for_notification(nid);
        let Some(wid) = explicit_window_id.or_else(|| recorded.as_ref().and_then(|t| t.window_id))
        else {
            return WindowPinPlan::None;
        };
        let Some(rec) = recorded else {
            // Target was dropped (window closed, to-do settled, or server restarted): unknown means closed.
            return WindowPinPlan::Closed(wid);
        };
        if rec.window_id == Some(wid) {
            if !rec.has_identity_pin() {
                return WindowPinPlan::Closed(wid);
            }
            if client_pid.is_some_and(|cp| rec.pid.is_some_and(|rp| rp != cp))
                || client_bundle.as_deref().is_some_and(|cb| {
                    rec.bundle_id
                        .as_deref()
                        .is_some_and(|rb| !rb.eq_ignore_ascii_case(cb))
                })
            {
                return WindowPinPlan::Closed(wid);
            }
            return WindowPinPlan::Verify {
                window_id: wid,
                expected_pid: rec.pid.or(client_pid),
                expected_bundle_id: rec.bundle_id.or(client_bundle),
                require_verify: true,
            };
        }
        // Caller explicitly switched to a different window with its own identity pins (e.g. a
        // picker switch from an older client that retained `notificationId`): NEVER inherit the
        // old notification's pid or bundle_id onto the new window.
        if explicit_window_id == Some(wid) && (client_pid.is_some() || client_bundle.is_some()) {
            return WindowPinPlan::Verify {
                window_id: wid,
                expected_pid: client_pid,
                expected_bundle_id: client_bundle,
                require_verify: true,
            };
        }
        return WindowPinPlan::Closed(wid);
    }

    if let Some(wid) = explicit_window_id {
        // Explicit window selection: only merge a session's recorded pins when it targets the
        // exact same `window_id` so picking Window B never inherits Window A's bundle.
        let matching_rec = session_id
            .and_then(crate::notification_feed::screen_target::target_for_session)
            .filter(|t| t.window_id == Some(wid));
        if let Some(ref rec) = matching_rec {
            if client_pid.is_some_and(|cp| rec.pid.is_some_and(|rp| rp != cp))
                || client_bundle.as_deref().is_some_and(|cb| {
                    rec.bundle_id
                        .as_deref()
                        .is_some_and(|rb| !rb.eq_ignore_ascii_case(cb))
                })
            {
                return WindowPinPlan::Closed(wid);
            }
        }
        let expected_pid = matching_rec.as_ref().and_then(|t| t.pid).or(client_pid);
        let expected_bundle_id = matching_rec
            .as_ref()
            .and_then(|t| t.bundle_id.clone())
            .or(client_bundle);
        let require_verify = expected_pid.is_some() || expected_bundle_id.is_some();
        return WindowPinPlan::Verify {
            window_id: wid,
            expected_pid,
            expected_bundle_id,
            require_verify,
        };
    }

    if let Some(rec) =
        session_id.and_then(crate::notification_feed::screen_target::target_for_session)
    {
        if let Some(wid) = rec.window_id {
            if !rec.has_identity_pin() {
                return WindowPinPlan::Closed(wid);
            }
            return WindowPinPlan::Verify {
                window_id: wid,
                expected_pid: rec.pid,
                expected_bundle_id: rec.bundle_id,
                require_verify: true,
            };
        }
    }

    WindowPinPlan::None
}

pub(crate) async fn verify_window(
    paths: &GxserverPaths,
    window_id: u32,
    expected_pid: Option<u32>,
    expected_bundle_id: Option<&str>,
) -> Result<WindowVerifyOutcome, WindowError> {
    let list = list_windows(paths).await?;
    Ok(verify_window_in_list(
        &list.windows,
        window_id,
        expected_pid,
        expected_bundle_id,
    ))
}

/// Resolves `--window <id or app>` against a live [`WindowListResult`] without guessing.
/// Rejects platforms without single-window capture, missing windows, protected windows, and
/// ambiguous multi-app substrings.
pub(crate) fn resolve_waiting_window_in_list(
    list: &WindowListResult,
    selector: &str,
    mode: NotificationTargetMode,
) -> Result<crate::notification_feed::screen_target::ScreenTarget, String> {
    let raw = selector.trim();
    if raw.is_empty() {
        return Err("Pass a window id or app name with --window.".to_string());
    }
    if !list.window_capture_supported {
        return Err("Single-window sharing is not supported on this computer.".to_string());
    }
    let is_protected = |w: &RemoteScreenWindow| {
        w.protected || w.bundle_id.as_deref().is_some_and(is_protected_bundle_id)
    };
    let chosen: &RemoteScreenWindow = if let Ok(id) = raw.parse::<u32>() {
        if id == 0 {
            return Err("Window id must be a positive number.".to_string());
        }
        let Some(win) = list.windows.iter().find(|w| w.id == id) else {
            return Err(format!("Window {id} is not open."));
        };
        if is_protected(win) {
            return Err(format!("Window {id} is protected and cannot be shared."));
        }
        win
    } else {
        let mut matches: Vec<&RemoteScreenWindow> = list
            .windows
            .iter()
            .filter(|w| {
                w.app_name.eq_ignore_ascii_case(raw)
                    || w.bundle_id
                        .as_deref()
                        .is_some_and(|b| b.eq_ignore_ascii_case(raw))
            })
            .collect();
        if matches.is_empty() {
            let needle = raw.to_ascii_lowercase();
            let sub: Vec<&RemoteScreenWindow> = list
                .windows
                .iter()
                .filter(|w| w.app_name.to_ascii_lowercase().contains(&needle))
                .collect();
            let mut distinct_apps: Vec<String> = Vec::new();
            for w in &sub {
                if !distinct_apps
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case(&w.app_name))
                {
                    distinct_apps.push(w.app_name.clone());
                }
            }
            if distinct_apps.len() > 1 {
                distinct_apps.truncate(4);
                return Err(format!(
                    "--window \"{raw}\" matches several apps ({}). Name one app or pass the numeric window id.",
                    distinct_apps.join(", ")
                ));
            }
            matches = sub;
        }
        if matches.is_empty() {
            return Err(format!("No open window matches \"{raw}\"."));
        }
        let shareable: Vec<&RemoteScreenWindow> =
            matches.into_iter().filter(|w| !is_protected(w)).collect();
        if shareable.is_empty() {
            return Err(format!("\"{raw}\" is protected and cannot be shared."));
        }
        if shareable.len() > 1 {
            let max_listed = 8usize;
            let listed: Vec<String> = shareable
                .iter()
                .take(max_listed)
                // No titles: the answer goes to an agent, and a title can be private.
                .map(|w| format!("{} ({})", w.id, w.app_name.trim()))
                .collect();
            let extra = shareable.len().saturating_sub(max_listed);
            let suffix = if extra > 0 {
                format!(" (+{extra} more)")
            } else {
                String::new()
            };
            return Err(format!(
                "--window \"{raw}\" matches {} open windows: {}{suffix}. Pass the numeric window id with --window <id>.",
                shareable.len(),
                listed.join(", ")
            ));
        }
        shareable[0]
    };
    let pid = (chosen.pid > 0).then_some(chosen.pid);
    let bundle_id = chosen
        .bundle_id
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(str::to_string);
    if pid.is_none() && bundle_id.is_none() {
        return Err(format!(
            "Window {} has no process or bundle identity and cannot be pinned safely.",
            chosen.id
        ));
    }
    let app_name = chosen.app_name.trim();
    Ok(crate::notification_feed::screen_target::ScreenTarget {
        reason: crate::notification_feed::screen_target::REASON_WAITING_WINDOW.to_string(),
        window_id: Some(chosen.id),
        display_id: Some(chosen.display_id),
        app_name: (!app_name.is_empty()).then(|| app_name.to_string()),
        bundle_id,
        pid,
        verified: true,
        mode: Some(mode.as_str().to_string()),
        has_typed_approval: false,
    })
}

/// Live server-side verification for `ghostex needs-you add --window <id or app>`.
pub(crate) async fn resolve_waiting_window(
    paths: &GxserverPaths,
    selector: &str,
) -> Result<crate::notification_feed::screen_target::ScreenTarget, String> {
    if !super::gate::remote_screen_enabled(paths) {
        return Err(
            "Remote screen is off on this computer, so a window can't be attached. Leave out --window."
                .to_string(),
        );
    }
    let list = list_windows(paths).await.map_err(|err| match err {
        WindowError::HelperMissing => {
            "This computer's Ghostex has no screen helper, so it cannot verify that window."
                .to_string()
        }
        WindowError::NeedsScreenRecording(msg) | WindowError::Failed(msg) => msg,
    })?;
    let mode = remote_screen_notification_target(paths);
    resolve_waiting_window_in_list(&list, selector, mode)
}

/// HTTP handler for `/api/remoteScreenWindows` (dispatched from `endpoint.rs`).
///
/// Modes:
/// - `{}` (list): returns `{ windows, selectedWindowId, selectedScope, windowCaptureSupported, notificationTargetMode }`.
/// - `{ windowId }`: switches a running helper to that verified non-protected window.
pub(crate) async fn handle_windows_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    params: &Map<String, Value>,
) -> RoutedResponse {
    let fail = |status, code: &str, message: String| {
        routed_json(
            Some(endpoint_path.clone()),
            status,
            rpc_error(code, message, Some(request_id.clone())),
        )
    };
    let expected_epoch =
        match super::state_machine::parse_expected_epoch(params.get("sharingEpoch")) {
            Ok(epoch) => epoch,
            Err(message) => {
                return fail(StatusCode::BAD_REQUEST, "badRequest", message.to_string())
            }
        };
    let checked_epoch = match authorize_screen_caller(&state.paths, caller, true, expected_epoch) {
        Ok(epoch) => epoch,
        Err((status, code, message)) => return fail(status, code, message),
    };

    let mode = remote_screen_notification_target(&state.paths);

    // 2. Switch the active live helper to a specific verified window.
    if let Some(switch_id) = params
        .get("windowId")
        .or_else(|| params.get("id"))
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
    {
        let (expected_pid, expected_bundle_id) =
            match resolve_window_pin_plan(params, Some(switch_id)) {
                WindowPinPlan::Closed(wid) => {
                    return fail(
                        StatusCode::NOT_FOUND,
                        "remoteScreenWindowClosed",
                        format!("Window {wid} is closed."),
                    );
                }
                WindowPinPlan::Verify {
                    expected_pid,
                    expected_bundle_id,
                    ..
                } => (expected_pid, expected_bundle_id),
                WindowPinPlan::None => (None, None),
            };
        match verify_window(
            &state.paths,
            switch_id,
            expected_pid,
            expected_bundle_id.as_deref(),
        )
        .await
        {
            Ok(WindowVerifyOutcome::Live(win)) => {
                if let Err((status, code, message)) =
                    approvals::check_sharing_strict(&state.paths, Some(checked_epoch))
                {
                    return fail(status, code, message);
                }
                let Some(target) = helper::active_target() else {
                    return fail(
                        StatusCode::CONFLICT,
                        "remoteScreenNotRunning",
                        "No live screen session is running; call /api/remoteScreenStart with windowId."
                            .to_string(),
                    );
                };
                let body = json!({ "id": switch_id });
                match helper::request_helper(&target, Method::POST, "/windows", Some(&body)).await {
                    Ok((200, _, bytes)) => {
                        let mut answer = serde_json::from_slice::<Value>(&bytes)
                            .unwrap_or_else(|_| json!({ "ok": true, "switched": true }));
                        if let Some(obj) = answer.as_object_mut() {
                            obj.insert("window".into(), json!(win));
                            obj.insert("notificationTargetMode".into(), json!(mode.as_str()));
                        }
                        return routed_json(
                            Some(endpoint_path),
                            StatusCode::OK,
                            rpc_success(request_id, answer),
                        );
                    }
                    Ok((403, _, bytes)) => {
                        return fail(
                            StatusCode::FORBIDDEN,
                            "remoteScreenScopeLocked",
                            String::from_utf8_lossy(&bytes).into_owned(),
                        );
                    }
                    Ok((404, _, bytes)) => {
                        return fail(
                            StatusCode::NOT_FOUND,
                            "remoteScreenWindowClosed",
                            String::from_utf8_lossy(&bytes).into_owned(),
                        );
                    }
                    Ok((_, _, bytes)) => {
                        return fail(
                            StatusCode::BAD_REQUEST,
                            "remoteScreenWindowSwitchFailed",
                            String::from_utf8_lossy(&bytes).into_owned(),
                        );
                    }
                    Err(e) => return fail(StatusCode::BAD_GATEWAY, "remoteScreenFailed", e),
                }
            }
            Ok(WindowVerifyOutcome::Closed | WindowVerifyOutcome::Mismatch) => {
                crate::session_needs_you::window::drop_and_clear_closed_window(state, switch_id);
                return fail(
                    StatusCode::NOT_FOUND,
                    "remoteScreenWindowClosed",
                    format!("Window {switch_id} is closed."),
                );
            }
            Ok(WindowVerifyOutcome::Protected) => {
                crate::session_needs_you::window::drop_and_clear_closed_window(state, switch_id);
                return fail(
                    StatusCode::FORBIDDEN,
                    "remoteScreenWindowProtected",
                    format!("Window {switch_id} is protected and cannot be shared."),
                );
            }
            Err(err) => {
                let (status, code, msg) = err.into_http_parts();
                return fail(status, code, msg);
            }
        }
    }

    // 3. List available windows (excluding protected windows from picker selection by default
    //    unless `includeProtected: true` is passed for diagnostic labels).
    let include_protected = params
        .get("includeProtected")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match list_windows(&state.paths).await {
        Ok(mut listed) => {
            if !listed.window_capture_supported {
                listed.windows.clear();
            } else if !include_protected {
                listed.windows.retain(|w| !w.protected);
            }
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(
                    request_id,
                    json!({
                        "windows": listed.windows,
                        "selectedWindowId": listed.selected_window_id,
                        "selectedScope": listed.selected_scope,
                        "windowCaptureSupported": listed.window_capture_supported,
                        "notificationTargetMode": mode.as_str(),
                    }),
                ),
            )
        }
        Err(err) => {
            let (status, code, msg) = err.into_http_parts();
            fail(status, code, msg)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_window(id: u32, bundle: &str, pid: u32, protected: bool) -> RemoteScreenWindow {
        RemoteScreenWindow {
            id,
            display_id: 1,
            app_name: "Sample".into(),
            bundle_id: Some(bundle.into()),
            title: "Dialog".into(),
            pid,
            bounds: WindowBounds {
                x: 100.0,
                y: 120.0,
                width: 600.0,
                height: 400.0,
            },
            on_screen: true,
            active: true,
            protected,
        }
    }

    #[test]
    fn notification_target_setting_defaults_to_window_only() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        assert_eq!(
            remote_screen_notification_target(&paths),
            NotificationTargetMode::WindowOnly
        );

        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
        std::fs::write(
            &settings_path,
            r#"{"remoteScreenNotificationTarget":"fullDisplayZoom"}"#,
        )
        .unwrap();
        assert_eq!(
            remote_screen_notification_target(&paths),
            NotificationTargetMode::FullDisplayZoom
        );

        std::fs::write(
            &settings_path,
            r#"{"remoteScreenNotificationTarget":"invalidValue"}"#,
        )
        .unwrap();
        assert_eq!(
            remote_screen_notification_target(&paths),
            NotificationTargetMode::WindowOnly
        );
    }

    #[test]
    fn verify_window_distinguishes_live_closed_protected_and_mismatch() {
        let list = vec![
            sample_window(10, "com.apple.finder", 500, false),
            sample_window(20, "com.apple.SecurityAgent", 501, false),
            sample_window(30, "com.example.drm", 502, true),
        ];
        assert!(matches!(
            verify_window_in_list(&list, 10, Some(500), Some("com.apple.finder")),
            WindowVerifyOutcome::Live(_)
        ));
        assert_eq!(
            verify_window_in_list(&list, 10, Some(999), None),
            WindowVerifyOutcome::Mismatch
        );
        assert_eq!(
            verify_window_in_list(&list, 10, None, Some("com.apple.Safari")),
            WindowVerifyOutcome::Mismatch
        );
        assert_eq!(
            verify_window_in_list(&list, 20, None, None),
            WindowVerifyOutcome::Protected
        );
        assert_eq!(
            verify_window_in_list(&list, 30, None, None),
            WindowVerifyOutcome::Protected
        );
        assert_eq!(
            verify_window_in_list(&list, 999, None, None),
            WindowVerifyOutcome::Closed
        );

        // Fail-closed: missing pid (0) or missing bundleId never satisfy an identity pin.
        let unpinned_live = vec![RemoteScreenWindow {
            id: 40,
            display_id: 1,
            app_name: "Unknown".into(),
            bundle_id: None,
            title: "Dialog".into(),
            pid: 0,
            bounds: WindowBounds::default(),
            on_screen: true,
            active: true,
            protected: false,
        }];
        assert_eq!(
            verify_window_in_list(&unpinned_live, 40, Some(500), None),
            WindowVerifyOutcome::Mismatch
        );
        assert_eq!(
            verify_window_in_list(&unpinned_live, 40, None, Some("com.apple.TextEdit")),
            WindowVerifyOutcome::Mismatch
        );
    }

    #[test]
    fn caller_auth_rejects_unapproved_device_and_agent_session_without_flag() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
        std::fs::write(&settings_path, r#"{"remoteScreenEnabled":true}"#).unwrap();

        let unapproved = Principal::Device {
            device_id: "phone-unapproved".into(),
        };
        let err = authorize_screen_caller(&paths, &unapproved, false, None).unwrap_err();
        assert_eq!(err.0, StatusCode::FORBIDDEN);
        assert_eq!(err.1, "remoteScreenApprovalRequired");

        let session = Principal::Session {
            project_id: "p1".into(),
            session_id: "s1".into(),
            role: crate::security::SessionRole::Agent,
        };
        let err = authorize_screen_caller(&paths, &session, false, None).unwrap_err();
        assert_eq!(err.0, StatusCode::FORBIDDEN);
        assert_eq!(err.1, "forbidden");
    }

    #[test]
    fn parse_helper_payload_extracts_windows_and_source() {
        let payload = json!({
            "ok": true,
            "windowCaptureSupported": true,
            "selectedWindowId": 42,
            "source": { "kind": "window", "windowId": 42 },
            "windows": [{
                "id": 42,
                "displayId": 1,
                "appName": "Finder",
                "bundleId": "com.apple.finder",
                "title": "Downloads",
                "pid": 123,
                "bounds": { "x": 10.0, "y": 20.0, "width": 800.0, "height": 600.0 },
                "onScreen": true,
                "active": true,
                "protected": false
            }]
        });
        let parsed = parse_helper_windows_payload(&payload).unwrap();
        assert_eq!(parsed.selected_window_id, Some(42));
        assert_eq!(parsed.selected_scope.as_deref(), Some("window"));
        assert!(parsed.window_capture_supported);
        assert_eq!(parsed.windows.len(), 1);
        assert_eq!(parsed.windows[0].app_name, "Finder");
    }

    #[test]
    fn caller_auth_allows_active_allow_once_lease_and_rejects_unapproved_other_device() {
        let _unlocked = crate::remote_screen::lock::set_test_locked_override(false);
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(&paths.app_config_dir).unwrap();
        let settings_path = crate::shared_settings_file::shared_settings_path(&paths);
        std::fs::write(&settings_path, r#"{"remoteScreenEnabled":true}"#).unwrap();

        let allow_once_phone = Principal::Device {
            device_id: "phone-allow-once".into(),
        };
        let other_unapproved = Principal::Device {
            device_id: "phone-stranger".into(),
        };

        // Without an active lease (and not in always-allowed list), both are refused.
        assert_eq!(
            authorize_screen_caller(&paths, &allow_once_phone, false, None)
                .unwrap_err()
                .1,
            "remoteScreenApprovalRequired"
        );

        // With an active Allow-once lease, that device is authorized while strangers stay refused.
        {
            let _guard = helper::install_test_device_lease(&paths, "phone-allow-once");
            assert!(authorize_screen_caller(&paths, &allow_once_phone, false, None).is_ok());
            assert_eq!(
                authorize_screen_caller(&paths, &other_unapproved, false, None)
                    .unwrap_err()
                    .1,
                "remoteScreenApprovalRequired"
            );
        }

        // Once the Allow-once lease ends, authorization drops back to approval required.
        assert_eq!(
            authorize_screen_caller(&paths, &allow_once_phone, false, None)
                .unwrap_err()
                .1,
            "remoteScreenApprovalRequired"
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_oneshot_command_reads_over_64kb_stdout_and_stderr_without_deadlock() {
        // Emit 300 KiB JSON on stdout and 100 KiB noise on stderr (both well above macOS 64 KiB pipe limit).
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args([
            "-c",
            "head -c 102400 /dev/zero | tr '\\0' 'E' >&2; printf '{\"ok\":true,\"data\":\"'; head -c 307200 /dev/zero | tr '\\0' 'A'; printf '\"}\\n'",
        ]);
        let started = Instant::now();
        let bytes = run_oneshot_command(cmd, Duration::from_secs(5), "timed out").unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "should complete well before timeout"
        );
        let text = String::from_utf8(bytes).unwrap();
        let parsed: Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(parsed["ok"], Value::Bool(true));
        assert_eq!(parsed["data"].as_str().unwrap().len(), 307_200);
    }

    #[cfg(unix)]
    #[test]
    fn run_oneshot_command_kills_hung_child_at_timeout() {
        let mut cmd = std::process::Command::new("/bin/sleep");
        cmd.arg("10");
        let started = Instant::now();
        let err =
            run_oneshot_command(cmd, Duration::from_millis(120), "timed out cleanly").unwrap_err();
        assert_eq!(err, "timed out cleanly");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn resolve_waiting_window_verifies_id_app_protected_ambiguous_and_unsupported() {
        let list = WindowListResult {
            windows: vec![
                RemoteScreenWindow {
                    id: 101,
                    display_id: 1,
                    app_name: "Safari".into(),
                    bundle_id: Some("com.apple.Safari".into()),
                    title: "Sign in".into(),
                    pid: 500,
                    bounds: WindowBounds::default(),
                    on_screen: true,
                    active: true,
                    protected: false,
                },
                RemoteScreenWindow {
                    id: 102,
                    display_id: 1,
                    app_name: "System Settings".into(),
                    bundle_id: Some("com.apple.systempreferences".into()),
                    title: "Privacy".into(),
                    pid: 600,
                    bounds: WindowBounds::default(),
                    on_screen: true,
                    active: false,
                    protected: false,
                },
                RemoteScreenWindow {
                    id: 103,
                    display_id: 1,
                    app_name: "SecurityAgent".into(),
                    bundle_id: Some("com.apple.SecurityAgent".into()),
                    title: "Password".into(),
                    pid: 700,
                    bounds: WindowBounds::default(),
                    on_screen: true,
                    active: false,
                    protected: true,
                },
            ],
            selected_window_id: None,
            selected_scope: None,
            window_capture_supported: true,
        };

        let by_id =
            resolve_waiting_window_in_list(&list, "101", NotificationTargetMode::WindowOnly)
                .expect("by id");
        assert_eq!(by_id.window_id, Some(101));
        assert_eq!(by_id.app_name.as_deref(), Some("Safari"));
        assert_eq!(by_id.mode.as_deref(), Some("windowOnly"));
        assert!(by_id.verified);

        let by_app = resolve_waiting_window_in_list(
            &list,
            "System Settings",
            NotificationTargetMode::FullDisplayZoom,
        )
        .expect("by app");
        assert_eq!(by_app.window_id, Some(102));
        assert_eq!(by_app.mode.as_deref(), Some("fullDisplayZoom"));

        assert!(
            resolve_waiting_window_in_list(&list, "103", NotificationTargetMode::WindowOnly)
                .unwrap_err()
                .contains("protected")
        );
        assert!(resolve_waiting_window_in_list(
            &list,
            "SecurityAgent",
            NotificationTargetMode::WindowOnly
        )
        .unwrap_err()
        .contains("protected"));
        assert!(
            resolve_waiting_window_in_list(&list, "999", NotificationTargetMode::WindowOnly)
                .unwrap_err()
                .contains("not open")
        );
        assert!(
            resolve_waiting_window_in_list(&list, "s", NotificationTargetMode::WindowOnly)
                .unwrap_err()
                .contains("matches several apps")
        );

        let unsupported = WindowListResult {
            window_capture_supported: false,
            ..list
        };
        assert!(resolve_waiting_window_in_list(
            &unsupported,
            "101",
            NotificationTargetMode::WindowOnly
        )
        .unwrap_err()
        .contains("not supported"));

        // Unshareable windows (windowCaptureSupported=false) are never offered in the list.
        let unsupported_payload = json!({
            "windowCaptureSupported": false,
            "windows": [{
                "id": 7,
                "displayId": 0,
                "appName": "Firefox",
                "title": "Docs",
                "pid": 123,
                "bounds": { "x": 0.0, "y": 0.0, "width": 800.0, "height": 600.0 },
                "onScreen": true,
                "active": true,
                "protected": false
            }]
        });
        let parsed_unsupported = parse_helper_windows_payload(&unsupported_payload).unwrap();
        assert!(!parsed_unsupported.window_capture_supported);
        assert!(parsed_unsupported.windows.is_empty());
    }

    #[test]
    fn resolve_waiting_window_refuses_multiple_windows_of_same_app_and_lists_ids() {
        let list = WindowListResult {
            windows: vec![
                RemoteScreenWindow {
                    id: 101,
                    display_id: 1,
                    app_name: "Safari".into(),
                    bundle_id: Some("com.apple.Safari".into()),
                    title: "Sign in".into(),
                    pid: 500,
                    bounds: WindowBounds::default(),
                    on_screen: true,
                    active: true,
                    protected: false,
                },
                RemoteScreenWindow {
                    id: 104,
                    display_id: 1,
                    app_name: "Safari".into(),
                    bundle_id: Some("com.apple.Safari".into()),
                    title: "Docs".into(),
                    pid: 500,
                    bounds: WindowBounds::default(),
                    on_screen: true,
                    active: false,
                    protected: false,
                },
            ],
            selected_window_id: None,
            selected_scope: None,
            window_capture_supported: true,
        };

        let err =
            resolve_waiting_window_in_list(&list, "Safari", NotificationTargetMode::WindowOnly)
                .unwrap_err();
        assert!(err.contains("2 open windows"), "got: {err}");
        assert!(err.contains("101"), "must list first window id: {err}");
        assert!(err.contains("104"), "must list second window id: {err}");
        assert!(!err.contains("Sign in"), "must keep titles private: {err}");

        // Explicit numeric id still resolves cleanly and pins pid + bundleId.
        let picked =
            resolve_waiting_window_in_list(&list, "104", NotificationTargetMode::WindowOnly)
                .expect("numeric id must resolve");
        assert_eq!(picked.window_id, Some(104));
        assert_eq!(picked.pid, Some(500));
        assert_eq!(picked.bundle_id.as_deref(), Some("com.apple.Safari"));
    }
}
