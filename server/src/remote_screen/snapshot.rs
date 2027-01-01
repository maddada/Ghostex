//! Fresh, uncached remote screen snapshots (`/api/remoteScreenSnapshot`) and live typed
//! Ghostex approval metadata.
//!
//! CDXC:RemoteScreen 2026-12-21 WHY: Notification snapshots fail closed to the verified waiting
//! window so the rest of the computer stays hidden, and never require `remoteScreenAgentAccess`.

#[cfg(target_os = "macos")]
use std::time::Duration;

use axum::http::{header, HeaderValue, Method, StatusCode};
use base64::Engine as _;
use ghostex_gx_chat_core::questions::approval_text::{self, ApprovalDisplay, ServerCut};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{
    diagnose, helper,
    windows::{
        self, authorize_screen_caller, NotificationTargetMode, RemoteScreenWindow, WindowBounds,
        WindowVerifyOutcome,
    },
};
use crate::domain::DomainRepository;
#[cfg(test)]
use crate::notification_feed::screen_target;
use crate::paths::GxserverPaths;
use crate::protocol::{rpc_error, rpc_success};
use crate::security::Principal;
use crate::server::{routed_json, AppState, RoutedResponse};
use crate::session_chat_interactive::{
    parse_stored_session_chat_prompt, SessionChatInteractivePrompt,
};
use crate::storage::open_gxserver_database;

/// Endpoint path registered in `endpoint.rs`.
pub(crate) const REMOTE_SCREEN_SNAPSHOT_ENDPOINT: &str = "/api/remoteScreenSnapshot";

/// Smallest allowed `maxPixels` (640x360).
const MIN_MAX_PIXELS: u64 = 640 * 360;
/// Default snapshot pixel ceiling (~1080p) so mobile fetches stay crisp and fast.
const DEFAULT_MAX_PIXELS: u64 = 1920 * 1080;
/// Hint for UI staleness indicator (15s).
const STALE_AFTER_MS: u64 = 15_000;
/// Timeout for one-shot `ghostex-screen --snapshot-*` capture.
#[cfg(target_os = "macos")]
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(12);

/// Window location inside a full-display snapshot (for `fullDisplayZoom` mode).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ZoomRect {
    /// Normalized `[0.0, 1.0]` origin and size inside the display image.
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
    /// Exact pixel rectangle inside the captured PNG.
    pub(crate) pixel_x: u32,
    pub(crate) pixel_y: u32,
    pub(crate) pixel_width: u32,
    pub(crate) pixel_height: u32,
}

/// Live, server-verified typed Ghostex approval bound to the current prompt.
/// Never emitted for generic terminal prompts, OS dialogs, passwords, or stale cards.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TypedApprovalTarget {
    pub(crate) kind: &'static str,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) tool: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tool_use_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    pub(crate) answer_endpoint: &'static str,
    /// `gx-chat-core` display projection for `summary` (compact start+gap+end, full spans, and
    /// labelled markers for hidden/bidi/control/escape characters; CDXC:SessionChat 2026-11-29).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) command_display: Option<ApprovalDisplay>,
    /// Note describing characters gxserver omitted from `summary` before it reached the card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) command_cut: Option<String>,
    /// `gx-chat-core` prose display projection for `reason` (marks bidi/control/zero-width chars).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason_display: Option<ApprovalDisplay>,
    /// What it asks in plain words ("Delete a folder outside the project?").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) question: Option<String>,
    /// What stands under it, the command folded (`gx-chat-core` `questions/plain_step.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) step: Option<serde_json::Value>,
}

fn build_typed_approval_target(
    project_id: &str,
    session_id: &str,
    tool: String,
    summary: Option<String>,
    tool_use_id: Option<String>,
    reason: Option<String>,
    summary_cut_at: Option<usize>,
    summary_omitted_chars: Option<usize>,
) -> TypedApprovalTarget {
    let cuts: Vec<ServerCut> = match summary_cut_at {
        Some(at) => vec![ServerCut {
            at,
            omitted_chars: summary_omitted_chars.unwrap_or(0),
        }],
        None => Vec::new(),
    };
    let command_display = summary
        .as_deref()
        .map(|raw| approval_text::inspect_cut(raw, true, &cuts));
    let command_cut = approval_text::server_cut_note(&cuts);
    let reason_display = reason.as_deref().map(approval_text::inspect_prose);
    TypedApprovalTarget {
        kind: "sessionChatApproval",
        project_id: project_id.to_string(),
        session_id: session_id.to_string(),
        tool,
        summary,
        tool_use_id,
        reason,
        answer_endpoint: "/api/answerSessionChatPrompt",
        command_display,
        command_cut,
        reason_display,
        question: None,
        step: None,
    }
}

#[derive(Clone, Debug)]
struct CapturedSnapshot {
    png_base64: String,
    bytes: usize,
    width: u32,
    height: u32,
    captured_at_ms: u64,
    scope: String,
    display_id: u32,
    display_bounds: WindowBounds,
    window: Option<RemoteScreenWindow>,
}

#[derive(Clone, Debug)]
enum CaptureError {
    HelperMissing,
    WindowClosed(u32),
    WindowProtected(u32),
    NeedsScreenRecording(String),
    Failed(String),
}

/// Computes the normalized and pixel zoom rectangle of `window` inside `display` for a
/// captured PNG of size `png_width x png_height`.
pub(crate) fn compute_zoom_rect(
    window: WindowBounds,
    display: WindowBounds,
    png_width: u32,
    png_height: u32,
) -> Option<ZoomRect> {
    if display.width <= 0.0 || display.height <= 0.0 || png_width == 0 || png_height == 0 {
        return None;
    }
    let rx0 = ((window.x - display.x) / display.width).clamp(0.0, 1.0);
    let ry0 = ((window.y - display.y) / display.height).clamp(0.0, 1.0);
    let rx1 = ((window.x + window.width - display.x) / display.width).clamp(0.0, 1.0);
    let ry1 = ((window.y + window.height - display.y) / display.height).clamp(0.0, 1.0);
    let rw = (rx1 - rx0).max(0.0);
    let rh = (ry1 - ry0).max(0.0);
    if rw <= 0.0 || rh <= 0.0 {
        return None;
    }
    Some(ZoomRect {
        x: rx0,
        y: ry0,
        width: rw,
        height: rh,
        pixel_x: (rx0 * png_width as f64).round() as u32,
        pixel_y: (ry0 * png_height as f64).round() as u32,
        pixel_width: ((rw * png_width as f64).round() as u32).max(1),
        pixel_height: ((rh * png_height as f64).round() as u32).max(1),
    })
}

/// Resolves a currently live, typed Ghostex approval card for `(project_id, session_id)` if
/// one exists right now. Returns `None` if answered, stale, sleeping, or not a typed card.
pub(crate) fn resolve_live_typed_approval(
    paths: &GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<TypedApprovalTarget> {
    let db = open_gxserver_database(paths).ok()?;
    let repository = DomainRepository::new(&db, server_id);
    let session = repository.get_session(project_id, session_id).ok()??;
    let prompt = if crate::acp::session_is_acp(&session) {
        crate::acp::waiting_request::host_front_prompt(project_id, session_id)?
    } else {
        let now = crate::presentation::now_iso();
        if !crate::session_approval::session_holds_approval_card(&session, &now) {
            return None;
        }
        let stored = crate::agents::session_chat_prompt_setting(&session)?;
        parse_stored_session_chat_prompt(&stored)?
    };
    let plain = crate::server::plain_prompt(paths, &session, &prompt);
    match prompt {
        SessionChatInteractivePrompt::Approval {
            tool,
            summary,
            tool_use_id,
            reason,
            summary_cut_at,
            summary_omitted_chars,
            ..
        } => {
            let mut target = build_typed_approval_target(
                project_id,
                session_id,
                tool,
                summary,
                tool_use_id,
                reason,
                summary_cut_at,
                summary_omitted_chars,
            );
            target.question = (plain.as_deref())
                .map(|plain| plain.question.clone())
                .filter(|question| !question.is_empty());
            target.step = plain.map(|plain| {
                let cuts: Vec<ServerCut> = (summary_cut_at.into_iter())
                    .map(|at| ServerCut {
                        at,
                        omitted_chars: summary_omitted_chars.unwrap_or(0),
                    })
                    .collect();
                let command = target.summary.as_deref().unwrap_or_default();
                let cut = target.command_cut.as_deref().unwrap_or_default();
                ghostex_gx_chat_core::questions::plain_step::block(&plain, command, &cuts, cut)
            });
            Some(target)
        }
        SessionChatInteractivePrompt::Question { .. } => None,
    }
}

fn no_store_json(
    endpoint_path: String,
    status: StatusCode,
    body: impl serde::Serialize,
) -> RoutedResponse {
    let mut routed = routed_json(Some(endpoint_path), status, body);
    routed
        .response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    routed
}

fn audit_snapshot(target: &str, outcome: crate::audit::Outcome) {
    crate::audit::record(
        crate::audit::Action::new(
            "remoteScreen.snapshot",
            format!("Captured fresh remote screen snapshot ({target})"),
        )
        .target(target),
        crate::audit::Actor::current(),
        outcome,
        None,
    );
}

async fn capture_window_png(
    window_id: u32,
    max_pixels: u64,
) -> Result<CapturedSnapshot, CaptureError> {
    #[cfg(target_os = "macos")]
    {
        // Try the already-running loopback helper first when available (zero process spawn).
        if let Some(target) = helper::active_target() {
            let uri = format!("/snapshot?window={window_id}&maxPixels={max_pixels}");
            if let Ok((status, headers, bytes)) =
                helper::request_helper(&target, Method::GET, &uri, None).await
            {
                if status == 200 {
                    let width = header_u32(&headers, "x-voxl-width").unwrap_or(0);
                    let height = header_u32(&headers, "x-voxl-height").unwrap_or(0);
                    let captured_at_ms =
                        header_u64(&headers, "x-voxl-captured-at-ms").unwrap_or_else(now_ms);
                    let display_id = header_u32(&headers, "x-voxl-display-id").unwrap_or(0);
                    let display_bounds =
                        header_bounds(&headers, "x-voxl-display-bounds").unwrap_or_default();
                    let window = header_window(&headers, "x-voxl-window-b64");
                    return Ok(CapturedSnapshot {
                        bytes: bytes.len(),
                        png_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
                        width,
                        height,
                        captured_at_ms,
                        scope: "window".to_string(),
                        display_id,
                        display_bounds,
                        window,
                    });
                }
                if let Ok(err_body) = serde_json::from_slice::<Value>(&bytes) {
                    match err_body.get("error").and_then(Value::as_str) {
                        Some("windowClosed") => return Err(CaptureError::WindowClosed(window_id)),
                        Some("windowProtected") => {
                            return Err(CaptureError::WindowProtected(window_id));
                        }
                        Some("needsScreenRecording") => {
                            let msg = err_body
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("Screen Recording permission is off.")
                                .to_string();
                            return Err(CaptureError::NeedsScreenRecording(msg));
                        }
                        // `scopeLocked` falls through to the authorized one-shot helper below.
                        _ => {}
                    }
                }
            }
        }
        tokio::task::spawn_blocking(move || {
            run_helper_snapshot(&format!("--snapshot-window={window_id}"), max_pixels)
        })
        .await
        .map_err(|e| CaptureError::Failed(e.to_string()))?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window_id, max_pixels);
        Err(CaptureError::Failed(
            "Single-window snapshot is currently supported on macOS only.".to_string(),
        ))
    }
}

async fn capture_display_png(
    display_id: Option<u32>,
    max_pixels: u64,
) -> Result<CapturedSnapshot, CaptureError> {
    #[cfg(target_os = "macos")]
    {
        if let Some(target) = helper::active_target() {
            let uri = match display_id {
                Some(did) => format!("/snapshot?display={did}&maxPixels={max_pixels}"),
                None => format!("/snapshot?maxPixels={max_pixels}"),
            };
            if let Ok((200, headers, bytes)) =
                helper::request_helper(&target, Method::GET, &uri, None).await
            {
                let scope = headers
                    .iter()
                    .find(|(k, _)| k == "x-voxl-scope")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("display");
                if scope == "display" {
                    let width = header_u32(&headers, "x-voxl-width").unwrap_or(0);
                    let height = header_u32(&headers, "x-voxl-height").unwrap_or(0);
                    let captured_at_ms =
                        header_u64(&headers, "x-voxl-captured-at-ms").unwrap_or_else(now_ms);
                    let resolved_display = header_u32(&headers, "x-voxl-display-id")
                        .or(display_id)
                        .unwrap_or(0);
                    let display_bounds =
                        header_bounds(&headers, "x-voxl-display-bounds").unwrap_or_default();
                    return Ok(CapturedSnapshot {
                        bytes: bytes.len(),
                        png_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
                        width,
                        height,
                        captured_at_ms,
                        scope: "display".to_string(),
                        display_id: resolved_display,
                        display_bounds,
                        window: None,
                    });
                }
            }
        }
        let flag = match display_id {
            Some(did) => format!("--snapshot-display={did}"),
            None => "--snapshot-display=main".to_string(),
        };
        tokio::task::spawn_blocking(move || run_helper_snapshot(&flag, max_pixels))
            .await
            .map_err(|e| CaptureError::Failed(e.to_string()))?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (display_id, max_pixels);
        // On Linux/Windows, reuse the running helper's `/screenshot` if already active.
        let Some(target) = helper::active_target() else {
            return Err(CaptureError::Failed(
                "No running screen helper available for display snapshot on this platform."
                    .to_string(),
            ));
        };
        match helper::request_helper(&target, Method::GET, "/screenshot", None).await {
            Ok((200, _, bytes)) => Ok(CapturedSnapshot {
                bytes: bytes.len(),
                png_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
                width: 0,
                height: 0,
                captured_at_ms: now_ms(),
                scope: "display".to_string(),
                display_id: display_id.unwrap_or(0),
                display_bounds: WindowBounds::default(),
                window: None,
            }),
            Ok((_, _, bytes)) => Err(CaptureError::Failed(
                String::from_utf8_lossy(&bytes).into_owned(),
            )),
            Err(e) => Err(CaptureError::Failed(e)),
        }
    }
}

#[cfg(target_os = "macos")]
fn run_helper_snapshot(flag: &str, max_pixels: u64) -> Result<CapturedSnapshot, CaptureError> {
    helper::wait_for_helper(Duration::from_secs(60));
    let Some(binary) = helper::helper_binary() else {
        return Err(CaptureError::HelperMissing);
    };
    let mut cmd = crate::platform::process::background_command(&binary);
    cmd.arg(flag)
        .arg(format!("--max-capture-pixels={max_pixels}"));
    let raw = windows::run_oneshot_command(
        cmd,
        SNAPSHOT_TIMEOUT,
        "Timed out capturing fresh screen snapshot.",
    )
    .map_err(CaptureError::Failed)?;
    let stdout = String::from_utf8_lossy(&raw);
    let line = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    let payload: Value = serde_json::from_str(line).map_err(|e| {
        CaptureError::Failed(format!("Invalid snapshot output from screen helper: {e}"))
    })?;
    if payload.get("ok").and_then(Value::as_bool) != Some(true) {
        let code = payload.get("error").and_then(Value::as_str).unwrap_or("");
        let msg = payload
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Snapshot capture failed.")
            .to_string();
        let wid = payload.get("windowId").and_then(Value::as_u64).unwrap_or(0) as u32;
        return Err(match code {
            "windowClosed" => CaptureError::WindowClosed(wid),
            "windowProtected" => CaptureError::WindowProtected(wid),
            "needsScreenRecording" => CaptureError::NeedsScreenRecording(msg),
            _ => CaptureError::Failed(msg),
        });
    }
    parse_cli_snapshot(&payload)
}

#[cfg(any(target_os = "macos", test))]
fn parse_cli_snapshot(payload: &Value) -> Result<CapturedSnapshot, CaptureError> {
    let png_base64 = payload
        .get("pngBase64")
        .and_then(Value::as_str)
        .ok_or_else(|| CaptureError::Failed("Snapshot missing pngBase64.".to_string()))?
        .to_string();
    let bytes = payload
        .get("bytes")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or_else(|| png_base64.len() * 3 / 4);
    let width = payload.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
    let height = payload.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
    let captured_at_ms = payload
        .get("capturedAtMs")
        .and_then(Value::as_u64)
        .unwrap_or_else(now_ms);
    let scope = payload
        .get("scope")
        .and_then(Value::as_str)
        .unwrap_or("window")
        .to_string();
    let display_id = payload
        .get("displayId")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let display_bounds = payload
        .get("displayBounds")
        .cloned()
        .and_then(|v| serde_json::from_value::<WindowBounds>(v).ok())
        .unwrap_or_default();
    let window = payload
        .get("window")
        .cloned()
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::from_value::<RemoteScreenWindow>(v).ok());
    Ok(CapturedSnapshot {
        png_base64,
        bytes,
        width,
        height,
        captured_at_ms,
        scope,
        display_id,
        display_bounds,
        window,
    })
}

#[cfg(target_os = "macos")]
fn header_u32(headers: &[(String, String)], name: &str) -> Option<u32> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .and_then(|(_, v)| v.parse::<u32>().ok())
}

#[cfg(target_os = "macos")]
fn header_u64(headers: &[(String, String)], name: &str) -> Option<u64> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .and_then(|(_, v)| v.parse::<u64>().ok())
}

#[cfg(target_os = "macos")]
fn header_bounds(headers: &[(String, String)], name: &str) -> Option<WindowBounds> {
    let raw = headers.iter().find(|(k, _)| k == name)?.1.as_str();
    let mut parts = raw.split(',').map(|s| s.trim().parse::<f64>().ok());
    Some(WindowBounds {
        x: parts.next()??,
        y: parts.next()??,
        width: parts.next()??,
        height: parts.next()??,
    })
}

#[cfg(target_os = "macos")]
fn header_window(headers: &[(String, String)], name: &str) -> Option<RemoteScreenWindow> {
    let raw = headers.iter().find(|(k, _)| k == name)?.1.as_str();
    let bytes = base64::engine::general_purpose::STANDARD.decode(raw).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// HTTP handler for `/api/remoteScreenSnapshot` (dispatched from `endpoint.rs`).
pub(crate) async fn handle_snapshot_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    params: &Map<String, Value>,
) -> RoutedResponse {
    let fail = |status, code: &str, message: String| {
        no_store_json(
            endpoint_path.clone(),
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
    let checked_epoch = match authorize_screen_caller(&state.paths, caller, false, expected_epoch) {
        Ok(epoch) => epoch,
        Err((status, code, message)) => {
            audit_snapshot("denied", crate::audit::Outcome::Refused(message.clone()));
            return fail(status, code, message);
        }
    };

    let host_mode = windows::remote_screen_notification_target(&state.paths);
    let max_pixels = params
        .get("maxPixels")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_MAX_PIXELS)
        .max(MIN_MAX_PIXELS);

    let project_id = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let notification_id = params
        .get("notificationId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // Resolve live typed Ghostex approval card if (projectId, sessionId) were passed.
    let typed_approval = match (project_id, session_id) {
        (Some(pid), Some(sid)) => {
            let paths = state.paths.clone();
            let server_id = state.metadata.server_id.clone();
            let (pid, sid) = (pid.to_string(), sid.to_string());
            tokio::task::spawn_blocking(move || {
                resolve_live_typed_approval(&paths, &server_id, &pid, &sid)
            })
            .await
            .ok()
            .flatten()
        }
        _ => None,
    };

    let explicit_window_id = params
        .get("windowId")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0);
    let explicit_display_id = params
        .get("displayId")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());

    // Honor the host's notification-target setting. A client cannot widen `windowOnly` to
    // `fullDisplayZoom` for a notification target unless it explicitly asks for a permitted display.
    let effective_mode = match (
        host_mode,
        params
            .get("mode")
            .and_then(Value::as_str)
            .and_then(NotificationTargetMode::parse),
    ) {
        (NotificationTargetMode::WindowOnly, _) => NotificationTargetMode::WindowOnly,
        (NotificationTargetMode::FullDisplayZoom, Some(NotificationTargetMode::WindowOnly)) => {
            NotificationTargetMode::WindowOnly
        }
        (NotificationTargetMode::FullDisplayZoom, _) => NotificationTargetMode::FullDisplayZoom,
    };

    // Case 1: Window target (unified fail-closed identity plan shared across every endpoint:
    // unknown, stale, unpinned, or mismatched window targets always fail closed as `windowClosed`).
    match windows::resolve_window_pin_plan(params, explicit_window_id) {
        windows::WindowPinPlan::Closed(wid) => {
            // Do not erase stored targets on an unverified stale notification: another open
            // to-do may still legitimately point at `wid`. Only a live check drops it.
            audit_snapshot(
                &format!("window:{wid}"),
                crate::audit::Outcome::Refused("windowClosed".into()),
            );
            return no_store_json(
                endpoint_path,
                StatusCode::OK,
                rpc_success(
                    request_id,
                    json!({
                        "status": "windowClosed",
                        "windowId": wid,
                        "pngBase64": Value::Null,
                        "inputEnabled": false,
                        "notificationTargetMode": host_mode.as_str(),
                        "typedApproval": typed_approval,
                    }),
                ),
            );
        }
        windows::WindowPinPlan::Verify {
            window_id: wid,
            expected_pid,
            expected_bundle_id: expected_bundle,
            require_verify,
        } => {
            // Verify identity pins or locate window bounds (required for identity checks and
            // `fullDisplayZoom` zoomRect).
            let verified_window = if require_verify
                || effective_mode == NotificationTargetMode::FullDisplayZoom
            {
                match windows::verify_window(
                    &state.paths,
                    wid,
                    expected_pid,
                    expected_bundle.as_deref(),
                )
                .await
                {
                    Ok(WindowVerifyOutcome::Live(win)) => Some(win),
                    Ok(WindowVerifyOutcome::Closed) => {
                        crate::session_needs_you::window::drop_and_clear_closed_window(state, wid);
                        audit_snapshot(
                            &format!("window:{wid}"),
                            crate::audit::Outcome::Failed("The window was closed.".into()),
                        );
                        return no_store_json(
                            endpoint_path,
                            StatusCode::OK,
                            rpc_success(
                                request_id,
                                json!({
                                    "status": "windowClosed",
                                    "windowId": wid,
                                    "pngBase64": Value::Null,
                                    "inputEnabled": false,
                                    "notificationTargetMode": host_mode.as_str(),
                                    "typedApproval": typed_approval,
                                }),
                            ),
                        );
                    }
                    Ok(WindowVerifyOutcome::Protected) => {
                        crate::session_needs_you::window::drop_and_clear_closed_window(state, wid);
                        audit_snapshot(
                            &format!("window:{wid}"),
                            crate::audit::Outcome::Refused("windowProtected".into()),
                        );
                        return no_store_json(
                            endpoint_path,
                            StatusCode::OK,
                            rpc_success(
                                request_id,
                                json!({
                                    "status": "windowProtected",
                                    "windowId": wid,
                                    "pngBase64": Value::Null,
                                    "inputEnabled": false,
                                    "notificationTargetMode": host_mode.as_str(),
                                    "typedApproval": typed_approval,
                                }),
                            ),
                        );
                    }
                    Ok(WindowVerifyOutcome::Mismatch) => {
                        crate::session_needs_you::window::drop_and_clear_closed_window(state, wid);
                        audit_snapshot(
                            &format!("window:{wid}"),
                            crate::audit::Outcome::Refused("windowMismatch".into()),
                        );
                        return no_store_json(
                            endpoint_path,
                            StatusCode::OK,
                            rpc_success(
                                request_id,
                                json!({
                                    "status": "windowClosed",
                                    "windowId": wid,
                                    "pngBase64": Value::Null,
                                    "inputEnabled": false,
                                    "notificationTargetMode": host_mode.as_str(),
                                    "typedApproval": typed_approval,
                                }),
                            ),
                        );
                    }
                    Err(err) => {
                        let (status, code, msg) = err.into_http_parts();
                        return fail(status, code, msg);
                    }
                }
            } else {
                None
            };

            // Opt-in `fullDisplayZoom` mode: capture the containing display and return exact zoomRect for the window.
            if effective_mode == NotificationTargetMode::FullDisplayZoom {
                let win = verified_window.expect("verified above for FullDisplayZoom");
                match capture_display_png(Some(win.display_id), max_pixels).await {
                    Ok(shot) => {
                        if let Err((status, code, message)) = super::approvals::check_sharing_strict(
                            &state.paths,
                            Some(checked_epoch),
                        ) {
                            audit_snapshot(
                                "epochChanged",
                                crate::audit::Outcome::Refused(message.clone()),
                            );
                            return fail(status, code, message);
                        }
                        let zoom_rect = compute_zoom_rect(
                            win.bounds,
                            shot.display_bounds,
                            shot.width,
                            shot.height,
                        );
                        audit_snapshot(
                            &format!("display:{}:zoomWindow:{}", shot.display_id, win.id),
                            crate::audit::Outcome::Done,
                        );
                        return no_store_json(
                            endpoint_path,
                            StatusCode::OK,
                            rpc_success(
                                request_id,
                                json!({
                                    "status": "ok",
                                    "scope": "display",
                                    "notificationTargetMode": host_mode.as_str(),
                                    "effectiveMode": effective_mode.as_str(),
                                    "inputEnabled": false,
                                    "capturedAtMs": shot.captured_at_ms,
                                    "staleAfterMs": STALE_AFTER_MS,
                                    "width": shot.width,
                                    "height": shot.height,
                                    "bytes": shot.bytes,
                                    "pngBase64": shot.png_base64,
                                    "displayId": shot.display_id,
                                    "displayBounds": shot.display_bounds,
                                    "window": win,
                                    "zoomRect": zoom_rect,
                                    "typedApproval": typed_approval,
                                }),
                            ),
                        );
                    }
                    Err(err) => {
                        return map_capture_error(
                            state,
                            endpoint_path,
                            request_id,
                            host_mode,
                            Some(wid),
                            typed_approval,
                            err,
                        )
                    }
                }
            }

            // Default `windowOnly` mode: capture ONLY the waiting window; desktop stays hidden.
            match capture_window_png(wid, max_pixels).await {
                Ok(shot) => {
                    if let Err((status, code, message)) =
                        super::approvals::check_sharing_strict(&state.paths, Some(checked_epoch))
                    {
                        audit_snapshot(
                            "epochChanged",
                            crate::audit::Outcome::Refused(message.clone()),
                        );
                        return fail(status, code, message);
                    }
                    // Post-capture TOCTOU check: if the window closed and its numeric ID was
                    // recycled between `verify_window` and `capture_window_png`, discard pixels.
                    if expected_pid.is_some() || expected_bundle.is_some() {
                        let still_matches = shot.window.as_ref().is_some_and(|captured| {
                            windows::window_matches_identity(
                                captured,
                                expected_pid,
                                expected_bundle.as_deref(),
                            )
                        });
                        if !still_matches {
                            crate::session_needs_you::window::drop_and_clear_closed_window(
                                state, wid,
                            );
                            audit_snapshot(
                                &format!("window:{wid}"),
                                crate::audit::Outcome::Refused("windowMismatch".into()),
                            );
                            return no_store_json(
                                endpoint_path,
                                StatusCode::OK,
                                rpc_success(
                                    request_id,
                                    json!({
                                        "status": "windowClosed",
                                        "windowId": wid,
                                        "pngBase64": Value::Null,
                                        "inputEnabled": false,
                                        "notificationTargetMode": host_mode.as_str(),
                                        "typedApproval": typed_approval,
                                    }),
                                ),
                            );
                        }
                    }
                    let win_meta = shot.window.or(verified_window);
                    audit_snapshot(&format!("window:{wid}"), crate::audit::Outcome::Done);
                    return no_store_json(
                        endpoint_path,
                        StatusCode::OK,
                        rpc_success(
                            request_id,
                            json!({
                                "status": "ok",
                                "scope": shot.scope,
                                "notificationTargetMode": host_mode.as_str(),
                                "effectiveMode": effective_mode.as_str(),
                                "inputEnabled": false,
                                "capturedAtMs": shot.captured_at_ms,
                                "staleAfterMs": STALE_AFTER_MS,
                                "width": shot.width,
                                "height": shot.height,
                                "bytes": shot.bytes,
                                "pngBase64": shot.png_base64,
                                "displayId": shot.display_id,
                                "window": win_meta,
                                "typedApproval": typed_approval,
                            }),
                        ),
                    );
                }
                Err(err) => {
                    return map_capture_error(
                        state,
                        endpoint_path,
                        request_id,
                        host_mode,
                        Some(wid),
                        typed_approval,
                        err,
                    );
                }
            }
        }
        windows::WindowPinPlan::None => {}
    }

    // Case 2: Explicit display snapshot (user manually picked a display, never a notification
    // fallback when a waiting window is gone or unverified).
    if notification_id.is_none() {
        if let Some(did) = explicit_display_id {
            match capture_display_png(Some(did), max_pixels).await {
                Ok(shot) => {
                    if let Err((status, code, message)) =
                        super::approvals::check_sharing_strict(&state.paths, Some(checked_epoch))
                    {
                        audit_snapshot(
                            "epochChanged",
                            crate::audit::Outcome::Refused(message.clone()),
                        );
                        return fail(status, code, message);
                    }
                    audit_snapshot(&format!("display:{did}"), crate::audit::Outcome::Done);
                    return no_store_json(
                        endpoint_path,
                        StatusCode::OK,
                        rpc_success(
                            request_id,
                            json!({
                                "status": "ok",
                                "scope": "display",
                                "notificationTargetMode": host_mode.as_str(),
                                "effectiveMode": "display",
                                "inputEnabled": false,
                                "capturedAtMs": shot.captured_at_ms,
                                "staleAfterMs": STALE_AFTER_MS,
                                "width": shot.width,
                                "height": shot.height,
                                "bytes": shot.bytes,
                                "pngBase64": shot.png_base64,
                                "displayId": shot.display_id,
                                "displayBounds": shot.display_bounds,
                                "typedApproval": typed_approval,
                            }),
                        ),
                    );
                }
                Err(err) => {
                    return map_capture_error(
                        state,
                        endpoint_path,
                        request_id,
                        host_mode,
                        None,
                        typed_approval,
                        err,
                    );
                }
            }
        }
    }

    // Case 3: Neither a verified window nor an explicit display was requested -> NEVER guess
    // frontmost or widen to the whole desktop. Return `targetUnverified` plus any live typed
    // Ghostex approval card so the phone can show the approval or offer manual picker selection.
    no_store_json(
        endpoint_path,
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "status": "targetUnverified",
                "pngBase64": Value::Null,
                "inputEnabled": false,
                "notificationTargetMode": host_mode.as_str(),
                "typedApproval": typed_approval,
            }),
        ),
    )
}

fn map_capture_error(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    host_mode: NotificationTargetMode,
    window_id: Option<u32>,
    typed_approval: Option<TypedApprovalTarget>,
    err: CaptureError,
) -> RoutedResponse {
    match err {
        CaptureError::WindowClosed(wid) => {
            crate::session_needs_you::window::drop_and_clear_closed_window(
                state,
                window_id.unwrap_or(wid),
            );
            audit_snapshot(
                &format!("window:{wid}"),
                crate::audit::Outcome::Failed("The window was closed.".into()),
            );
            no_store_json(
                endpoint_path,
                StatusCode::OK,
                rpc_success(
                    request_id,
                    json!({
                        "status": "windowClosed",
                        "windowId": window_id.unwrap_or(wid),
                        "pngBase64": Value::Null,
                        "inputEnabled": false,
                        "notificationTargetMode": host_mode.as_str(),
                        "typedApproval": typed_approval,
                    }),
                ),
            )
        }
        CaptureError::WindowProtected(wid) => {
            crate::session_needs_you::window::drop_and_clear_closed_window(
                state,
                window_id.unwrap_or(wid),
            );
            audit_snapshot(
                &format!("window:{wid}"),
                crate::audit::Outcome::Refused("windowProtected".into()),
            );
            no_store_json(
                endpoint_path,
                StatusCode::OK,
                rpc_success(
                    request_id,
                    json!({
                        "status": "windowProtected",
                        "windowId": window_id.unwrap_or(wid),
                        "pngBase64": Value::Null,
                        "inputEnabled": false,
                        "notificationTargetMode": host_mode.as_str(),
                        "typedApproval": typed_approval,
                    }),
                ),
            )
        }
        CaptureError::HelperMissing => no_store_json(
            endpoint_path,
            StatusCode::SERVICE_UNAVAILABLE,
            rpc_error(
                "remoteScreenHelperMissing",
                "This computer's Ghostex has no screen helper.".to_string(),
                Some(request_id),
            ),
        ),
        CaptureError::NeedsScreenRecording(msg) => no_store_json(
            endpoint_path,
            StatusCode::SERVICE_UNAVAILABLE,
            rpc_error(diagnose::NEEDS_SCREEN_RECORDING, msg, Some(request_id)),
        ),
        CaptureError::Failed(msg) => no_store_json(
            endpoint_path,
            StatusCode::BAD_GATEWAY,
            rpc_error("remoteScreenFailed", msg, Some(request_id)),
        ),
    }
}

#[cfg(test)]
#[path = "snapshot_tests.rs"]
mod tests;
