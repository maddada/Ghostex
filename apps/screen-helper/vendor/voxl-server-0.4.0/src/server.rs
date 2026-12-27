//! HTTP + WebSocket front end. Serves the embedded web client and the media/input socket.

use crate::hub::{Client, Hub, Out};
use crate::input::InputEvent;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use bytes::Bytes;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct AppState {
    pub hub: Arc<Hub>,
    pub audio: bool,
    pub epoch: Instant,
    pub files: Arc<crate::files::Files>,
    pub mic: Option<std::sync::mpsc::Sender<crate::mic::MicMsg>>,
    /// Resizing was enabled; hub.resize_max tracks the current display's capability.
    pub resize: bool,
    /// Viewers only watch: input, clipboard writes and the microphone are refused (--read-only).
    pub read_only: bool,
    /// Ghostex: the second way for the picture to far-away viewers; None: off (--direct).
    pub direct: Option<Arc<crate::direct::Config>>,
    pub recorder: Arc<crate::record::Recorder>,
    /// The web client's page, with its title filled in (`index_html`).
    pub index: Bytes,
    /// The page's icon and its content type (--favicon).
    pub favicon: Bytes,
    pub favicon_type: &'static str,
}

/// The web client's page, titled `title` (--title): the browser tab, and the name of
/// the app if a viewer installs it.
pub fn index_html(title: &str) -> Bytes {
    let mut escaped = String::with_capacity(title.len());
    for c in title.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            c => escaped.push(c),
        }
    }
    Bytes::from(include_str!("../web/index.html").replace("{{title}}", &escaped))
}

/// The page's icon (--favicon): that file's bytes and content type, or voxl's own icon.
pub fn favicon(path: Option<&str>) -> Result<(Bytes, &'static str), String> {
    let Some(path) = path else {
        return Ok((
            Bytes::from_static(include_bytes!("../web/favicon.ico")),
            "image/x-icon",
        ));
    };
    let ctype = match Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("ico") => "image/x-icon",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        _ => {
            return Err(format!(
                "--favicon {path}: expected an .ico, .png, .gif, .webp or .svg file"
            ))
        }
    };
    let bytes = std::fs::read(path).map_err(|e| format!("--favicon {path}: {e}"))?;
    Ok((Bytes::from(bytes), ctype))
}

async fn favicon_route(State(s): State<AppState>) -> Response {
    (
        [
            (header::CONTENT_TYPE, s.favicon_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        s.favicon,
    )
        .into_response()
}

async fn index(State(s): State<AppState>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        s.index,
    )
        .into_response()
}

macro_rules! asset {
    ($name:literal, $ctype:literal) => {
        get(|| async {
            (
                [
                    (header::CONTENT_TYPE, $ctype),
                    (header::CACHE_CONTROL, "no-cache"),
                ],
                include_bytes!(concat!("../web/", $name)).as_slice(),
            )
        })
    };
}

/// Scripts bundled from web/src by build.rs.
macro_rules! bundled {
    ($name:literal) => {
        get(|| async {
            (
                [
                    (header::CONTENT_TYPE, "text/javascript"),
                    (header::CACHE_CONTROL, "no-cache"),
                ],
                include_bytes!(concat!(env!("OUT_DIR"), "/web/", $name)).as_slice(),
            )
        })
    };
}

pub fn router(state: AppState) -> Router {
    use crate::files;
    let file_routes = Router::new()
        .route("/files/list", get(files::list))
        .route("/files/download", get(files::download))
        .route("/files/upload", axum::routing::put(files::upload))
        .with_state(state.files.clone());
    use crate::record;
    let record_routes = Router::new()
        .route("/screenshot", get(record::screenshot))
        .route("/record", get(record::record))
        .route("/record/start", axum::routing::post(record::start))
        .route("/record/stop", axum::routing::post(record::stop))
        .with_state(state.recorder.clone());
    let wait_routes = Router::new()
        .route("/wait", get(crate::wait::wait))
        .with_state(state.hub.clone());
    Router::new()
        .route("/", get(index))
        .route("/index.html", get(index))
        .route("/client.js", bundled!("client.js"))
        .route("/worker.js", bundled!("worker.js"))
        .route("/audio.js", bundled!("audio.js"))
        .route("/mic.js", bundled!("mic.js"))
        .route("/favicon.ico", get(favicon_route))
        .route("/inter.woff2", asset!("inter.woff2", "font/woff2"))
        .route("/healthz", get(|| async { "ok" }))
        .route("/stats", get(stats))
        .route("/displays", get(get_displays).post(switch_display_http))
        .route("/windows", get(get_windows).post(switch_window_http))
        .route("/snapshot", get(get_snapshot_http))
        .route("/input", axum::routing::post(post_input))
        .route("/audio-input", get(get_audio_input).post(post_audio_input))
        .route("/ws", get(ws_handler))
        .with_state(state)
        .merge(file_routes)
        .merge(record_routes)
        .merge(wait_routes)
}

/// The computer's default input and its inputs, as `ghostex-screen --ghostex-input=get` prints them.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: the input switches on every press and goes back after the last word, so it must take milliseconds: gxserver asks this running helper (`GET` / `POST /audio-input`) instead of starting a new `--ghostex-input=` process each time (~250 ms). The one-shot stays for when no helper runs (gxserver start, a helper that died).
async fn get_audio_input() -> Response {
    let body = tokio::task::spawn_blocking(audio_inputs_json)
        .await
        .unwrap_or_else(|_| "{\"default\":null,\"inputs\":[]}".to_string());
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// `{"set":"<uid>"}` makes that input the computer's default: `{"ok":true}` or
/// `{"ok":false,"error":"…"}`, as `--ghostex-input=set:<uid>` prints it.
///
/// Only the embedding program calls it (Ghostex's proxy keeps every viewer away from it), so
/// `--read-only`, which is about viewers, does not apply: a helper started for a watching viewer
/// must still let the program give the user's own microphone back.
async fn post_audio_input(axum::Json(payload): axum::Json<serde_json::Value>) -> Response {
    let Some(uid) = payload
        .get("set")
        .and_then(|v| v.as_str())
        .map(str::to_string)
    else {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            [(header::CONTENT_TYPE, "application/json")],
            "{\"ok\":false,\"error\":\"missing set\"}",
        )
            .into_response();
    };
    let body = tokio::task::spawn_blocking(move || set_audio_input_json(&uid))
        .await
        .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"helper task failed\"}".to_string());
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

fn audio_inputs_json() -> String {
    #[cfg(target_os = "macos")]
    {
        crate::mac_inputs_json()
    }
    #[cfg(not(target_os = "macos"))]
    {
        "{\"default\":null,\"inputs\":[]}".to_string()
    }
}

fn set_audio_input_json(uid: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        crate::set_mac_default_input_json(uid)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = uid;
        "{\"ok\":false,\"error\":\"unsupported\"}".to_string()
    }
}

async fn get_displays(State(s): State<AppState>) -> Response {
    let extra = s.hub.hello_extra.lock();
    let body = extra
        .get("displays")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({ "selected": 0, "available": [] }));
    (
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn switch_display_http(
    State(s): State<AppState>,
    axum::Json(payload): axum::Json<serde_json::Value>,
) -> Response {
    if s.read_only {
        return (
            axum::http::StatusCode::FORBIDDEN,
            "view-only session cannot switch displays",
        )
            .into_response();
    }
    let Some(id) = payload.get("id").and_then(|v| v.as_u64()).map(|v| v as u32) else {
        return (axum::http::StatusCode::BAD_REQUEST, "missing display id").into_response();
    };
    #[cfg(target_os = "macos")]
    if crate::mac::window_scope_locked() {
        return (
            axum::http::StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({
                "ok": false,
                "error": "scopeUpgradeRequired",
                "message": "display switch requires explicit scope upgrade",
            })
            .to_string(),
        )
            .into_response();
    }
    #[cfg(target_os = "macos")]
    let res = crate::mac::request_display(&s.hub, id, u64::MAX);
    #[cfg(target_os = "linux")]
    let res = crate::linux::request_display(&s.hub, id, u64::MAX);
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let res: Result<bool, String> =
        Err("display switching is not available on this platform yet".into());
    match res {
        Ok(switched) => (
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({ "ok": true, "switched": switched, "id": id }).to_string(),
        )
            .into_response(),
        Err(e) => (
            axum::http::StatusCode::BAD_REQUEST,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({ "ok": false, "error": e }).to_string(),
        )
            .into_response(),
    }
}

async fn get_windows() -> Response {
    #[cfg(target_os = "macos")]
    {
        let res = tokio::task::spawn_blocking(crate::mac::windows::list_windows_for_viewer).await;
        return match res {
            Ok(Ok(windows)) => {
                let source = crate::mac::capture_source_info();
                let selected_window_id = match crate::mac::capture_target() {
                    crate::mac::CaptureTarget::Window(id) => Some(id),
                    crate::mac::CaptureTarget::Display(_) => None,
                };
                (
                    [
                        (header::CONTENT_TYPE, "application/json"),
                        (header::CACHE_CONTROL, "no-store"),
                    ],
                    serde_json::json!({
                        "windows": windows,
                        "selectedWindowId": selected_window_id,
                        "source": source,
                        "windowCaptureSupported": true,
                        "scopeLocked": crate::mac::window_scope_locked(),
                    })
                    .to_string(),
                )
                    .into_response()
            }
            Ok(Err(err)) => {
                let status = match err {
                    crate::mac::windows::WindowLookupError::PermissionDenied(_) => {
                        axum::http::StatusCode::SERVICE_UNAVAILABLE
                    }
                    _ => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                };
                (
                    status,
                    [(header::CONTENT_TYPE, "application/json")],
                    serde_json::json!({
                        "error": err.code(),
                        "message": err.message(),
                    })
                    .to_string(),
                )
                    .into_response()
            }
            Err(err) => (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CONTENT_TYPE, "application/json")],
                serde_json::json!({ "error": "failed", "message": err.to_string() }).to_string(),
            )
                .into_response(),
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        (
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            serde_json::json!({
                "windows": [],
                "selectedWindowId": serde_json::Value::Null,
                "windowCaptureSupported": false,
                "scopeLocked": false,
            })
            .to_string(),
        )
            .into_response()
    }
}

async fn switch_window_http(
    State(s): State<AppState>,
    axum::Json(payload): axum::Json<serde_json::Value>,
) -> Response {
    if s.read_only {
        return (
            axum::http::StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({
                "ok": false,
                "error": "readOnly",
                "message": "view-only session cannot switch windows",
            })
            .to_string(),
        )
            .into_response();
    }
    let Some(id) = payload
        .get("id")
        .or_else(|| payload.get("windowId"))
        .and_then(|v| v.as_u64())
        .map(|v| v as u32)
    else {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({ "ok": false, "error": "badRequest", "message": "missing window id" })
                .to_string(),
        )
            .into_response();
    };
    #[cfg(target_os = "macos")]
    {
        // Listing the windows can take macOS seconds.
        let res =
            tokio::task::spawn_blocking(move || crate::mac::request_window(&s.hub, id, u64::MAX))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
        return match res {
            Ok(switched) => (
                [(header::CONTENT_TYPE, "application/json")],
                serde_json::json!({ "ok": true, "switched": switched, "id": id }).to_string(),
            )
                .into_response(),
            Err(e) => {
                let (status, code) = if e.contains("protected") {
                    (axum::http::StatusCode::FORBIDDEN, "windowProtected")
                } else if e.contains("locked") {
                    (axum::http::StatusCode::FORBIDDEN, "scopeLocked")
                } else if e.contains("closed") {
                    (axum::http::StatusCode::NOT_FOUND, "windowClosed")
                } else {
                    (axum::http::StatusCode::BAD_REQUEST, "windowSwitchFailed")
                };
                (
                    status,
                    [(header::CONTENT_TYPE, "application/json")],
                    serde_json::json!({ "ok": false, "error": code, "message": e }).to_string(),
                )
                    .into_response()
            }
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = id;
        (
            axum::http::StatusCode::NOT_IMPLEMENTED,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({
                "ok": false,
                "error": "unsupported",
                "message": "single-window capture is not available on this platform yet",
            })
            .to_string(),
        )
            .into_response()
    }
}

async fn get_snapshot_http(
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    #[cfg(target_os = "macos")]
    {
        let window_id = match query.get("window") {
            Some(raw) => match raw.trim().parse::<u32>() {
                Ok(id) => Some(id),
                Err(_) => {
                    return (
                        axum::http::StatusCode::BAD_REQUEST,
                        [(header::CONTENT_TYPE, "application/json")],
                        serde_json::json!({ "error": "badRequest", "message": "invalid window id" })
                            .to_string(),
                    )
                        .into_response();
                }
            },
            None => None,
        };
        let display_id = match query.get("display") {
            Some(raw) => match raw.trim().parse::<u32>() {
                Ok(id) => Some(id),
                Err(_) => {
                    return (
                        axum::http::StatusCode::BAD_REQUEST,
                        [(header::CONTENT_TYPE, "application/json")],
                        serde_json::json!({ "error": "badRequest", "message": "invalid display id" })
                            .to_string(),
                    )
                        .into_response();
                }
            },
            None => None,
        };
        let max_pixels = query
            .get("maxPixels")
            .and_then(|raw| raw.trim().parse::<u64>().ok());

        // Enforce single-window scope lock so a window-scoped ticket cannot snapshot another
        // window or any display through the proxy.
        if let Some(locked_wid) = crate::mac::locked_window_id() {
            if display_id.is_some() || window_id.is_some_and(|w| w != locked_wid) {
                return (
                    axum::http::StatusCode::FORBIDDEN,
                    [(header::CONTENT_TYPE, "application/json")],
                    serde_json::json!({
                        "error": "scopeLocked",
                        "message": "snapshot outside locked window scope is forbidden",
                    })
                    .to_string(),
                )
                    .into_response();
            }
        }

        let target_window = window_id.or_else(|| match crate::mac::capture_target() {
            crate::mac::CaptureTarget::Window(id) if display_id.is_none() => Some(id),
            _ => None,
        });
        let target_display = display_id.or_else(|| match crate::mac::capture_target() {
            crate::mac::CaptureTarget::Display(id) if target_window.is_none() => Some(id),
            _ => None,
        });

        let result = tokio::task::spawn_blocking(move || {
            if let Some(wid) = target_window {
                crate::mac::windows::capture_window_snapshot(wid, max_pixels)
            } else {
                crate::mac::windows::capture_display_snapshot(target_display, max_pixels)
            }
        })
        .await;

        return match result {
            Ok(Ok(shot)) => {
                let mut res = (
                    [
                        (header::CONTENT_TYPE, "image/png"),
                        (header::CACHE_CONTROL, "no-store"),
                    ],
                    shot.png,
                )
                    .into_response();
                let headers = res.headers_mut();
                headers.insert("x-voxl-width", header::HeaderValue::from(shot.width));
                headers.insert("x-voxl-height", header::HeaderValue::from(shot.height));
                headers.insert(
                    "x-voxl-captured-at-ms",
                    header::HeaderValue::from(shot.captured_at_ms),
                );
                headers.insert("x-voxl-scope", header::HeaderValue::from_static(shot.scope));
                headers.insert(
                    "x-voxl-display-id",
                    header::HeaderValue::from(shot.display_id),
                );
                if let Ok(bounds_val) = header::HeaderValue::from_str(&format!(
                    "{},{},{},{}",
                    shot.display_bounds.x,
                    shot.display_bounds.y,
                    shot.display_bounds.width,
                    shot.display_bounds.height
                )) {
                    headers.insert("x-voxl-display-bounds", bounds_val);
                }
                if let Some(win) = &shot.window {
                    headers.insert("x-voxl-window-id", header::HeaderValue::from(win.id));
                    if let Ok(json_bytes) = serde_json::to_vec(win) {
                        use base64::Engine as _;
                        let encoded = base64::engine::general_purpose::STANDARD.encode(json_bytes);
                        if let Ok(val) = header::HeaderValue::from_str(&encoded) {
                            headers.insert("x-voxl-window-b64", val);
                        }
                    }
                }
                res
            }
            Ok(Err(err)) => {
                let status = match err {
                    crate::mac::windows::WindowLookupError::Closed(_) => {
                        axum::http::StatusCode::NOT_FOUND
                    }
                    crate::mac::windows::WindowLookupError::Protected(_) => {
                        axum::http::StatusCode::FORBIDDEN
                    }
                    crate::mac::windows::WindowLookupError::PermissionDenied(_) => {
                        axum::http::StatusCode::SERVICE_UNAVAILABLE
                    }
                    crate::mac::windows::WindowLookupError::Failed(_) => {
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR
                    }
                };
                (
                    status,
                    [
                        (header::CONTENT_TYPE, "application/json"),
                        (header::CACHE_CONTROL, "no-store"),
                    ],
                    serde_json::json!({
                        "error": err.code(),
                        "message": err.message(),
                    })
                    .to_string(),
                )
                    .into_response()
            }
            Err(err) => (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CONTENT_TYPE, "application/json")],
                serde_json::json!({ "error": "failed", "message": err.to_string() }).to_string(),
            )
                .into_response(),
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = query;
        (
            axum::http::StatusCode::NOT_IMPLEMENTED,
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::json!({
                "error": "unsupported",
                "message": "direct window snapshot is not available on this platform yet",
            })
            .to_string(),
        )
            .into_response()
    }
}

async fn post_input(
    State(s): State<AppState>,
    axum::Json(payload): axum::Json<serde_json::Value>,
) -> Response {
    if s.read_only {
        return (
            axum::http::StatusCode::FORBIDDEN,
            "view-only session refuses input",
        )
            .into_response();
    }
    let Some(tx) = s.hub.input.lock().clone() else {
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "input channel is unavailable",
        )
            .into_response();
    };
    let action = payload.get("action").and_then(|v| v.as_str()).unwrap_or("");
    #[cfg(target_os = "macos")]
    let single_window_geom = (*crate::mac::GEOMETRY.lock()).filter(|g| g.window.is_some());
    #[cfg(target_os = "macos")]
    if let Some(geom) = single_window_geom {
        let wid = geom.window.unwrap();
        let preflight = match action {
            "move" => {
                let Some(x) = payload.get("x").and_then(|v| v.as_i64()).map(|v| v as i32) else {
                    return (axum::http::StatusCode::BAD_REQUEST, "missing x").into_response();
                };
                let Some(y) = payload.get("y").and_then(|v| v.as_i64()).map(|v| v as i32) else {
                    return (axum::http::StatusCode::BAD_REQUEST, "missing y").into_response();
                };
                tokio::task::spawn_blocking(move || {
                    crate::mac::windows::preflight_window_pointer(geom, x, y, false, false)
                        .map(|_| ())
                })
                .await
            }
            "click" | "doubleClick" => {
                let Some(x) = payload.get("x").and_then(|v| v.as_i64()).map(|v| v as i32) else {
                    return (axum::http::StatusCode::BAD_REQUEST, "missing x").into_response();
                };
                let Some(y) = payload.get("y").and_then(|v| v.as_i64()).map(|v| v as i32) else {
                    return (axum::http::StatusCode::BAD_REQUEST, "missing y").into_response();
                };
                tokio::task::spawn_blocking(move || {
                    crate::mac::windows::preflight_window_pointer(geom, x, y, true, false)
                        .map(|_| ())
                })
                .await
            }
            "scroll" => {
                let x = payload
                    .get("x")
                    .and_then(|v| v.as_i64())
                    .map(|v| v as i32)
                    .unwrap_or((geom.width / 2) as i32);
                let y = payload
                    .get("y")
                    .and_then(|v| v.as_i64())
                    .map(|v| v as i32)
                    .unwrap_or(40);
                tokio::task::spawn_blocking(move || {
                    crate::mac::windows::preflight_window_pointer(geom, x, y, true, false)
                        .map(|_| ())
                })
                .await
            }
            "type" => {
                tokio::task::spawn_blocking(move || {
                    crate::mac::windows::preflight_window_keyboard(geom, true)
                })
                .await
            }
            "key" => {
                let blocked = payload.get("key").and_then(|v| v.as_str()).and_then(|key| {
                    let parts: Vec<&str> = key
                        .split('+')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect();
                    let mut mod_flags = 0u64;
                    let mut main_ks = None;
                    for (i, part) in parts.iter().enumerate() {
                        if i + 1 < parts.len() {
                            if let Some(m) = named_key_to_keysym(part) {
                                mod_flags |= crate::mac::input::modifier_flag_for_keysym(m);
                            }
                        } else {
                            main_ks = named_key_to_keysym(part);
                        }
                    }
                    main_ks.and_then(|ks| {
                        crate::mac::input::is_blocked_single_window_shortcut(ks, mod_flags)
                    })
                });
                if let Some(detail) = blocked {
                    Ok(Err(crate::mac::windows::InputRefusal::simple(
                        "systemShortcutBlocked",
                        detail,
                    )))
                } else {
                    tokio::task::spawn_blocking(move || {
                        crate::mac::windows::preflight_window_keyboard(geom, true)
                    })
                    .await
                }
            }
            _ => Ok(Ok(())),
        };
        if let Ok(Err(refusal)) = preflight {
            let _ = tx.send(InputEvent::ReleaseAll);
            crate::mac::set_input_refusal(Some(refusal.to_json()));
            crate::notify_input_refused(wid, &refusal);
            let status = match refusal.reason {
                "protected" | "needsAccessibility" => axum::http::StatusCode::FORBIDDEN,
                "closed" => axum::http::StatusCode::NOT_FOUND,
                _ => axum::http::StatusCode::CONFLICT,
            };
            let mut body = serde_json::json!({
                "ok": false,
                "error": refusal.reason,
                "message": refusal.detail,
            });
            if let Some(by) = refusal.covered_by {
                body["coveredBy"] = serde_json::json!(by);
            }
            return (
                status,
                [(header::CONTENT_TYPE, "application/json")],
                body.to_string(),
            )
                .into_response();
        }
    }
    match action {
        "move" => {
            let Some(x) = payload.get("x").and_then(|v| v.as_i64()).map(|v| v as i32) else {
                return (axum::http::StatusCode::BAD_REQUEST, "missing x").into_response();
            };
            let Some(y) = payload.get("y").and_then(|v| v.as_i64()).map(|v| v as i32) else {
                return (axum::http::StatusCode::BAD_REQUEST, "missing y").into_response();
            };
            let _ = tx.send(InputEvent::Move { x, y });
        }
        "click" | "doubleClick" => {
            let Some(x) = payload.get("x").and_then(|v| v.as_i64()).map(|v| v as i32) else {
                return (axum::http::StatusCode::BAD_REQUEST, "missing x").into_response();
            };
            let Some(y) = payload.get("y").and_then(|v| v.as_i64()).map(|v| v as i32) else {
                return (axum::http::StatusCode::BAD_REQUEST, "missing y").into_response();
            };
            let button = match payload
                .get("button")
                .and_then(|v| v.as_str())
                .unwrap_or("left")
            {
                "middle" => 2u8,
                "right" => 3u8,
                _ => 1u8,
            };
            let taps = if action == "doubleClick" { 2 } else { 1 };
            let _ = tx.send(InputEvent::Move { x, y });
            for i in 0..taps {
                let _ = tx.send(InputEvent::Button { button, down: true });
                tokio::time::sleep(Duration::from_millis(25)).await;
                let _ = tx.send(InputEvent::Button {
                    button,
                    down: false,
                });
                if i + 1 < taps {
                    tokio::time::sleep(Duration::from_millis(45)).await;
                }
            }
        }
        "scroll" => {
            let dx = payload.get("dx").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let dy = payload.get("dy").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let _ = tx.send(InputEvent::ScrollPx { dx, dy });
        }
        "type" => {
            let Some(text) = payload.get("text").and_then(|v| v.as_str()) else {
                return (axum::http::StatusCode::BAD_REQUEST, "missing text").into_response();
            };
            for ch in text.chars().take(4096) {
                if let Some(ks) = char_to_keysym_http(ch) {
                    let _ = tx.send(InputEvent::Key {
                        keysym: ks,
                        down: true,
                    });
                    tokio::time::sleep(Duration::from_millis(8)).await;
                    let _ = tx.send(InputEvent::Key {
                        keysym: ks,
                        down: false,
                    });
                }
            }
        }
        "key" => {
            let Some(key) = payload.get("key").and_then(|v| v.as_str()) else {
                return (axum::http::StatusCode::BAD_REQUEST, "missing key").into_response();
            };
            let parts: Vec<&str> = key
                .split('+')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let mut mods = Vec::new();
            let mut main_ks = None;
            for (i, part) in parts.iter().enumerate() {
                if i + 1 < parts.len() {
                    if let Some(m) = named_key_to_keysym(part) {
                        mods.push(m);
                    }
                } else {
                    main_ks = named_key_to_keysym(part);
                }
            }
            let Some(main_ks) = main_ks else {
                return (axum::http::StatusCode::BAD_REQUEST, "unknown key").into_response();
            };
            for &m in &mods {
                let _ = tx.send(InputEvent::Key {
                    keysym: m,
                    down: true,
                });
            }
            let _ = tx.send(InputEvent::Key {
                keysym: main_ks,
                down: true,
            });
            tokio::time::sleep(Duration::from_millis(20)).await;
            let _ = tx.send(InputEvent::Key {
                keysym: main_ks,
                down: false,
            });
            for &m in mods.iter().rev() {
                let _ = tx.send(InputEvent::Key {
                    keysym: m,
                    down: false,
                });
            }
        }
        _ => {
            return (axum::http::StatusCode::BAD_REQUEST, "unknown input action").into_response();
        }
    }
    (
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({ "ok": true }).to_string(),
    )
        .into_response()
}

fn char_to_keysym_http(ch: char) -> Option<u32> {
    match ch {
        '\n' | '\r' => Some(0xff0d),
        '\t' => Some(0xff09),
        c => {
            let cp = c as u32;
            if (0x20..=0x7e).contains(&cp) || (0xa0..=0xff).contains(&cp) {
                Some(cp)
            } else if cp > 0xff {
                Some(0x0100_0000 | cp)
            } else {
                None
            }
        }
    }
}

fn named_key_to_keysym(name: &str) -> Option<u32> {
    match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(0xff0d),
        "backspace" => Some(0xff08),
        "tab" => Some(0xff09),
        "esc" | "escape" => Some(0xff1b),
        "space" => Some(0x0020),
        "delete" | "del" => Some(0xffff),
        "insert" | "ins" => Some(0xff63),
        "home" => Some(0xff50),
        "end" => Some(0xff57),
        "pageup" | "pgup" => Some(0xff55),
        "pagedown" | "pgdn" => Some(0xff56),
        "left" => Some(0xff51),
        "up" => Some(0xff52),
        "right" => Some(0xff53),
        "down" => Some(0xff54),
        "shift" => Some(0xffe1),
        "ctrl" | "control" => Some(0xffe3),
        "alt" | "option" => Some(0xffe9),
        "super" | "meta" | "cmd" | "command" | "win" => Some(0xffeb),
        "f1" => Some(0xffbe),
        "f2" => Some(0xffbf),
        "f3" => Some(0xffc0),
        "f4" => Some(0xffc1),
        "f5" => Some(0xffc2),
        "f6" => Some(0xffc3),
        "f7" => Some(0xffc4),
        "f8" => Some(0xffc5),
        "f9" => Some(0xffc6),
        "f10" => Some(0xffc7),
        "f11" => Some(0xffc8),
        "f12" => Some(0xffc9),
        other => {
            let mut chars = other.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => char_to_keysym_http(ch),
                _ => None,
            }
        }
    }
}

async fn stats(State(s): State<AppState>) -> Response {
    let st = &s.hub.stats;
    let clients: Vec<_> = s
        .hub
        .clients
        .lock()
        .iter()
        .map(|c| {
            let now = Instant::now();
            let (n, age) = c.backlog();
            serde_json::json!({"id": c.id, "video": c.video.load(Ordering::Relaxed), "audio": c.audio.load(Ordering::Relaxed), "inflight": n, "oldest_ms": age,
                "min_rtt_ms": c.min_rtt_ms.load(Ordering::Relaxed), "recent_rtt_ms": c.current_rtt_ms(), "queue_ms": c.effective_queue_ms(now) as u64, "net_queue_ms": c.effective_net_queue_ms(now) as u64, "weak_link": c.is_weak_link(), "delivered_kbps": (c.delivered.lock().rate_bps / 1000.0) as u64, "supports_hevc": c.supports_hevc.load(Ordering::Relaxed),
                "direct": c.direct_on.load(Ordering::Relaxed), "loss_permille": c.loss_permille.load(Ordering::Relaxed)})
        })
        .collect();
    let vinfo = crate::video::telemetry_snapshot();
    let body = serde_json::json!({
        "captured": st.captured.load(Ordering::Relaxed),
        "encoded": st.encoded.load(Ordering::Relaxed),
        "bytes": st.bytes.load(Ordering::Relaxed),
        "encode_us_total": st.encode_us.load(Ordering::Relaxed),
        "grab_us_total": st.grab_us.load(Ordering::Relaxed),
        "convert_us_total": st.convert_us.load(Ordering::Relaxed),
        "flow_blocked": st.flow_blocked.load(Ordering::Relaxed),
        "paintovers": st.paintovers.load(Ordering::Relaxed),
        "keyframes": st.keyframes.load(Ordering::Relaxed),
        "refines": st.refines.load(Ordering::Relaxed),
        "target_kbps": s.hub.target_kbps.load(Ordering::Relaxed),
        "damage_events": crate::capture::DAMAGE_EVENTS.load(Ordering::Relaxed),
        "damage_wait_us_total": st.damage_wait_us.load(Ordering::Relaxed),
        "send_lat_us_total": st.send_lat_us.load(Ordering::Relaxed),
        "encoder": vinfo.encoder,
        "codec": vinfo.codec,
        "hardware_encoder": vinfo.hardware,
        "zero_copy_frames": vinfo.zero_copy_frames,
        "codec_switches": vinfo.codec_switches,
        "weak_link": vinfo.weak_link,
        "mic": crate::mic::snapshot_json(),
        "clients": clients,
    });
    (
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn ws_handler(ws: WebSocketUpgrade, State(s): State<AppState>) -> Response {
    ws.max_message_size(64 << 20)
        // Ghostex: a large paste comes in one frame, and the default of 16 MB ended the connection.
        .max_frame_size(64 << 20)
        .on_upgrade(move |socket| handle_socket(socket, s))
}

async fn handle_socket(socket: WebSocket, s: AppState) {
    use futures_util::{SinkExt, StreamExt};
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Out>();
    let client = {
        // New connections must not receive the old geometry during a display change.
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let input = s.hub.input.lock();
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if input.is_none() && s.hub.input_floor.load(Ordering::Relaxed) != 0 {
            return;
        }
        s.hub.add_client(tx)
    };
    // Dropped when this function returns, after `remove_client`, whatever ended the socket.
    let _presence = crate::presence::ViewerPresence::enter();
    log::info!("client {} connected", client.id);
    s.hub.send_hello(&client);
    if let Some(c) = s.hub.cursor.lock().clone() {
        client.send(Out::Bin(c));
    }
    let listener = client.clone();
    let writer = tokio::spawn(async move {
        let dbg = std::env::var("VOXL_DEBUG_MARKER").is_ok();
        // Ghostex: the direct route in use, and its number, which changes whenever the picture
        // starts over: what is still on the way there then belongs to an older one.
        let mut route: Option<crate::direct::Handle> = None;
        let mut number = 0u8;
        while let Some(m) = rx.recv().await {
            let t = Instant::now();
            let mut tell = false;
            let big = matches!(&m, Out::Bin(b) if b.len() > 2000);
            let msg = match m {
                Out::Bin(b) => match &route {
                    Some(route) if b.first() == Some(&0x01) => {
                        // An ended route says so with an `Out::Direct` of its own.
                        let _ = route.send(crate::direct::In::Picture(number, b));
                        continue;
                    }
                    _ => Message::Binary(b),
                },
                Out::Audio(b) => {
                    listener.audio_queued.fetch_sub(1, Ordering::Relaxed);
                    // Turned off since it was queued.
                    if !crate::audio_out::allowed()
                        || listener.audio.load(Ordering::Relaxed) == crate::audio_out::OFF
                    {
                        continue;
                    }
                    Message::Binary(b)
                }
                Out::Text(t) => Message::Text(t.into()),
                Out::Hello(t) => {
                    tell = route.is_some();
                    number = number.wrapping_add(tell as u8);
                    Message::Text(t.into())
                }
                Out::Direct(to) => {
                    route = to;
                    number = number.wrapping_add(1);
                    Message::Text(route_message(route.is_some(), number).into())
                }
            };
            if sink.send(msg).await.is_err() {
                break;
            }
            if tell
                && sink
                    .send(Message::Text(route_message(true, number).into()))
                    .await
                    .is_err()
            {
                break;
            }
            if dbg && big {
                log::info!(
                    "ws send took {} us (queued {})",
                    t.elapsed().as_micros(),
                    rx.len()
                );
            }
        }
    });
    let pinger = {
        let c = client.clone();
        let epoch = s.epoch;
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_millis(500));
            let mut ticks = 0u32;
            loop {
                iv.tick().await;
                ticks = ticks.wrapping_add(1);
                // A viewer that answers nothing is asked every 5 s, so little queues up for it.
                if c.stalled.load(Ordering::Relaxed) && ticks % 10 != 0 {
                    continue;
                }
                let t = epoch.elapsed().as_micros() as u64;
                c.send(Out::Text(format!("{{\"t\":\"ping\",\"s\":{t}}}")));
            }
        })
    };
    let mut rtts: std::collections::VecDeque<u32> = Default::default();
    while let Some(Ok(msg)) = stream.next().await {
        if client.heard() {
            s.hub.wake();
        }
        match msg {
            Message::Text(t) => handle_text(&s, &client, t.as_str(), &mut rtts),
            // Every binary message from a viewer acts on the desktop (clipboard images,
            // microphone audio), so a read-only viewer's are all dropped.
            Message::Binary(_) if s.read_only => {}
            // 0x11: clipboard image (PNG) pasted on the client.
            Message::Binary(b) if b.first() == Some(&0x11) && b.len() > 1 => {
                send_input(
                    &s.hub,
                    &client,
                    InputEvent::Clipboard(crate::desktop::ClipContent::Image(b[1..].to_vec())),
                );
            }
            // 0x12: microphone Opus packet, 0x13: microphone PCM (s16le mono 48 kHz).
            Message::Binary(b) if matches!(b.first(), Some(0x12 | 0x13)) && b.len() > 1 => {
                if crate::mic::allowed() {
                    if let Some(tx) = &s.mic {
                        let data = b.slice(1..);
                        let _ = tx.send(if b[0] == 0x12 {
                            crate::mic::MicMsg::Opus(client.id, data)
                        } else {
                            crate::mic::MicMsg::Pcm(client.id, data)
                        });
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    crate::direct::stop(&client);
    pinger.abort();
    writer.abort();
    send_input(&s.hub, &client, InputEvent::ReleaseAll);
    if let Some(tx) = &s.mic {
        let _ = tx.send(crate::mic::MicMsg::Gone(client.id));
    }
    s.hub.remove_client(client.id);
    log::info!("client {} disconnected", client.id);
}

fn route_message(on: bool, number: u8) -> String {
    format!("{{\"t\":\"direct\",\"on\":{on},\"n\":{number}}}")
}

fn num<T: std::str::FromStr>(it: &mut std::str::Split<'_, char>) -> Option<T> {
    it.next()?.trim().parse().ok()
}

fn send_input(hub: &Hub, client: &Client, event: InputEvent) {
    let input = hub.input.lock();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if client.id < hub.input_floor.load(Ordering::Relaxed) {
        return;
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = client;
    if let Some(tx) = input.as_ref() {
        let _ = tx.send(event);
    }
}

/// Commands a --read-only viewer may send: acks, video and audio on/off, codec capability
/// negotiation, slow-decoder capture pixel cap, keyframe requests, ping replies and the direct
/// route's setup. Everything else acts on the desktop (input, clipboard, microphone, resizing) and
/// is dropped. The web client keeps the same list.
const READ_ONLY_COMMANDS: &[&str] = &["a", "v", "au", "kf", "po", "co", "px", "do", "dc", "dx"];

fn handle_text(s: &AppState, c: &Arc<Client>, t: &str, rtts: &mut std::collections::VecDeque<u32>) {
    let (cmd, rest) = t.split_once(',').unwrap_or((t, ""));
    // --read-only: accept only what watching needs, right where commands are applied,
    // so a client that ignores the hello flag cannot drive the desktop, whatever
    // commands are added later.
    if s.read_only && !READ_ONLY_COMMANDS.contains(&cmd) {
        return;
    }
    let input = |ev| send_input(&s.hub, c, ev);
    let mut it = rest.split(',');
    match cmd {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        "ds" => {
            if let Ok(id) = rest.parse() {
                #[cfg(target_os = "macos")]
                let res = crate::mac::request_display(&s.hub, id, c.id);
                #[cfg(target_os = "linux")]
                let res = crate::linux::request_display(&s.hub, id, c.id);
                match res {
                    Ok(true) => {}
                    result => {
                        if let Err(e) = result {
                            log::warn!("display switch: {e}");
                        }
                        c.needs_keyframe.store(true, Ordering::Relaxed);
                        s.hub.send_hello(c);
                        s.hub.wake();
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        "win" => {
            if let Ok(id) = rest.trim().parse::<u32>() {
                // Listing the windows can take macOS seconds, and this thread also serves the
                // picture, input and pings of every viewer.
                let (hub, c) = (s.hub.clone(), c.clone());
                std::thread::spawn(move || match crate::mac::request_window(&hub, id, c.id) {
                    Ok(true) => {}
                    result => {
                        if let Err(e) = result {
                            log::warn!("window switch: {e}");
                        }
                        c.needs_keyframe.store(true, Ordering::Relaxed);
                        hub.send_hello(&c);
                        hub.wake();
                    }
                });
            }
        }
        // a,<frame>[,<ms its decoder took>[,<ms it waited for repairs>]]
        "a" => {
            if let Some(id) = num::<u32>(&mut it) {
                let decode_ms = num::<f64>(&mut it);
                c.on_ack(id, decode_ms, num(&mut it).unwrap_or(0.0));
                s.hub.wake();
            }
        }
        "m" => {
            if let (Some(x), Some(y)) = (num(&mut it), num(&mut it)) {
                input(InputEvent::Move { x, y });
            }
        }
        "b" => {
            if let (Some(button), Some(d)) = (num::<u8>(&mut it), num::<u8>(&mut it)) {
                input(InputEvent::Button {
                    button,
                    down: d == 1,
                });
            }
        }
        "s" => {
            if let (Some(dx), Some(dy)) = (num(&mut it), num(&mut it)) {
                input(InputEvent::Scroll { dx, dy });
            }
        }
        "sp" => {
            if let (Some(dx), Some(dy)) = (num::<f64>(&mut it), num::<f64>(&mut it)) {
                input(InputEvent::ScrollPx { dx, dy });
            }
        }
        "k" => {
            if let (Some(keysym), Some(d)) = (num::<u32>(&mut it), num::<u8>(&mut it)) {
                input(InputEvent::Key {
                    keysym,
                    down: d == 1,
                });
            }
        }
        "r" => input(InputEvent::ReleaseAll),
        "c" => input(InputEvent::Clipboard(crate::desktop::ClipContent::Text(
            rest.to_string(),
        ))),
        // Ghostex: formatted text.
        "cf" => {
            if let Ok(copy) = serde_json::from_str::<serde_json::Value>(rest) {
                if let (Some(text), Some(html)) = (copy["text"].as_str(), copy["html"].as_str()) {
                    input(InputEvent::Clipboard(crate::desktop::ClipContent::Rich {
                        text: text.to_string(),
                        html: html.to_string(),
                    }));
                }
            }
        }
        "v" => {
            let on = rest == "1";
            c.video.store(on, Ordering::Relaxed);
            if on {
                c.clear_inflight();
                c.started.store(false, Ordering::Relaxed);
                c.needs_keyframe.store(true, Ordering::Relaxed);
            }
            s.hub.sync_client_max_pixels();
            s.hub.wake();
        }
        // au,1: Opus; au,2: PCM, for a browser without an Opus decoder; au,0: no sound.
        "au" => {
            let want = match rest {
                "1" => crate::audio_out::OPUS,
                "2" => crate::audio_out::PCM,
                _ => crate::audio_out::OFF,
            };
            // Under the client lock, as `allow_audio` clears every viewer's choice.
            let _clients = s.hub.clients.lock();
            let on = s.audio && crate::audio_out::allowed();
            c.audio.store(
                if on { want } else { crate::audio_out::OFF },
                Ordering::Relaxed,
            );
        }
        // mi,1[,live|ptt[,preroll_ms]] | mi,0[,ptt]: viewer microphone control (gated by host
        // `mic::allowed`). `preroll_ms`: how much of the first audio was captured before the press.
        "mi" => {
            if let Some(tx) = &s.mic {
                let state = it.next().map(str::trim).unwrap_or("");
                let mode_arg = it.next().and_then(crate::mic::MicMode::parse);
                let preroll_ms = it
                    .next()
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .unwrap_or(0)
                    .min(1000);
                if state == "1" {
                    if crate::mic::allowed() {
                        let _ = tx.send(crate::mic::MicMsg::Start {
                            client_id: c.id,
                            mode: mode_arg.unwrap_or(crate::mic::MicMode::Live),
                            preroll_ms,
                        });
                    } else {
                        c.send(Out::Text("{\"t\":\"mic\",\"on\":false}".into()));
                    }
                } else if mode_arg == Some(crate::mic::MicMode::Ptt) {
                    let _ = tx.send(crate::mic::MicMsg::PttRelease(c.id));
                } else {
                    let _ = tx.send(crate::mic::MicMsg::Stop(c.id));
                }
            }
        }
        // ma,1 | ma,0: the viewer opened or left its microphone panel. While armed the virtual
        // microphone's output keeps running (a press plays at once) and the viewer is told the
        // level the computer receives and who records from it. Nothing is sent by this alone.
        "ma" => {
            if let Some(tx) = &s.mic {
                let on = it.next().map(str::trim) == Some("1");
                let _ = tx.send(crate::mic::MicMsg::Arm(c.id, on && crate::mic::allowed()));
            }
        }
        // sz,w,h: the desktop size this client's window wants (dynamic resolution).
        // The latest request wins; the video thread clamps it and applies it.
        "sz" if s.resize => {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            let input = s.hub.input.lock();
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if input.is_none() || c.id < s.hub.input_floor.load(Ordering::Relaxed) {
                return;
            }
            if let (Some(w), Some(h), Some(max)) = (
                num::<u32>(&mut it),
                num::<u32>(&mut it),
                *s.hub.resize_max.lock(),
            ) {
                let want = crate::screen::fit(w, h, max);
                let current = (
                    s.hub.width.load(Ordering::Relaxed),
                    s.hub.height.load(Ordering::Relaxed),
                );
                *s.hub.resize_req.lock() = (want != current).then_some(want);
                s.hub.wake();
            }
        }
        "kf" => {
            c.started.store(false, Ordering::Relaxed);
            c.needs_keyframe.store(true, Ordering::Relaxed);
            s.hub.wake();
        }
        // co,hevc,h264 | co,h264: viewer announces supported hardware decode codecs.
        "co" => {
            let hevc = rest
                .split(',')
                .any(|token| matches!(token.trim().to_ascii_lowercase().as_str(), "hevc" | "h265"));
            let prev = c.supports_hevc.swap(hevc, Ordering::Relaxed);
            if prev != hevc {
                log::info!("client {} codec caps: hevc={hevc}", c.id);
                s.hub.wake();
            }
        }
        // px,<maxPixels>: viewer asks for a smaller streamed picture (e.g. slow decoder); 0 clears.
        // Never alters the host desktop's resolution or exceeds the server's startup pixel cap.
        "px" => {
            if let Some(px) = num::<u64>(&mut it) {
                let clamped = if px == 0 { 0 } else { px.max(640 * 480) };
                let prev = c.max_pixels.swap(clamped, Ordering::Relaxed);
                if prev != clamped {
                    log::info!("client {} requested max_pixels={clamped}", c.id);
                    s.hub.sync_client_max_pixels();
                }
            }
        }
        "po" => {
            if let Some(sent) = num::<u64>(&mut it) {
                let now = s.epoch.elapsed().as_micros() as u64;
                let rtt = ((now.saturating_sub(sent) / 1000) as u32).max(1);
                // The viewer echoes the time the ping went out; a garbled one counts as now.
                let sent_at = s
                    .epoch
                    .checked_add(Duration::from_micros(sent))
                    .unwrap_or_else(Instant::now);
                c.note_ping_rtt(rtts, rtt, sent_at);
                if let Some(direct) = &s.direct {
                    if rtts.len() >= 4 {
                        crate::direct::offer(c, direct, c.min_rtt_ms.load(Ordering::Relaxed));
                    }
                }
            }
        }
        // Ghostex: the direct route. do,<offer>; dc,<one address of the viewer>; dx: it is closed.
        "do" => {
            if let Some(direct) = &s.direct {
                crate::direct::start(&s.hub, c, direct, rest);
            }
        }
        "dc" => crate::direct::candidate(c, rest),
        "dx" => crate::direct::stop(c),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every command the web client sends (web/src/protocol.ts), with arguments.
    const ALL: &[&str] = &[
        "a,1",
        "m,10,20",
        "b,1,1",
        "b,1,0",
        "s,0,1",
        "sp,0.0,12.0",
        "k,65,1",
        "k,65,0",
        "r",
        "c,text",
        "v,1",
        "au,1",
        "mi,1",
        "sz,640,480",
        "kf",
        "co,hevc,h264",
        "px,921600",
        "po,1",
        "ds,4294967295",
        "win,4294967295",
        "do,v=0",
        "dc,candidate",
        "dx",
    ];

    /// Sends every command to a server that has input, a microphone and resizing wired
    /// up, and returns (input events, microphone messages, a resize was asked for).
    fn drive(read_only: bool) -> (usize, usize, bool) {
        let _gate_open = crate::mic::TEST_GATE.read_recursive();
        crate::mic::set_allowed(true);
        let hub = Hub::new();
        hub.width.store(1280, Ordering::Relaxed);
        hub.height.store(800, Ordering::Relaxed);
        *hub.resize_max.lock() = Some((2560, 1600));
        let (input_tx, input_rx) = std::sync::mpsc::channel();
        *hub.input.lock() = Some(input_tx);
        let (mic_tx, mic_rx) = std::sync::mpsc::channel();
        let s = AppState {
            hub: hub.clone(),
            audio: true,
            epoch: Instant::now(),
            files: Arc::new(crate::files::Files {
                root: std::env::temp_dir(),
                upload: false,
                download: false,
                default_dir: String::new(),
                max_upload_bytes: 0,
            }),
            mic: Some(mic_tx),
            resize: true,
            read_only,
            direct: None,
            recorder: crate::record::Recorder::new(hub.clone(), Duration::from_secs(1)),
            index: Bytes::new(),
            favicon: Bytes::new(),
            favicon_type: "image/x-icon",
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let client = hub.add_client(tx);
        let mut rtts = Default::default();
        for c in ALL {
            handle_text(&s, &client, c, &mut rtts);
        }
        let resized = hub.resize_req.lock().is_some();
        (
            input_rx.try_iter().count(),
            mic_rx.try_iter().count(),
            resized,
        )
    }

    #[test]
    fn read_only_viewers_cannot_act_on_the_desktop() {
        let (input, mic, resized) = drive(true);
        assert_eq!(input, 0, "input events from a read-only viewer");
        assert_eq!(mic, 0, "microphone messages from a read-only viewer");
        assert!(!resized, "a read-only viewer resized the desktop");
    }

    #[test]
    fn other_viewers_still_can() {
        // The same commands do reach the desktop without --read-only, so the test above
        // checks the guard rather than an unwired server.
        let (input, mic, resized) = drive(false);
        assert!(input >= 9, "{input} input events");
        assert_eq!(mic, 1);
        assert!(resized);
    }

    #[test]
    fn codec_capabilities_work_in_read_only_and_toggle_hevc() {
        let hub = Hub::new();
        let s = AppState {
            hub: hub.clone(),
            audio: false,
            epoch: Instant::now(),
            files: Arc::new(crate::files::Files {
                root: std::env::temp_dir(),
                upload: false,
                download: false,
                default_dir: String::new(),
                max_upload_bytes: 0,
            }),
            mic: None,
            resize: false,
            read_only: true,
            direct: None,
            recorder: crate::record::Recorder::new(hub.clone(), Duration::from_secs(1)),
            index: Bytes::new(),
            favicon: Bytes::new(),
            favicon_type: "image/x-icon",
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let client = hub.add_client(tx);
        let mut rtts = Default::default();
        assert!(!client.supports_hevc.load(Ordering::Relaxed));
        handle_text(&s, &client, "co,hevc,h264", &mut rtts);
        assert!(client.supports_hevc.load(Ordering::Relaxed));
        handle_text(&s, &client, "co,h264", &mut rtts);
        assert!(!client.supports_hevc.load(Ordering::Relaxed));
    }

    #[test]
    fn mic_host_gate_and_ptt_live_commands_are_enforced() {
        // The gate is one switch for the whole process: tests that need it open wait meanwhile.
        let _gate = crate::mic::TEST_GATE.write();
        let hub = Hub::new();
        let (mic_tx, mic_rx) = std::sync::mpsc::channel();
        let s = AppState {
            hub: hub.clone(),
            audio: false,
            epoch: Instant::now(),
            files: Arc::new(crate::files::Files {
                root: std::env::temp_dir(),
                upload: false,
                download: false,
                default_dir: String::new(),
                max_upload_bytes: 0,
            }),
            mic: Some(mic_tx),
            resize: false,
            read_only: false,
            direct: None,
            recorder: crate::record::Recorder::new(hub.clone(), Duration::from_secs(1)),
            index: Bytes::new(),
            favicon: Bytes::new(),
            favicon_type: "image/x-icon",
        };
        let (out_tx, mut out_rx) = mpsc::unbounded_channel();
        let client = hub.add_client(out_tx);
        let mut rtts = Default::default();

        // Host gate closed: viewer start attempts are refused and never reach the mic thread.
        crate::mic::set_allowed(false);
        handle_text(&s, &client, "mi,1,ptt", &mut rtts);
        handle_text(&s, &client, "mi,1,live", &mut rtts);
        assert!(
            mic_rx.try_recv().is_err(),
            "mic start bypassed closed host gate"
        );
        assert!(matches!(
            out_rx.try_recv(),
            Ok(Out::Text(ref t)) if t == "{\"t\":\"mic\",\"on\":false}"
        ));

        // Host gate open: PTT press, PTT release, Live start, and full Stop map to distinct messages.
        crate::mic::set_allowed(true);
        handle_text(&s, &client, "mi,1,ptt", &mut rtts);
        handle_text(&s, &client, "mi,0,ptt", &mut rtts);
        handle_text(&s, &client, "mi,1,live", &mut rtts);
        handle_text(&s, &client, "mi,0", &mut rtts);
        assert!(matches!(
            mic_rx.try_recv(),
            Ok(crate::mic::MicMsg::Start {
                client_id,
                mode: crate::mic::MicMode::Ptt,
                preroll_ms: 0,
            }) if client_id == client.id
        ));
        assert!(matches!(
            mic_rx.try_recv(),
            Ok(crate::mic::MicMsg::PttRelease(id)) if id == client.id
        ));
        assert!(matches!(
            mic_rx.try_recv(),
            Ok(crate::mic::MicMsg::Start {
                client_id,
                mode: crate::mic::MicMode::Live,
                preroll_ms: 0,
            }) if client_id == client.id
        ));
        assert!(matches!(
            mic_rx.try_recv(),
            Ok(crate::mic::MicMsg::Stop(id)) if id == client.id
        ));

        // A press that carries the phone's pre-roll, and the Voice panel's arm/disarm.
        handle_text(&s, &client, "mi,1,ptt,160", &mut rtts);
        handle_text(&s, &client, "ma,1", &mut rtts);
        handle_text(&s, &client, "ma,0", &mut rtts);
        assert!(matches!(
            mic_rx.try_recv(),
            Ok(crate::mic::MicMsg::Start {
                mode: crate::mic::MicMode::Ptt,
                preroll_ms: 160,
                ..
            })
        ));
        assert!(matches!(
            mic_rx.try_recv(),
            Ok(crate::mic::MicMsg::Arm(id, true)) if id == client.id
        ));
        assert!(matches!(
            mic_rx.try_recv(),
            Ok(crate::mic::MicMsg::Arm(id, false)) if id == client.id
        ));
    }

    #[test]
    fn favicon_uses_file_extension_for_content_type() {
        let (bytes, content_type) = favicon(None).unwrap();
        assert_eq!(content_type, "image/x-icon");
        assert!(!bytes.is_empty());

        let dir = std::env::temp_dir().join(format!("voxl-favicon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("icon.PNG");
        std::fs::write(&png, b"\\x89PNG").unwrap();
        let (bytes, content_type) = favicon(Some(png.to_str().unwrap())).unwrap();
        assert_eq!(content_type, "image/png");
        assert_eq!(&bytes[..], b"\\x89PNG");
        assert!(favicon(Some(dir.join("icon.txt").to_str().unwrap())).is_err());
        assert!(favicon(Some(dir.join("missing.ico").to_str().unwrap())).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn display_switch_drains_input_and_retires_old_connections() {
        let hub = Hub::new();
        let (sender, events) = std::sync::mpsc::channel();
        *hub.input.lock() = Some(sender);
        let (out, _messages) = mpsc::unbounded_channel();
        let old = hub.add_client(out);
        send_input(&hub, &old, InputEvent::Move { x: 1, y: 2 });
        let request = hub.pause_display_input(20, old.id).unwrap();
        assert!(
            hub.clients.lock().is_empty(),
            "old subscriptions were not retired"
        );
        assert!(matches!(
            events.try_recv(),
            Ok(InputEvent::Move { x: 1, y: 2 })
        ));
        let InputEvent::DisplayBarrier(done) = events.try_recv().unwrap() else {
            panic!("missing input barrier")
        };
        send_input(
            &hub,
            &old,
            InputEvent::Key {
                keysym: 65,
                down: true,
            },
        );
        assert!(
            events.try_recv().is_err(),
            "input entered while capture was changing"
        );
        done.send(()).unwrap();
        request.ready.recv().unwrap();
        *hub.input.lock() = Some(request.sender);
        send_input(&hub, &old, InputEvent::Move { x: 100, y: 200 });
        assert!(
            events.try_recv().is_err(),
            "an old connection used the new geometry"
        );
        assert!(hub.pause_display_input(30, old.id).is_none());
        let (out, _messages) = mpsc::unbounded_channel();
        let fresh = hub.add_client(out);
        send_input(&hub, &fresh, InputEvent::Move { x: 3, y: 4 });
        assert!(matches!(
            events.try_recv(),
            Ok(InputEvent::Move { x: 3, y: 4 })
        ));
    }
}
