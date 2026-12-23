//! `/api/remoteScreen/<ticket>/…`: the helper's viewer page, scripts and stream, carried through
//! gxserver so a viewer reaches them over the link it already has (an SSH or Easy Connect
//! tunnel to this gxserver) and never needs a port or a password of the helper's own.
//!
//! Enforces per-viewer lease boundaries right at the proxy:
//! - Viewers reach only the viewer page, its socket and the file panel over HTTP
//!   (`blocked_http_route`); every other helper route, `/audio-input` among them, is gxserver's own.
//! - View-only viewers (or viewers not currently holding the exclusive control lease) are refused
//!   files and uploads by their rules and non-read-only WebSocket commands/binary frames, and see
//!   `readOnly: true` in `hello`.
//! - Clipboard and microphone frames are dynamically gated by `remoteScreenClipboard` and
//!   `remoteScreenMic`.
//! - Revoking, downgrading, or leaving a viewer lease immediately releases held keys/mic (`r`,
//!   `mi,0`) and tears down only that viewer's WebSocket without disrupting other viewers.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderName, HeaderValue, Method, Response, StatusCode},
    response::IntoResponse,
};
use futures_util::{SinkExt as _, StreamExt as _};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::sync::watch;
use tokio_tungstenite::{
    tungstenite::{
        protocol::{frame::coding::CloseCode, CloseFrame, Role, WebSocketConfig},
        Message,
    },
    WebSocketStream,
};

use super::{
    gate,
    helper::{self, LeaseSignal},
    mic::input_route,
};
use crate::server::AppState;

pub(crate) const REMOTE_SCREEN_PROXY_PREFIX: &str = "/api/remoteScreen/";

/// Commands a view-only (non-controlling) viewer may send over WebSocket, matching voxl's
/// `READ_ONLY_COMMANDS` in `apps/screen-helper/vendor/voxl-server-0.4.0/src/server.rs` (`co`, `px`
/// and the direct route's `do`, `dc`, `dx` included; `au` is gated separately by `sound_enabled`).
const READ_ONLY_WS_COMMANDS: &[&str] = &["a", "v", "kf", "po", "co", "px", "do", "dc", "dx"];
/// Server -> client binary opcodes (`voxl/web/src/protocol.ts`).
const BIN_SERVER_AUDIO_OPUS: u8 = 0x02;
const BIN_SERVER_CLIP_IMAGE: u8 = 0x04;
const BIN_SERVER_AUDIO_PCM: u8 = 0x05;
/// Client -> server binary opcodes (`voxl/web/src/protocol.ts`).
const BIN_CLIENT_CLIP_IMAGE: u8 = 0x11;
const BIN_CLIENT_MIC_OPUS: u8 = 0x12;
const BIN_CLIENT_MIC_PCM: u8 = 0x13;
/// Told to a viewer whose clipboard text or image is not taken.
const CLIP_REFUSED: &str = r#"{"t":"clipRefused"}"#;
/// Throttle lease activity touches on 60fps WS traffic to avoid lock contention.
const LEASE_TOUCH_INTERVAL: Duration = Duration::from_secs(2);

/// How long a controlling viewer may send nothing before the helper lets go of the keys and the
/// mouse button it holds for that viewer. The page answers the helper's ping every 500 ms, so
/// three seconds without a frame means the link is gone even though the socket still looks open.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: a phone that went into a tunnel, a lift or a killed app with
/// ⌘ locked or a drag held left them down on the computer until the 90 s lease timeout, because
/// over Easy Connect gxserver's end of the socket is the local tunnel helper, which never notices;
/// someone at the computer typing q then got ⌘Q. Only held input is let go: the lease and the
/// microphone stay, so the person can come back without asking again. RustDesk ends a silent
/// connection after 30 s and releases the modifiers it pressed; Chrome Remote Desktop releases
/// held keys as soon as the local user takes over. The computer's own microphone comes back at
/// this limit too (without it, a silent link held the virtual mic for up to 90 s), and a press or
/// Keep on still active takes Ghostex Microphone again as soon as the viewer is heard from.
/// SEE-ALSO: the phone's reconnect card (apps/mobile/app src/copy/remoteScreen.ts
/// `reconnectingBody`, src/remoteScreen/awayModel.ts `releaseSecondsFrom`), which says this only
/// when the status carries `inputReleaseAfterMs`.
pub(crate) const INPUT_RELEASE_AFTER: Duration = Duration::from_secs(3);

/// After [`INPUT_RELEASE_AFTER`] gave the input back, the viewer's words take it again once they
/// have gone on this long without the press ending.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: any non-audio message after the silence limit (a pong or a key release) must not retake Ghostex Microphone, and a stall the page ended itself (it stops after 2 s and queues its last frames, `r` and `mi,0`) must not switch the input to Ghostex Microphone and back within milliseconds when the link comes back. Only microphone frames take it again, and only when no key release or stop follows them at once; the helper holds those words for the app meanwhile (voxl `mic.rs`, `LINK_SILENCE`). The wait stays this short on purpose: a stop that a returning link brings later costs one more switch with no sound, since the helper drops what came after the silence at the page's stop and says played-out at once, while a longer wait would eat into the 2.5 s an app that follows the input has to open Ghostex Microphone after the switch.
const RETURN_GRACE: Duration = Duration::from_millis(50);

/// Close code for a viewer socket whose lease ended (stopped on this computer, the phone removed,
/// Remote screen turned off, the idle timeout). RFC 6455 leaves 4000-4999 to applications; the
/// viewer page does not reconnect on them and tells its host the session ended.
/// SEE-ALSO: apps/screen-helper/vendor/voxl-server-0.4.0/web/src/worker.ts (the socket's close
/// handler).
pub(crate) const VIEWER_ENDED_CLOSE_CODE: u16 = 4001;

fn ended_close_frame() -> CloseFrame {
    CloseFrame {
        code: CloseCode::from(VIEWER_ENDED_CLOSE_CODE),
        reason: "ended".into(),
    }
}

/// How long a viewer whose lease ended may take to hear of it before its socket is dropped.
const ENDED_CLOSE_WAIT: Duration = Duration::from_secs(2);

/// Sends to the viewer, but not past the end of its lease, which the loop then sees next.
///
/// CDXC:RemoteScreen 2026-12-23 WHY: to a viewer far away the picture can go past this proxy, straight
/// from the helper (voxl's `src/direct/mod.rs`), until the helper's socket for that viewer closes. A
/// viewer that stops reading its own socket would hold the loop up in a send and keep seeing the
/// screen after its access was taken away. For the same reason an ended lease closes the helper's
/// side first.
async fn send_to_viewer<C>(
    client_ws: &mut WebSocketStream<C>,
    lease: &mut watch::Receiver<LeaseSignal>,
    message: Message,
) -> Result<(), tokio_tungstenite::tungstenite::Error>
where
    C: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    tokio::select! {
        biased;
        Ok(_) = lease.wait_for(|signal| !signal.active) => Ok(()),
        sent = client_ws.send(message) => sent,
    }
}

/// CDXC:RemoteScreen 2026-11-26 WHY: the viewer is a web page (CEF on the desktop, a WebView on the phone), and a page cannot put gxserver's token on its own WebSocket. So `/api/remoteScreenStart`, which does take the token, hands back a path holding a fresh random ticket, and the ticket alone opens this proxy while that helper runs; a new start makes a new ticket. The helper listens on loopback with a password only gxserver holds, and the proxy adds it, so the page never sees it. The page loads over `http://127.0.0.1:<tunnel port>`, a secure context, which WebCodecs needs.
pub(crate) async fn handle_remote_screen_proxy(
    State(state): State<Arc<AppState>>,
    request: Request,
) -> Response<Body> {
    if helper::open_session_epoch().is_none() {
        return plain(
            StatusCode::NOT_FOUND,
            "Remote screen is off on this computer.",
        );
    }
    let path = request.uri().path().to_string();
    let Some(after) = path.strip_prefix(REMOTE_SCREEN_PROXY_PREFIX) else {
        return plain(StatusCode::NOT_FOUND, "Not found.");
    };
    let (ticket, rest) = match after.split_once('/') {
        Some((ticket, rest)) => (ticket, rest),
        // The page loads its scripts and socket by relative URL, so it must sit under a slash.
        None => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
            if let Ok(location) = HeaderValue::from_str(&format!("{after}/")) {
                response.headers_mut().insert(header::LOCATION, location);
            }
            return response;
        }
    };
    if cfg!(target_os = "macos") && helper::waiting(ticket) {
        if rest.is_empty() {
            // Same URL after the grant, so mobile WebView and desktop keep their existing
            // approved link. The native notice above the page names the host and the pane.
            return ([
                (header::CACHE_CONTROL, "no-store"),
                (header::REFERRER_POLICY, "no-referrer"),
            ], axum::response::Html(r#"<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width"><meta http-equiv="refresh" content="2"><style>body{background:#161719;color:#eee;font:16px system-ui;display:grid;place-content:center;height:90vh;text-align:center}p{max-width:32em;line-height:1.5}</style><main><h2>Waiting for screen access</h2><p>On the Mac, drag GhostexScreen into the list in System Settings. This screen will open automatically.</p></main>"#)).into_response();
        }
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "Waiting for screen access.",
        );
    }
    let Some(resolved) = helper::resolve_ticket(ticket) else {
        return plain(
            StatusCode::NOT_FOUND,
            "This screen session has ended. Open the screen again.",
        );
    };
    if !resolved.signal.active {
        return plain(
            StatusCode::NOT_FOUND,
            "This screen session has ended. Open the screen again.",
        );
    }
    if rest.starts_with("files/") {
        if super::approvals::check_sharing_strict(&state.paths, None).is_err() {
            return plain(
                StatusCode::NOT_FOUND,
                "Remote screen is off on this computer.",
            );
        }
        if !gate::remote_screen_file_transfer_enabled(&state.paths) {
            return plain(
                StatusCode::FORBIDDEN,
                "File transfers are off on this computer.",
            );
        }
    }
    if let Some(reason) = blocked_http_route(request.method(), rest, resolved.signal) {
        return plain(StatusCode::FORBIDDEN, reason);
    }
    let query = request
        .uri()
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let upstream_path = format!("/{rest}{query}");
    let mut response = forward(resolved, upstream_path, request).await;
    let headers = response.headers_mut();
    // The ticket is in the page's address: keep it out of caches and referrers.
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// What viewers read from the helper with GET or HEAD, by caller (released versions too; the
/// phone of v14.0.0 loads only the page):
/// - the page and its files: `""`/`index.html` (phone `ViewerStage.tsx` WebView, desktop
///   `web_view.rs`), `client.js`, `favicon.ico`, `inter.woff2` (`web/index.html`), `worker.js`
///   and `ws` (`web/src/client/main.ts`; `ws` also desktop `native_viewer.rs`), `audio.js`
///   (`audio.ts`), `mic.js` (`mic.ts`);
/// - `healthz`: the delay a viewer shows and whether its link lives (phone `hostBridge.ts`
///   `probeScreenDelayMs`, desktop `screen_link.rs` `delay`);
/// - `screenshot`: Save a picture of the screen (phone `hostBridge.ts` `fetchScreenScreenshot`,
///   desktop `screen_link.rs` `screenshot`).
const VIEWER_READ_ROUTES: &[&str] = &[
    "",
    "index.html",
    "client.js",
    "worker.js",
    "audio.js",
    "mic.js",
    "favicon.ico",
    "inter.woff2",
    "ws",
    "healthz",
    "screenshot",
];

const NOT_FOR_VIEWERS: &str = "This part of the screen helper is not open to viewers.";

/// What a viewer reaches on the helper through this proxy: what it reads (`VIEWER_READ_ROUTES`)
/// and the file panel. Every other helper route is gxserver's own (it calls the helper itself,
/// never through here) and answers 403.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: `/audio-input`, added for gxserver's own switch on a press, must never be reachable by viewers (an earlier deny-list passed all but a few named routes, which would let a view-only phone change the Mac's microphone). Only routes a viewer's code calls are allow-listed from every caller (including `healthz` and `screenshot`, which the phone and desktop viewer use); any new helper route stays closed until explicitly added here.
/// SEE-ALSO: the helper's routes (`apps/screen-helper/vendor/voxl-server-0.4.0/src/server.rs`, `.route(…)`), the page's loads (`web/src/client/main.ts`, `files.ts`), the desktop viewer (`apps/desktop/src/app/window/remote_screen/screen_link.rs`), the phone (`src/remoteScreen/hostBridge.ts` `screenBaseUrl`), gxserver's own calls (`helper::request_helper`, `mic/input_route.rs`).
fn blocked_http_route(method: &Method, rest: &str, signal: LeaseSignal) -> Option<&'static str> {
    let route = rest.trim_start_matches('/');
    let route = route.split('?').next().unwrap_or(route);
    let read = *method == Method::GET || *method == Method::HEAD;
    if VIEWER_READ_ROUTES.contains(&route) {
        return if read { None } else { Some(NOT_FOR_VIEWERS) };
    }
    let upload = route == "files/upload";
    if route != "files/list" && route != "files/download" && !upload {
        return Some(NOT_FOR_VIEWERS);
    }
    // A view-only grant (`!granted_control`) must never browse, list, or download host files
    // (including dotfiles).
    if !signal.granted_control {
        return Some("View-only session cannot access files.");
    }
    if !signal.file_transfer_enabled {
        return Some("File transfers are off on this computer.");
    }
    match (upload, *method == Method::PUT) {
        (true, true) if signal.has_control => None,
        (true, true) => Some("View-only session cannot upload files."),
        (false, _) if read => None,
        _ => Some(NOT_FOR_VIEWERS),
    }
}

fn ws_config() -> WebSocketConfig {
    let mut cfg = WebSocketConfig::default();
    cfg.max_message_size = Some(64 << 20);
    cfg.max_frame_size = Some(64 << 20);
    cfg
}

fn is_mic_stop_text(text: &str) -> bool {
    let Some((cmd, rest)) = text.split_once(',') else {
        return false;
    };
    (cmd == "mi" || cmd == "ma") && (rest == "0" || rest.starts_with("0,"))
}

/// The viewer opened (`ma,1`) or left (`ma,…`) its microphone panel, read the way the helper
/// reads it (its second field `1` is on, anything else off), so the two never disagree.
fn mic_arm_text(text: &str) -> Option<bool> {
    let mut fields = text.trim().split(',');
    if fields.next() != Some("ma") {
        return None;
    }
    Some(fields.next().map(str::trim) == Some("1"))
}

/// A frame of the viewer's microphone (Opus or 16-bit PCM).
fn is_mic_audio(msg: &Message) -> bool {
    matches!(msg, Message::Binary(data)
        if matches!(data.first().copied(), Some(BIN_CLIENT_MIC_OPUS | BIN_CLIENT_MIC_PCM)))
}

/// A press (`mi,1[,mode[,preroll]]`, also Keep on) or its end (`mi,0[,ptt]`), read the way the
/// helper reads it (its second field `1` starts, anything else ends).
fn mic_press_text(text: &str) -> Option<bool> {
    let mut fields = text.trim().split(',');
    if fields.next() != Some("mi") {
        return None;
    }
    Some(fields.next().map(str::trim) == Some("1"))
}

/// The helper says a viewer's last word has been played (`{"t":"micPlayedOut"}`).
fn mic_played_out_text(text: &str) -> bool {
    text.contains(r#""t":"micPlayedOut""#)
}

/// The helper says this viewer has no microphone (`{"t":"mic","on":false}`): a press it refused,
/// the computer turned the microphone off, or another viewer took it. It is never sent for a
/// press that ends normally.
fn mic_refused_text(text: &str) -> bool {
    text.starts_with(r#"{"t":"mic","on":false"#)
}

/// Where this socket's press is, for the computer's input: the helper's "last word played"
/// belongs to the press that was let go, never to one that began after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    None,
    /// A press or Keep on is on: Ghostex Microphone stays the input.
    Talking,
    /// Let go (`mi,0`): the input goes back once the helper has played the last word.
    LetGo,
}

fn claim_route(route: &mut Option<RouteWorker>, lease_id: &str) {
    let (tx, _) = route.get_or_insert_with(|| spawn_route_worker(lease_id.to_string()));
    let _ = tx.send(RouteCmd::Claim);
}

enum RouteCmd {
    /// A panel opened: tell the viewer what the input is; nothing switches before the press.
    Describe,
    /// A press: the input switches.
    Claim,
    Release(Duration),
}

/// Commands to one viewer's route worker, and the outcomes it sends back for the viewer.
type RouteWorker = (
    tokio::sync::mpsc::UnboundedSender<RouteCmd>,
    tokio::sync::mpsc::UnboundedReceiver<String>,
);

fn release_route(route: &Option<RouteWorker>, grace: Duration) {
    if let Some((tx, _)) = route {
        let _ = tx.send(RouteCmd::Release(grace));
    }
}

/// Runs one viewer socket's default-input claims in order (a quick open-and-leave must not end
/// with the claim after the release), off the proxy loop because a claim asks the helper
/// (~100 ms). The socket gets its own claim id: a lease that reconnects never has its new
/// socket's claim ended by the old one closing. When the proxy loop ends, however it ends, the
/// channel closes and the claim gets the link-lost grace.
fn spawn_route_worker(lease_id: String) -> RouteWorker {
    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<RouteCmd>();
    let (out_tx, out_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let conn = input_route::new_connection();
    tokio::spawn(async move {
        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                RouteCmd::Describe => {
                    if let Ok(outcome) = tokio::task::spawn_blocking(input_route::describe).await {
                        let _ = out_tx.send(outcome.to_message());
                    }
                }
                RouteCmd::Claim => {
                    let lease = lease_id.clone();
                    // The route tells this socket later too (a switch that needed a second look).
                    let later = out_tx.clone();
                    if let Ok(outcome) = tokio::task::spawn_blocking(move || {
                        input_route::claim(conn, &lease, Some(later))
                    })
                    .await
                    {
                        let _ = out_tx.send(outcome.to_message());
                    }
                }
                RouteCmd::Release(grace) => {
                    let _ = tokio::task::spawn_blocking(move || input_route::release(conn, grace))
                        .await;
                }
            }
        }
        let _ = tokio::task::spawn_blocking(move || input_route::disconnect(conn)).await;
    });
    (cmd_tx, out_rx)
}

/// Evaluates whether a client -> helper WebSocket text command is allowed under `signal`.
fn allow_client_text(text: &str, signal: LeaseSignal) -> bool {
    let (cmd, rest) = text.split_once(',').unwrap_or((text, ""));
    if cmd == "au" {
        // Stopping sound (`au,0`) is always safe; turning sound on requires `sound_enabled`
        // (view-only grants never hear host sound).
        return rest == "0" || signal.sound_enabled;
    }
    if is_mic_stop_text(text) {
        // Always let explicit mic-stop frames (`mi,0`, `mi,0,ptt`) through so a mic never stays
        // open across a race with disabling mic or losing control.
        return true;
    }
    if !signal.has_control {
        return READ_ONLY_WS_COMMANDS.contains(&cmd);
    }
    if signal.window_scope_locked && cmd == "ds" {
        return false;
    }
    if cmd == "c" && !signal.clipboard_enabled {
        return false;
    }
    if (cmd == "mi" || cmd == "ma") && !signal.mic_enabled {
        return false;
    }
    true
}

/// Evaluates whether a client -> helper WebSocket binary payload is allowed under `signal`.
fn allow_client_binary(data: &[u8], signal: LeaseSignal) -> bool {
    if !signal.has_control {
        return false;
    }
    match data.first().copied() {
        Some(BIN_CLIENT_CLIP_IMAGE) => signal.clipboard_enabled,
        Some(BIN_CLIENT_MIC_OPUS | BIN_CLIENT_MIC_PCM) => signal.mic_enabled,
        _ => true,
    }
}

/// Rewrites a voxl `hello` JSON frame so the viewer UI accurately reflects this lease's effective
/// control, granted access level, audio, clipboard, files and microphone permissions.
fn rewrite_hello(raw: &Value, signal: LeaseSignal, helper_mic_offered: bool) -> String {
    let mut value = raw.clone();
    if let Some(obj) = value.as_object_mut() {
        let read_only = !signal.has_control;
        let helper_read_only = obj
            .get("readOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let effective_read_only = read_only || helper_read_only;
        let granted_control = signal.granted_control && !helper_read_only;
        obj.insert("readOnly".into(), Value::Bool(effective_read_only));
        obj.insert(
            "grantedAccessLevel".into(),
            Value::String(if granted_control { "control" } else { "view" }.into()),
        );
        let helper_audio = obj.get("audio").and_then(Value::as_bool).unwrap_or(false);
        obj.insert(
            "audio".into(),
            Value::Bool(helper_audio && signal.sound_enabled),
        );
        obj.insert(
            "clipboard".into(),
            Value::Bool(signal.has_control && signal.clipboard_enabled),
        );
        obj.insert(
            "mic".into(),
            Value::Bool(helper_mic_offered && !effective_read_only && signal.mic_enabled),
        );
        if let Some(files) = obj.get_mut("files").and_then(Value::as_object_mut) {
            if !granted_control || !signal.file_transfer_enabled {
                files.insert("upload".into(), Value::Bool(false));
                files.insert("download".into(), Value::Bool(false));
            } else if effective_read_only {
                files.insert("upload".into(), Value::Bool(false));
            }
        }
    }
    value.to_string()
}

/// Inspects a helper -> client WebSocket text frame: caches `hello` + live helper `micOffer` state
/// helper, rewrites `hello` per lease, and gates `clip`, `audio`, `mic`, `micOffer`.
fn filter_server_text(
    text: &str,
    signal: LeaseSignal,
    last_hello: &mut Option<Value>,
    helper_mic_offered: &mut bool,
) -> Option<String> {
    if !text.starts_with('{') {
        return Some(text.to_string());
    }
    // Fast path: skip JSON parsing for high-frequency ping frames.
    if !text.contains("\"hello\"")
        && !text.contains("\"clip\"")
        && !text.contains("\"audio\"")
        && !text.contains("\"mic\"")
        && !text.contains("\"micOffer\"")
    {
        return Some(text.to_string());
    }
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Some(text.to_string());
    };
    match value.get("t").and_then(Value::as_str) {
        Some("hello") => {
            *helper_mic_offered = value.get("mic").and_then(Value::as_bool).unwrap_or(false);
            *last_hello = Some(value.clone());
            Some(rewrite_hello(&value, signal, *helper_mic_offered))
        }
        Some("clip") if !signal.has_control || !signal.clipboard_enabled => None,
        Some("audio") => {
            let on =
                value.get("on").and_then(Value::as_bool).unwrap_or(false) && signal.sound_enabled;
            Some(serde_json::json!({ "t": "audio", "on": on }).to_string())
        }
        Some("mic") if !signal.mic_enabled || !signal.has_control => None,
        Some("micOffer") => {
            let raw_on = value.get("on").and_then(Value::as_bool).unwrap_or(false);
            *helper_mic_offered = raw_on;
            if let Some(hello) = last_hello.as_mut().and_then(Value::as_object_mut) {
                hello.insert("mic".into(), Value::Bool(raw_on));
            }
            let offered = raw_on && signal.has_control && signal.mic_enabled;
            Some(serde_json::json!({ "t": "micOffer", "on": offered }).to_string())
        }
        _ => Some(text.to_string()),
    }
}

fn allow_server_binary(data: &[u8], signal: LeaseSignal) -> bool {
    match data.first().copied() {
        Some(BIN_SERVER_CLIP_IMAGE) => signal.has_control && signal.clipboard_enabled,
        Some(BIN_SERVER_AUDIO_OPUS | BIN_SERVER_AUDIO_PCM) => signal.sound_enabled,
        _ => true,
    }
}

async fn forward(
    resolved: helper::TicketTarget,
    upstream_path: String,
    mut request: Request,
) -> Response<Body> {
    let target = resolved.target;
    let address = format!("127.0.0.1:{}", target.port);
    let Ok(stream) = tokio::net::TcpStream::connect(&address).await else {
        return plain(
            StatusCode::BAD_GATEWAY,
            "The screen helper is not answering.",
        );
    };
    let _ = stream.set_nodelay(true);
    let Ok((mut sender, connection)) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await
    else {
        return plain(
            StatusCode::BAD_GATEWAY,
            "The screen helper is not answering.",
        );
    };
    let is_upgrade = request.headers().contains_key(header::UPGRADE);
    tokio::spawn(async move {
        if is_upgrade {
            let _ = connection.with_upgrades().await;
        } else {
            let _ = connection.await;
        }
    });
    let client_upgrade = is_upgrade.then(|| hyper::upgrade::on(&mut request));
    let (parts, body) = request.into_parts();
    let mut builder = hyper::Request::builder()
        .method(parts.method)
        .uri(upstream_path.as_str());
    if let Some(headers) = builder.headers_mut() {
        for (name, value) in &parts.headers {
            if dropped_request_header(name, is_upgrade) {
                continue;
            }
            headers.append(name, value.clone());
        }
        // The helper answers only its own loopback host and page, and its password.
        let own = format!("127.0.0.1:{}", target.port);
        if let Ok(host) = HeaderValue::from_str(&own) {
            headers.insert(header::HOST, host);
        }
        if parts.headers.contains_key(header::ORIGIN) {
            if let Ok(origin) = HeaderValue::from_str(&format!("http://{own}")) {
                headers.insert(header::ORIGIN, origin);
            }
        }
        if let Ok(bearer) = HeaderValue::from_str(&format!("Bearer {}", target.password)) {
            headers.insert(header::AUTHORIZATION, bearer);
        }
    }
    // Passed on as it arrives: a file sent to the shared folder can be any size, and the helper
    // keeps its own limit.
    let Ok(upstream_request) = builder.body(body) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let Ok(mut upstream) = sender.send_request(upstream_request).await else {
        return plain(
            StatusCode::BAD_GATEWAY,
            "The screen helper is not answering.",
        );
    };
    if upstream.status() == StatusCode::SWITCHING_PROTOCOLS {
        let mut response = Response::builder().status(StatusCode::SWITCHING_PROTOCOLS);
        if let Some(headers) = response.headers_mut() {
            for (name, value) in upstream.headers() {
                headers.append(name, value.clone());
            }
        }
        if let Some(client_upgrade) = client_upgrade {
            let upstream_upgrade = hyper::upgrade::on(&mut upstream);
            let lease_id = resolved.lease_id;
            let signal_rx = resolved.signal_rx;
            tokio::spawn(async move {
                if let (Ok(client), Ok(helper)) = (client_upgrade.await, upstream_upgrade.await) {
                    if !helper::touch_lease(&lease_id) {
                        return;
                    }
                    let client_ws = WebSocketStream::from_raw_socket(
                        TokioIo::new(client),
                        Role::Server,
                        Some(ws_config()),
                    )
                    .await;
                    let helper_ws = WebSocketStream::from_raw_socket(
                        TokioIo::new(helper),
                        Role::Client,
                        Some(ws_config()),
                    )
                    .await;
                    proxy_ws(lease_id, signal_rx, client_ws, helper_ws).await;
                }
            });
        }
        return response
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response());
    }
    let status = upstream.status();
    let headers = upstream.headers().clone();
    let mut response = Response::new(Body::new(upstream.into_body()));
    *response.status_mut() = status;
    for (name, value) in &headers {
        if hop_by_hop(name) || name == header::WWW_AUTHENTICATE {
            continue;
        }
        response.headers_mut().append(name, value.clone());
    }
    response
}

async fn proxy_ws<C, H>(
    lease_id: String,
    signal_rx: watch::Receiver<LeaseSignal>,
    client_ws: WebSocketStream<C>,
    helper_ws: WebSocketStream<H>,
) where
    C: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    H: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    proxy_ws_releasing_after(
        lease_id,
        signal_rx,
        client_ws,
        helper_ws,
        INPUT_RELEASE_AFTER,
    )
    .await;
}

/// `proxy_ws` with the silence limit as a parameter, so tests need not wait three seconds.
async fn proxy_ws_releasing_after<C, H>(
    lease_id: String,
    mut signal_rx: watch::Receiver<LeaseSignal>,
    mut client_ws: WebSocketStream<C>,
    mut helper_ws: WebSocketStream<H>,
    release_after: Duration,
) where
    C: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    H: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut signal = *signal_rx.borrow_and_update();
    if !signal.active {
        let _ = client_ws.close(Some(ended_close_frame())).await;
        let _ = helper_ws.close(None).await;
        return;
    }
    let mut lease = signal_rx.clone();
    let mut last_hello: Option<Value> = None;
    let mut helper_mic_offered = false;
    let mut last_touch = Instant::now();
    // Started on the viewer's first `ma,1`, so viewers that never arm cost nothing.
    let mut route: Option<RouteWorker> = None;
    let silence = tokio::time::sleep(release_after);
    tokio::pin!(silence);
    let mut released_for_silence = false;
    let mut press = Press::None;
    // After the silence limit gave the input back: the viewer's words take it again once they
    // have gone on for `RETURN_GRACE` without the press ending (`take_back`).
    let mut awaiting_word = false;
    let take_back = tokio::time::sleep(RETURN_GRACE);
    tokio::pin!(take_back);
    let mut take_back_pending = false;

    loop {
        // CDXC:RemoteScreen 2026-12-22 WHY: a fixed order, not a random one. The lease comes
        // first, so a lease that ends as its helper dies still closes the viewer with 4001 and its
        // page does not retry. The viewer comes before the silence limit, so an answer that waited
        // while a send to the viewer was slow counts before the limit can let go of held input.
        // The limit comes before the helper, so a steady stream of frames cannot hold it off.
        tokio::select! {
            biased;
            changed = signal_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let next = *signal_rx.borrow_and_update();
                let lost_control = signal.has_control && !next.has_control;
                let lost_mic = signal.mic_enabled && !next.mic_enabled;
                let lost_sound = signal.sound_enabled && !next.sound_enabled;
                if !next.active {
                    if signal.has_control {
                        let _ = helper_ws.send(Message::Text("r".into())).await;
                        let _ = helper_ws.send(Message::Text("mi,0".into())).await;
                        let _ = helper_ws.send(Message::Text("ma,0".into())).await;
                    }
                    if signal.sound_enabled {
                        let _ = helper_ws.send(Message::Text("au,0".into())).await;
                    }
                    // The viewer closed the screen or its lease ended: the input comes back now.
                    release_route(&route, Duration::ZERO);
                    // The helper's side first (`send_to_viewer`).
                    let _ = helper_ws.close(None).await;
                    let told = client_ws.close(Some(ended_close_frame()));
                    let _ = tokio::time::timeout(ENDED_CLOSE_WAIT, told).await;
                    return;
                }
                if lost_control {
                    let _ = helper_ws.send(Message::Text("r".into())).await;
                    let _ = helper_ws.send(Message::Text("mi,0".into())).await;
                    let _ = helper_ws.send(Message::Text("ma,0".into())).await;
                    // A view-only viewer never keeps the computer's input switched.
                    release_route(&route, input_route::LEAVE_GRACE);
                    press = Press::None;
                } else if lost_mic && next.has_control {
                    let _ = helper_ws.send(Message::Text("mi,0".into())).await;
                    let _ = helper_ws.send(Message::Text("ma,0".into())).await;
                    release_route(&route, input_route::LEAVE_GRACE);
                    press = Press::None;
                }
                if lost_sound {
                    let _ = helper_ws.send(Message::Text("au,0".into())).await;
                    let off = Message::Text(r#"{"t":"audio","on":false}"#.into());
                    let _ = send_to_viewer(&mut client_ws, &mut lease, off).await;
                }
                let prev_eff_mic = helper_mic_offered && signal.has_control && signal.mic_enabled;
                let next_eff_mic = helper_mic_offered && next.has_control && next.mic_enabled;
                // Only send a rewritten `hello` when control/access/sound/clipboard/files changed.
                // Pure mic toggles/mutes use `micOffer` alone so the viewer never resets its video
                // decoder or locks input on a still screen.
                let non_mic_changed = signal.has_control != next.has_control
                    || signal.granted_control != next.granted_control
                    || signal.sound_enabled != next.sound_enabled
                    || signal.clipboard_enabled != next.clipboard_enabled
                    || signal.file_transfer_enabled != next.file_transfer_enabled;
                signal = next;
                if non_mic_changed {
                    if let Some(raw_hello) = &last_hello {
                        let updated = rewrite_hello(raw_hello, signal, helper_mic_offered);
                        let updated = Message::Text(updated.into());
                        if send_to_viewer(&mut client_ws, &mut lease, updated).await.is_err() {
                            break;
                        }
                        // Request a keyframe as defense-in-depth for older viewer workers that
                        // reset their decoder on `hello`.
                        let _ = helper_ws.send(Message::Text("kf".into())).await;
                    }
                }
                if prev_eff_mic != next_eff_mic || lost_control || (lost_mic && next.has_control) {
                    let msg = serde_json::json!({ "t": "micOffer", "on": next_eff_mic }).to_string();
                    let msg = Message::Text(msg.into());
                    if send_to_viewer(&mut client_ws, &mut lease, msg).await.is_err() {
                        break;
                    }
                }
            }
            from_client = client_ws.next() => {
                let Some(Ok(msg)) = from_client else {
                    break;
                };
                silence
                    .as_mut()
                    .reset(tokio::time::Instant::now() + release_after);
                let returning = std::mem::replace(&mut released_for_silence, false);
                if last_touch.elapsed() >= LEASE_TOUCH_INTERVAL {
                    helper::touch_lease(&lease_id);
                    last_touch = Instant::now();
                }
                // Heard from again after the silence limit gave the input back: a press or Keep on
                // still on takes it again with its words, unless the press ends meanwhile.
                let ends_press = match &msg {
                    Message::Text(text) => is_mic_stop_text(text.as_str()),
                    Message::Close(_) => true,
                    _ => false,
                };
                if returning && press == Press::Talking {
                    awaiting_word = true;
                }
                if awaiting_word {
                    let keys_let_go = matches!(&msg, Message::Text(text) if text.as_str() == "r");
                    if ends_press || keys_let_go {
                        // A stall the page ended itself: its last frames, its key release and its
                        // stop come in together, and the input stays the computer's own.
                        take_back_pending = false;
                        awaiting_word = !ends_press;
                    } else if is_mic_audio(&msg) && !take_back_pending {
                        take_back
                            .as_mut()
                            .reset(tokio::time::Instant::now() + RETURN_GRACE);
                        take_back_pending = true;
                    }
                }
                match msg {
                    Message::Text(text) => {
                        if !allow_client_text(text.as_str(), signal) {
                            let cmd = text.as_str().split_once(',').map_or(text.as_str(), |(c, _)| c);
                            if cmd == "c" && signal.has_control && !signal.clipboard_enabled {
                                let refused = Message::Text(CLIP_REFUSED.into());
                                let _ = send_to_viewer(&mut client_ws, &mut lease, refused).await;
                            }
                            continue;
                        }
                        // The input switches on the press and goes back once the helper has
                        // played the last word (`micPlayedOut` below); opening the panel only
                        // tells the viewer what it is (see `input_route.rs`).
                        if mic_arm_text(text.as_str()) == Some(true) {
                            let (tx, _) = route
                                .get_or_insert_with(|| spawn_route_worker(lease_id.clone()));
                            let _ = tx.send(RouteCmd::Describe);
                        }
                        match mic_press_text(text.as_str()) {
                            Some(true) => {
                                claim_route(&mut route, &lease_id);
                                press = Press::Talking;
                                awaiting_word = false;
                                take_back_pending = false;
                            }
                            Some(false) => {
                                release_route(&route, input_route::PLAYED_OUT_NET);
                                if press == Press::Talking {
                                    press = Press::LetGo;
                                }
                            }
                            None => {}
                        }
                        if helper_ws.send(Message::Text(text)).await.is_err() {
                            break;
                        }
                    }
                    Message::Binary(data) => {
                        if !allow_client_binary(data.as_ref(), signal) {
                            if data.first().copied() == Some(BIN_CLIENT_CLIP_IMAGE)
                                && signal.has_control
                                && !signal.clipboard_enabled
                            {
                                let refused = Message::Text(CLIP_REFUSED.into());
                                let _ = send_to_viewer(&mut client_ws, &mut lease, refused).await;
                            }
                            continue;
                        }
                        if helper_ws.send(Message::Binary(data)).await.is_err() {
                            break;
                        }
                    }
                    Message::Ping(p) => {
                        if helper_ws.send(Message::Ping(p)).await.is_err() {
                            break;
                        }
                    }
                    Message::Pong(p) => {
                        if helper_ws.send(Message::Pong(p)).await.is_err() {
                            break;
                        }
                    }
                    Message::Close(frame) => {
                        let _ = helper_ws.send(Message::Close(frame)).await;
                        break;
                    }
                    Message::Frame(_) => {}
                }
            }
            () = &mut silence, if signal.has_control && !released_for_silence => {
                // No sign of life from the viewer: let go of what it holds, keep the lease.
                if helper_ws.send(Message::Text("r".into())).await.is_err() {
                    break;
                }
                // The computer's own microphone comes back now (see `INPUT_RELEASE_AFTER`).
                if press != Press::None {
                    release_route(&route, Duration::ZERO);
                    if press == Press::LetGo {
                        press = Press::None;
                    }
                }
                released_for_silence = true;
                awaiting_word = false;
                take_back_pending = false;
            }
            () = &mut take_back, if take_back_pending => {
                take_back_pending = false;
                awaiting_word = false;
                if press == Press::Talking {
                    claim_route(&mut route, &lease_id);
                }
            }
            routed = async {
                match route.as_mut() {
                    Some((_, outcomes)) => outcomes.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                if let Some(outcome) = routed {
                    let outcome = Message::Text(outcome.into());
                    if send_to_viewer(&mut client_ws, &mut lease, outcome).await.is_err() {
                        break;
                    }
                }
            }
            from_helper = helper_ws.next() => {
                let Some(Ok(msg)) = from_helper else {
                    break;
                };
                let ends = matches!(msg, Message::Close(_));
                let out = match msg {
                    Message::Text(text) => {
                        // The last word of the press that was let go: a press that began since
                        // keeps the input. A refused press has nothing to play.
                        let played_out =
                            mic_played_out_text(text.as_str()) && press == Press::LetGo;
                        if played_out || (mic_refused_text(text.as_str()) && press != Press::None) {
                            release_route(&route, Duration::ZERO);
                            press = Press::None;
                        }
                        let Some(out) = filter_server_text(
                            text.as_str(),
                            signal,
                            &mut last_hello,
                            &mut helper_mic_offered,
                        ) else {
                            continue;
                        };
                        Message::Text(out.into())
                    }
                    Message::Binary(data) if !allow_server_binary(data.as_ref(), signal) => continue,
                    Message::Frame(_) => continue,
                    other => other,
                };
                let sent = send_to_viewer(&mut client_ws, &mut lease, out).await;
                // When the lease ended too, the viewer gets that as the reason (`changed` above).
                if sent.is_err() || (ends && lease.borrow().active) {
                    break;
                }
            }
        }
    }

    if signal.has_control {
        let _ = helper_ws.send(Message::Text("r".into())).await;
        let _ = helper_ws.send(Message::Text("mi,0".into())).await;
    }
    // The link dropped: a phone usually comes back within seconds, so the input waits a little
    // (dropping `route` closes the worker, which gives the claim the link-lost grace).
    drop(route);
    let _ = helper_ws.close(None).await;
    let _ = client_ws.close(None).await;
}

/// Headers that must not reach the helper: gxserver's own credentials, the viewer's host and
/// cookies, forwarding claims, and hop-by-hop headers (kept for a WebSocket upgrade).
fn dropped_request_header(name: &HeaderName, upgrade: bool) -> bool {
    match name.as_str() {
        "host"
        | "authorization"
        | "cookie"
        | "x-forwarded-for"
        | "x-forwarded-host"
        | "x-forwarded-proto"
        | "x-real-ip"
        | "forwarded"
        | "proxy-connection"
        | "keep-alive"
        | "transfer-encoding"
        | "te"
        | "trailer"
        | "x-gxserver-protocol-version"
        | "x-ghostex-caller-session" => true,
        "connection" | "upgrade" => !upgrade,
        _ => false,
    }
}

fn hop_by_hop(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

fn plain(status: StatusCode, message: &'static str) -> Response<Body> {
    let mut response = Response::new(Body::from(message));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn view_only_blocks_input_clipboard_mic_and_mutating_http() {
        // Control-granted viewer currently watching (e.g. toggled View only or another device holds control).
        let watching_ctrl_grant = LeaseSignal {
            active: true,
            granted_control: true,
            has_control: false,
            clipboard_enabled: false,
            file_transfer_enabled: true,
            sound_enabled: true,
            mic_enabled: false,
            window_scope_locked: false,
        };
        assert!(allow_client_text("a,42", watching_ctrl_grant));
        assert!(allow_client_text("v,1", watching_ctrl_grant));
        assert!(allow_client_text("au,1", watching_ctrl_grant));
        assert!(allow_client_text("kf", watching_ctrl_grant));
        assert!(allow_client_text("po,1234", watching_ctrl_grant));
        assert!(allow_client_text("co,hevc,h264", watching_ctrl_grant));
        assert!(allow_client_text("px,921600", watching_ctrl_grant));
        for direct_route in ["do,v=0", "dc,candidate:1", "dx"] {
            assert!(allow_client_text(direct_route, watching_ctrl_grant));
        }
        assert!(!allow_client_text("m,10,20", watching_ctrl_grant));
        assert!(!allow_client_text("b,1,1", watching_ctrl_grant));
        assert!(!allow_client_text("k,65,1", watching_ctrl_grant));
        assert!(!allow_client_text("c,hello", watching_ctrl_grant));
        assert!(!allow_client_text("ds,2", watching_ctrl_grant));
        assert!(!allow_client_text("win,42", watching_ctrl_grant));
        assert!(!allow_client_text("mi,1", watching_ctrl_grant));
        assert!(allow_client_text("mi,0", watching_ctrl_grant));
        // A view-only viewer never arms the microphone (so never switches the input); disarming
        // always passes.
        assert!(!allow_client_text("ma,1", watching_ctrl_grant));
        assert!(allow_client_text("ma,0", watching_ctrl_grant));
        assert!(!allow_client_binary(
            &[BIN_CLIENT_CLIP_IMAGE, 1],
            watching_ctrl_grant
        ));
        assert!(!allow_client_binary(
            &[BIN_CLIENT_MIC_OPUS, 1],
            watching_ctrl_grant
        ));

        assert!(blocked_http_route(&Method::POST, "input", watching_ctrl_grant).is_some());
        assert!(blocked_http_route(&Method::POST, "displays", watching_ctrl_grant).is_some());
        assert!(blocked_http_route(&Method::POST, "windows", watching_ctrl_grant).is_some());
        assert!(blocked_http_route(&Method::POST, "files/upload", watching_ctrl_grant).is_some());
        // Under the explicit allow-list, the display and window HTTP routes are gxserver's own
        // too: viewers switch both over the socket (`ds`, `win`).
        assert!(blocked_http_route(&Method::GET, "displays", watching_ctrl_grant).is_some());
        assert!(blocked_http_route(&Method::GET, "windows", watching_ctrl_grant).is_some());
        assert!(blocked_http_route(&Method::GET, "files/list", watching_ctrl_grant).is_none());

        // Locked window scope blocks display switch over both HTTP and WS even with control.
        let locked_win_sig = LeaseSignal {
            active: true,
            granted_control: true,
            has_control: true,
            clipboard_enabled: false,
            file_transfer_enabled: true,
            sound_enabled: false,
            mic_enabled: false,
            window_scope_locked: true,
        };
        assert!(!allow_client_text("ds,2", locked_win_sig));
        assert!(allow_client_text("win,42", locked_win_sig));
        assert!(blocked_http_route(&Method::POST, "displays", locked_win_sig).is_some());
        // Switching windows goes over the socket (`win`, allowed above); the HTTP route is
        // gxserver's own since the allow list.
        assert!(blocked_http_route(&Method::POST, "windows", locked_win_sig).is_some());
    }

    #[test]
    fn control_gates_clipboard_and_mic_independently() {
        let mut sig = LeaseSignal {
            active: true,
            granted_control: true,
            has_control: true,
            clipboard_enabled: false,
            file_transfer_enabled: true,
            sound_enabled: true,
            mic_enabled: false,
            window_scope_locked: false,
        };
        assert!(allow_client_text("m,10,20", sig));
        assert!(allow_client_text("k,65,1", sig));
        assert!(!allow_client_text("c,secret", sig));
        assert!(!allow_client_text("mi,1", sig));
        assert!(allow_client_text("mi,0", sig));
        assert!(allow_client_text("mi,0,ptt", sig));
        assert!(!allow_client_text("ma,1", sig));
        assert!(allow_client_text("ma,0", sig));
        assert_eq!(mic_arm_text("ma,1"), Some(true));
        assert_eq!(mic_arm_text("ma,0"), Some(false));
        assert_eq!(mic_arm_text("mi,1"), None);
        // Parse identically to the helper's `ma,<flag>` handler.
        assert_eq!(mic_arm_text("ma,1,extra"), Some(true));
        assert_eq!(mic_arm_text("ma,2"), Some(false));
        assert!(!allow_client_binary(&[BIN_CLIENT_CLIP_IMAGE, 1], sig));
        assert!(!allow_client_binary(&[BIN_CLIENT_MIC_OPUS, 1], sig));
        assert!(!allow_server_binary(&[BIN_SERVER_CLIP_IMAGE, 1], sig));
        assert!(allow_server_binary(&[0x01, 0x02], sig));

        let mut last_hello = None;
        let mut mic_offered = false;
        assert!(filter_server_text(
            r#"{"t":"clip","d":"host-secret"}"#,
            sig,
            &mut last_hello,
            &mut mic_offered
        )
        .is_none());

        sig.clipboard_enabled = true;
        sig.mic_enabled = true;
        assert!(allow_client_text("c,ok", sig));
        assert!(allow_client_text("mi,1", sig));
        assert!(allow_client_text("ma,1", sig));
        assert!(allow_server_binary(&[BIN_SERVER_CLIP_IMAGE, 1], sig));
        assert!(filter_server_text(
            r#"{"t":"clip","d":"ok"}"#,
            sig,
            &mut last_hello,
            &mut mic_offered
        )
        .is_some());
    }

    #[test]
    fn hello_rewrites_read_only_upload_and_mic_per_lease() {
        let raw = json!({
            "t": "hello",
            "w": 1920,
            "h": 1080,
            "audio": true,
            "mic": true,
            "readOnly": false,
            "files": { "upload": true, "download": true, "dir": "Downloads" }
        });
        // Control-granted lease temporarily watching: keeps grantedAccessLevel="control" so the
        // desktop View only button can take control back.
        let watching_sig = LeaseSignal {
            active: true,
            granted_control: true,
            has_control: false,
            clipboard_enabled: false,
            file_transfer_enabled: true,
            sound_enabled: true,
            mic_enabled: false,
            window_scope_locked: false,
        };
        let mut last_hello = None;
        let mut mic_offered = false;
        let out = filter_server_text(
            &raw.to_string(),
            watching_sig,
            &mut last_hello,
            &mut mic_offered,
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(parsed["readOnly"], Value::Bool(true));
        assert_eq!(
            parsed["grantedAccessLevel"],
            Value::String("control".into())
        );
        assert_eq!(parsed["mic"], Value::Bool(false));
        assert_eq!(parsed["clipboard"], Value::Bool(false));
        assert_eq!(parsed["files"]["upload"], Value::Bool(false));
        assert_eq!(parsed["files"]["download"], Value::Bool(true));
        assert!(last_hello.is_some());

        // Upgrading to control with mic enabled restores upload and mic.
        let ctrl_sig = LeaseSignal {
            active: true,
            granted_control: true,
            has_control: true,
            clipboard_enabled: true,
            file_transfer_enabled: true,
            sound_enabled: true,
            mic_enabled: true,
            window_scope_locked: false,
        };
        let upgraded: Value = serde_json::from_str(&rewrite_hello(
            last_hello.as_ref().unwrap(),
            ctrl_sig,
            mic_offered,
        ))
        .unwrap();
        assert_eq!(upgraded["readOnly"], Value::Bool(false));
        assert_eq!(
            upgraded["grantedAccessLevel"],
            Value::String("control".into())
        );
        assert_eq!(upgraded["mic"], Value::Bool(true));
        assert_eq!(upgraded["clipboard"], Value::Bool(true));
        assert_eq!(upgraded["files"]["upload"], Value::Bool(true));

        // micOffer is forced false for view-only or mic-disabled leases and passed through when allowed.
        let mut h = None;
        let mut offered_flag = false;
        let offer_view = filter_server_text(
            r#"{"t":"micOffer","on":true}"#,
            watching_sig,
            &mut h,
            &mut offered_flag,
        )
        .unwrap();
        assert!(offered_flag);
        assert_eq!(
            serde_json::from_str::<Value>(&offer_view).unwrap()["on"],
            Value::Bool(false)
        );
        let offer_ctrl = filter_server_text(
            r#"{"t":"micOffer","on":true}"#,
            ctrl_sig,
            &mut h,
            &mut offered_flag,
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&offer_ctrl).unwrap()["on"],
            Value::Bool(true)
        );
    }

    /// A view-only phone must never reach internal helper routes such as `/audio-input`. Only what
    /// a viewer needs passes; the rest is gxserver's own.
    #[test]
    fn helper_routes_for_gxserver_are_closed_to_every_viewer() {
        let base = LeaseSignal {
            active: true,
            granted_control: true,
            has_control: true,
            clipboard_enabled: true,
            file_transfer_enabled: true,
            sound_enabled: true,
            mic_enabled: true,
            window_scope_locked: false,
        };
        let watching = LeaseSignal {
            has_control: false,
            ..base
        };
        let view_only = LeaseSignal {
            granted_control: false,
            has_control: false,
            mic_enabled: false,
            ..base
        };
        // Every route a viewer reads, and who reads it (derived from all callers, including released
        // versions; v14.0.0's phone loads only the page).
        let read_by_viewers = [
            (
                "",
                "the page: phone ViewerStage.tsx WebView, desktop web_view.rs",
            ),
            ("index.html", "the page"),
            ("client.js", "web/index.html"),
            ("worker.js", "web/src/client/main.ts"),
            ("audio.js", "web/src/client/audio.ts"),
            ("mic.js", "web/src/client/mic.ts"),
            ("favicon.ico", "web/index.html"),
            ("inter.woff2", "web/index.html"),
            ("ws", "web/src/client/main.ts, desktop native_viewer.rs"),
            (
                "healthz",
                "phone hostBridge.ts probeScreenDelayMs, desktop screen_link.rs delay",
            ),
            (
                "screenshot",
                "phone hostBridge.ts fetchScreenScreenshot, desktop screen_link.rs screenshot",
            ),
        ];
        for signal in [base, watching, view_only] {
            for method in [Method::GET, Method::POST, Method::PUT, Method::HEAD] {
                for route in [
                    "audio-input",
                    "audio-input/",
                    "/audio-input",
                    "audio-input?set=1",
                    "snapshot",
                    "record",
                    "record/start",
                    "record/stop",
                    "wait",
                    "stats",
                    "input",
                    "displays",
                    "windows",
                ] {
                    assert!(
                        blocked_http_route(&method, route, signal).is_some(),
                        "{method} {route} must stay gxserver's own ({signal:?})"
                    );
                }
            }
            for (route, caller) in read_by_viewers {
                for method in [Method::GET, Method::HEAD] {
                    assert!(
                        blocked_http_route(&method, route, signal).is_none(),
                        "{method} {route:?} is read by {caller} ({signal:?})"
                    );
                }
                assert!(
                    blocked_http_route(&Method::POST, route, signal).is_some(),
                    "{route}"
                );
            }
        }
        // The file panel keeps its rules: control granted and transfers on; uploads with control.
        assert!(blocked_http_route(&Method::GET, "files/list", base).is_none());
        assert!(blocked_http_route(&Method::GET, "files/download?path=a.txt", watching).is_none());
        assert!(blocked_http_route(&Method::PUT, "files/upload", base).is_none());
        assert!(blocked_http_route(&Method::PUT, "files/upload", watching).is_some());
        assert!(blocked_http_route(&Method::GET, "files/list", view_only).is_some());
        assert!(blocked_http_route(&Method::DELETE, "files/list", base).is_some());
    }

    #[test]
    fn view_only_blocks_files_download_sound_and_clipboard() {
        let view_sig = LeaseSignal {
            active: true,
            granted_control: false,
            has_control: false,
            clipboard_enabled: true,
            file_transfer_enabled: false,
            sound_enabled: false,
            mic_enabled: false,
            window_scope_locked: false,
        };
        // View-only must not list or download home folder files or dotfiles.
        assert!(blocked_http_route(&Method::GET, "files/list", view_sig).is_some());
        assert!(blocked_http_route(
            &Method::GET,
            "files/download?path=.ssh/id_ed25519",
            view_sig
        )
        .is_some());
        // View-only must not receive host clipboard text/images even if clipboard_enabled is true.
        let mut last_hello = None;
        let mut mic_offered = false;
        assert!(filter_server_text(
            r#"{"t":"clip","d":"secret-pw"}"#,
            view_sig,
            &mut last_hello,
            &mut mic_offered
        )
        .is_none());
        assert!(!allow_server_binary(&[BIN_SERVER_CLIP_IMAGE, 1], view_sig));
        // View-only must not turn on or receive desktop sound.
        assert!(!allow_client_text("au,1", view_sig));
        assert!(!allow_client_text("au,2", view_sig));
        assert!(allow_client_text("au,0", view_sig));
        assert!(!allow_server_binary(&[BIN_SERVER_AUDIO_OPUS, 1], view_sig));
        assert!(!allow_server_binary(&[BIN_SERVER_AUDIO_PCM, 1], view_sig));
        let audio_msg = filter_server_text(
            r#"{"t":"audio","on":true}"#,
            view_sig,
            &mut last_hello,
            &mut mic_offered,
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&audio_msg).unwrap()["on"],
            Value::Bool(false)
        );
        // Hello rewrites both files.download=false, files.upload=false, audio=false, grantedAccessLevel="view".
        let raw_hello = json!({
            "t": "hello",
            "w": 1920,
            "h": 1080,
            "audio": true,
            "mic": true,
            "readOnly": false,
            "files": { "upload": true, "download": true, "dir": "Downloads" }
        });
        let rewritten: Value = serde_json::from_str(
            &filter_server_text(
                &raw_hello.to_string(),
                view_sig,
                &mut last_hello,
                &mut mic_offered,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(rewritten["readOnly"], Value::Bool(true));
        assert_eq!(
            rewritten["grantedAccessLevel"],
            Value::String("view".into())
        );
        assert_eq!(rewritten["audio"], Value::Bool(false));
        assert_eq!(rewritten["files"]["upload"], Value::Bool(false));
        assert_eq!(rewritten["files"]["download"], Value::Bool(false));
    }

    /// Tests that drive the one input route of this process run one at a time.
    static ROUTE_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// A proxy between a stand-in viewer and helper, over a stand-in for Core Audio whose default
    /// input starts on AirPods.
    struct RouteHarness {
        client: WebSocketStream<tokio::io::DuplexStream>,
        helper: WebSocketStream<tokio::io::DuplexStream>,
        devices: std::path::PathBuf,
        _dir: tempfile::TempDir,
        _sig_tx: watch::Sender<LeaseSignal>,
    }

    impl RouteHarness {
        async fn start(silence_limit: Duration) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let devices = dir.path().join("inputs.json");
            std::fs::write(
                &devices,
                json!({
                    "default": "airpods",
                    "inputs": [
                        { "uid": "BuiltInMicrophoneDevice", "name": "MacBook Pro Microphone", "builtIn": true },
                        { "uid": "airpods", "name": "AirPods" },
                        { "uid": input_route::GHOSTEX_MIC_UID, "name": "Ghostex Microphone" }
                    ]
                })
                .to_string(),
            )
            .unwrap();
            input_route::install_file_route_for_test(
                dir.path().join("route.json"),
                devices.clone(),
            );
            let (client_io, proxy_client_io) = tokio::io::duplex(64 * 1024);
            let (helper_io, proxy_helper_io) = tokio::io::duplex(64 * 1024);
            let client =
                WebSocketStream::from_raw_socket(client_io, Role::Client, Some(ws_config())).await;
            let proxy_client =
                WebSocketStream::from_raw_socket(proxy_client_io, Role::Server, Some(ws_config()))
                    .await;
            let helper =
                WebSocketStream::from_raw_socket(helper_io, Role::Server, Some(ws_config())).await;
            let proxy_helper =
                WebSocketStream::from_raw_socket(proxy_helper_io, Role::Client, Some(ws_config()))
                    .await;
            let signal = LeaseSignal {
                active: true,
                granted_control: true,
                has_control: true,
                clipboard_enabled: false,
                file_transfer_enabled: true,
                sound_enabled: false,
                mic_enabled: true,
                window_scope_locked: false,
            };
            let (sig_tx, sig_rx) = watch::channel(signal);
            tokio::spawn(proxy_ws_releasing_after(
                "route-lease".into(),
                sig_rx,
                proxy_client,
                proxy_helper,
                silence_limit,
            ));
            Self {
                client,
                helper,
                devices,
                _dir: dir,
                _sig_tx: sig_tx,
            }
        }

        fn default_input(&self) -> String {
            let v: Value =
                serde_json::from_str(&std::fs::read_to_string(&self.devices).unwrap()).unwrap();
            v["default"].as_str().unwrap().to_string()
        }

        /// The default input becomes `uid` within a second.
        async fn becomes(&self, uid: &str) -> bool {
            for _ in 0..40 {
                if self.default_input() == uid {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            false
        }

        /// The viewer sends `text`, and the helper gets it.
        async fn viewer_says(&mut self, text: &str) {
            self.client.send(Message::Text(text.into())).await.unwrap();
            let got = self.helper.next().await.unwrap().unwrap();
            assert_eq!(got.into_text().unwrap().as_str(), text);
        }

        async fn helper_says(&mut self, text: &str) {
            self.helper.send(Message::Text(text.into())).await.unwrap();
        }

        /// The viewer sends a frame of its microphone, and the helper gets it.
        async fn viewer_talks(&mut self) {
            let frame = vec![BIN_CLIENT_MIC_OPUS, 1, 2, 3];
            self.client
                .send(Message::Binary(frame.clone().into()))
                .await
                .unwrap();
            let got = self.helper.next().await.unwrap().unwrap();
            assert_eq!(got.into_data().as_ref(), frame.as_slice());
        }

        /// The default input is still `uid` after `ms`.
        async fn stays(&self, uid: &str, ms: u64) -> bool {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            self.default_input() == uid
        }
    }

    /// When the helper's "last word played" for a press that ended arrives after the next press
    /// began, it belongs to the earlier press and must not end the new one's claim.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_late_last_word_of_one_press_does_not_end_the_next() {
        let _one_at_a_time = ROUTE_TESTS.lock().await;
        let mut h = RouteHarness::start(Duration::from_secs(60)).await;
        h.viewer_says("ma,1").await;
        h.viewer_says("mi,1,ptt,150").await;
        assert!(h.becomes(input_route::GHOSTEX_MIC_UID).await);
        h.viewer_says("mi,0,ptt").await;
        h.viewer_says("mi,1,ptt,150").await;
        h.helper_says(r#"{"t":"micPlayedOut"}"#).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            h.default_input(),
            input_route::GHOSTEX_MIC_UID,
            "the second press still holds the input"
        );
        h.viewer_says("mi,0,ptt").await;
        h.helper_says(r#"{"t":"micPlayedOut"}"#).await;
        assert!(
            h.becomes("airpods").await,
            "its own last word gives it back"
        );
    }

    /// When the helper refuses a press (or another viewer takes the microphone), nothing is said,
    /// so the input goes back at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refused_press_gives_the_input_back_at_once() {
        let _one_at_a_time = ROUTE_TESTS.lock().await;
        let mut h = RouteHarness::start(Duration::from_secs(60)).await;
        h.viewer_says("ma,1").await;
        h.viewer_says("mi,1,ptt,150").await;
        assert!(h.becomes(input_route::GHOSTEX_MIC_UID).await);
        h.helper_says(r#"{"t":"mic","on":false}"#).await;
        assert!(h.becomes("airpods").await);
    }

    /// A link that drops without a word gives the input back at the silence limit that lets go of
    /// held keys; Keep on that is still active takes it again as soon as the viewer is heard from.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_silent_link_gives_the_input_back_and_takes_it_again_on_return() {
        let _one_at_a_time = ROUTE_TESTS.lock().await;
        let mut h = RouteHarness::start(Duration::from_millis(300)).await;
        h.viewer_says("ma,1").await;
        h.viewer_says("mi,1,live").await;
        assert!(h.becomes(input_route::GHOSTEX_MIC_UID).await);
        // Nothing from the viewer: the limit lets go of the keys (`r`) and of the input.
        let let_go = h.helper.next().await.unwrap().unwrap();
        assert_eq!(let_go.into_text().unwrap().as_str(), "r");
        assert!(h.becomes("airpods").await, "back at the silence limit");
        // The viewer is heard from again, its Keep on still on: its words take the input again.
        h.viewer_talks().await;
        h.viewer_talks().await;
        assert!(h.becomes(input_route::GHOSTEX_MIC_UID).await, "taken again");
        h.viewer_says("mi,0").await;
        h.helper_says(r#"{"t":"micPlayedOut"}"#).await;
        assert!(h.becomes("airpods").await);
    }

    /// After the silence limit only the viewer's audio frames take the input again; a ping reply
    /// or key release does not.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pong_or_a_key_release_after_the_silence_takes_nothing_back() {
        let _one_at_a_time = ROUTE_TESTS.lock().await;
        let mut h = RouteHarness::start(Duration::from_millis(300)).await;
        h.viewer_says("mi,1,live").await;
        assert!(h.becomes(input_route::GHOSTEX_MIC_UID).await);
        let let_go = h.helper.next().await.unwrap().unwrap();
        assert_eq!(let_go.into_text().unwrap().as_str(), "r");
        assert!(h.becomes("airpods").await, "back at the silence limit");
        h.viewer_says("po,1").await;
        h.viewer_says("r").await;
        assert!(h.stays("airpods", 250).await, "no word, no switch");
    }

    /// A stall the page ended itself arrives as its last frames, key release, and stop all at
    /// once: the press is over, so the input does not switch back for those few milliseconds.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_returning_stall_that_ended_the_press_switches_nothing() {
        let _one_at_a_time = ROUTE_TESTS.lock().await;
        let mut h = RouteHarness::start(Duration::from_millis(300)).await;
        h.viewer_says("mi,1,ptt").await;
        assert!(h.becomes(input_route::GHOSTEX_MIC_UID).await);
        let let_go = h.helper.next().await.unwrap().unwrap();
        assert_eq!(let_go.into_text().unwrap().as_str(), "r");
        assert!(h.becomes("airpods").await, "back at the silence limit");
        h.viewer_talks().await;
        h.viewer_says("r").await;
        h.viewer_says("mi,0,ptt").await;
        assert!(
            h.stays("airpods", 250).await,
            "the input stays the computer's own"
        );
    }

    /// End-to-end press routing on a stand-in for Core Audio: opening the panel (`ma,1`) switches
    /// nothing and tells the viewer it switches on the press; the press (`mi,1,ptt`) makes Ghostex
    /// Microphone the default input; letting go (`mi,0,ptt`) keeps it while the helper still plays,
    /// and the helper's `micPlayedOut` puts the previous input back at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_press_switches_the_input_and_the_last_word_gives_it_back() {
        let _one_at_a_time = ROUTE_TESTS.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let devices = dir.path().join("inputs.json");
        std::fs::write(
            &devices,
            json!({
                "default": "airpods",
                "inputs": [
                    { "uid": "BuiltInMicrophoneDevice", "name": "MacBook Pro Microphone", "builtIn": true },
                    { "uid": "airpods", "name": "AirPods" },
                    { "uid": input_route::GHOSTEX_MIC_UID, "name": "Ghostex Microphone" }
                ]
            })
            .to_string(),
        )
        .unwrap();
        input_route::install_file_route_for_test(dir.path().join("route.json"), devices.clone());
        let default_input = || {
            let v: Value =
                serde_json::from_str(&std::fs::read_to_string(&devices).unwrap()).unwrap();
            v["default"].as_str().unwrap().to_string()
        };

        let (client_io, proxy_client_io) = tokio::io::duplex(64 * 1024);
        let (helper_io, proxy_helper_io) = tokio::io::duplex(64 * 1024);
        let mut client_ws =
            WebSocketStream::from_raw_socket(client_io, Role::Client, Some(ws_config())).await;
        let proxy_client_ws =
            WebSocketStream::from_raw_socket(proxy_client_io, Role::Server, Some(ws_config()))
                .await;
        let mut helper_ws =
            WebSocketStream::from_raw_socket(helper_io, Role::Server, Some(ws_config())).await;
        let proxy_helper_ws =
            WebSocketStream::from_raw_socket(proxy_helper_io, Role::Client, Some(ws_config()))
                .await;
        let signal = LeaseSignal {
            active: true,
            granted_control: true,
            has_control: true,
            clipboard_enabled: false,
            file_transfer_enabled: true,
            sound_enabled: false,
            mic_enabled: true,
            window_scope_locked: false,
        };
        let (_sig_tx, sig_rx) = watch::channel(signal);
        let task = tokio::spawn(proxy_ws(
            "route-lease".into(),
            sig_rx,
            proxy_client_ws,
            proxy_helper_ws,
        ));

        async fn next_text(ws: &mut WebSocketStream<tokio::io::DuplexStream>) -> String {
            ws.next()
                .await
                .unwrap()
                .unwrap()
                .into_text()
                .unwrap()
                .to_string()
        }

        client_ws.send(Message::Text("ma,1".into())).await.unwrap();
        assert_eq!(
            next_text(&mut helper_ws).await,
            "ma,1",
            "the helper warms its sink too"
        );
        let told: Value = serde_json::from_str(&next_text(&mut client_ws).await).unwrap();
        assert_eq!(told["t"], "micRoute");
        assert_eq!(told["reason"], "onPress", "{told}");
        assert_eq!(told["switched"], Value::Bool(false), "{told}");
        assert_eq!(told["current"], "AirPods", "{told}");
        assert_eq!(
            default_input(),
            "airpods",
            "opening the panel switches nothing"
        );

        client_ws
            .send(Message::Text("mi,1,ptt,150".into()))
            .await
            .unwrap();
        assert_eq!(next_text(&mut helper_ws).await, "mi,1,ptt,150");
        let told: Value = serde_json::from_str(&next_text(&mut client_ws).await).unwrap();
        assert_eq!(told["t"], "micRoute");
        assert_eq!(told["switched"], Value::Bool(true), "{told}");
        assert_eq!(told["previous"], "AirPods");
        assert_eq!(default_input(), input_route::GHOSTEX_MIC_UID);

        client_ws
            .send(Message::Text("mi,0,ptt".into()))
            .await
            .unwrap();
        assert_eq!(next_text(&mut helper_ws).await, "mi,0,ptt");
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(
            default_input(),
            input_route::GHOSTEX_MIC_UID,
            "kept while the helper still plays the last words"
        );
        helper_ws
            .send(Message::Text(r#"{"t":"micPlayedOut"}"#.into()))
            .await
            .unwrap();
        assert!(next_text(&mut client_ws).await.contains("micPlayedOut"));
        for _ in 0..40 {
            if default_input() == "airpods" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(
            default_input(),
            "airpods",
            "the previous input is back at once"
        );
        // The record goes once two looks a second apart agree it is back.
        let record = dir.path().join("route.json");
        for _ in 0..80 {
            if !record.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            !record.exists(),
            "the record is gone once the give-back is confirmed"
        );
        task.abort();
    }

    #[tokio::test]
    async fn mic_toggle_sends_mic_offer_without_synthetic_hello() {
        let (client_io, proxy_client_io) = tokio::io::duplex(64 * 1024);
        let (helper_io, proxy_helper_io) = tokio::io::duplex(64 * 1024);

        let mut client_ws =
            WebSocketStream::from_raw_socket(client_io, Role::Client, Some(ws_config())).await;
        let proxy_client_ws =
            WebSocketStream::from_raw_socket(proxy_client_io, Role::Server, Some(ws_config()))
                .await;
        let mut helper_ws =
            WebSocketStream::from_raw_socket(helper_io, Role::Server, Some(ws_config())).await;
        let proxy_helper_ws =
            WebSocketStream::from_raw_socket(proxy_helper_io, Role::Client, Some(ws_config()))
                .await;

        let initial = LeaseSignal {
            active: true,
            granted_control: true,
            has_control: true,
            clipboard_enabled: false,
            file_transfer_enabled: true,
            sound_enabled: true,
            mic_enabled: false,
            window_scope_locked: false,
        };
        let (sig_tx, sig_rx) = watch::channel(initial);
        let task = tokio::spawn(proxy_ws(
            "test-lease".into(),
            sig_rx,
            proxy_client_ws,
            proxy_helper_ws,
        ));

        // 1. Helper sends initial hello with mic=false (session started with mic off).
        helper_ws
            .send(Message::Text(
                r#"{"t":"hello","w":1280,"h":800,"audio":true,"mic":false,"readOnly":false}"#
                    .into(),
            ))
            .await
            .unwrap();
        let first = client_ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        let first_val: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(first_val["t"], "hello");
        assert_eq!(first_val["mic"], Value::Bool(false));

        // 2. Helper emits micOffer:true BEFORE LeaseSignal flips (simulates worst-case race).
        helper_ws
            .send(Message::Text(r#"{"t":"micOffer","on":true}"#.into()))
            .await
            .unwrap();
        let gated = client_ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        let gated_val: Value = serde_json::from_str(&gated).unwrap();
        assert_eq!(gated_val["t"], "micOffer");
        assert_eq!(gated_val["on"], Value::Bool(false));

        // 3. LeaseSignal flips mic_enabled false -> true (mid-session toggle or host Unmute).
        // Proxy MUST deliver micOffer:true AND MUST NOT emit a decoder-resetting synthetic hello.
        let mut enabled = initial;
        enabled.mic_enabled = true;
        sig_tx.send(enabled).unwrap();
        let unmuted = client_ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        let unmuted_val: Value = serde_json::from_str(&unmuted).unwrap();
        assert_eq!(unmuted_val["t"], "micOffer");
        assert_eq!(unmuted_val["on"], Value::Bool(true));

        // 4. Client clipboard write while clipboard_enabled=false gets explicit clipRefused.
        client_ws
            .send(Message::Text("c,blocked-text".into()))
            .await
            .unwrap();
        let refused = client_ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        let refused_val: Value = serde_json::from_str(&refused).unwrap();
        assert_eq!(refused_val["t"], "clipRefused");

        drop(sig_tx);
        let _ = client_ws.close(None).await;
        let _ = helper_ws.close(None).await;
        let _ = task.await;
    }

    type TestWs = WebSocketStream<tokio::io::DuplexStream>;

    /// A proxy between a fake viewer and a fake helper; returns (viewer, helper, signal sender).
    async fn proxied(
        initial: LeaseSignal,
    ) -> (
        TestWs,
        TestWs,
        watch::Sender<LeaseSignal>,
        tokio::task::JoinHandle<()>,
    ) {
        let (client_io, proxy_client_io) = tokio::io::duplex(64 * 1024);
        let (helper_io, proxy_helper_io) = tokio::io::duplex(64 * 1024);
        let client_ws =
            WebSocketStream::from_raw_socket(client_io, Role::Client, Some(ws_config())).await;
        let proxy_client_ws =
            WebSocketStream::from_raw_socket(proxy_client_io, Role::Server, Some(ws_config()))
                .await;
        let helper_ws =
            WebSocketStream::from_raw_socket(helper_io, Role::Server, Some(ws_config())).await;
        let proxy_helper_ws =
            WebSocketStream::from_raw_socket(proxy_helper_io, Role::Client, Some(ws_config()))
                .await;
        let (sig_tx, sig_rx) = watch::channel(initial);
        let task = tokio::spawn(proxy_ws_releasing_after(
            "silence-test-lease".into(),
            sig_rx,
            proxy_client_ws,
            proxy_helper_ws,
            TEST_RELEASE_AFTER,
        ));
        (client_ws, helper_ws, sig_tx, task)
    }

    /// The silence limit in these tests (the real one is `INPUT_RELEASE_AFTER`).
    const TEST_RELEASE_AFTER: Duration = Duration::from_millis(150);

    #[test]
    fn held_input_is_let_go_within_a_few_seconds_of_silence() {
        assert!(INPUT_RELEASE_AFTER <= Duration::from_secs(3));
        assert_eq!(VIEWER_ENDED_CLOSE_CODE, 4001);
    }

    fn controlling() -> LeaseSignal {
        LeaseSignal {
            active: true,
            granted_control: true,
            has_control: true,
            clipboard_enabled: false,
            file_transfer_enabled: true,
            sound_enabled: false,
            mic_enabled: true,
            window_scope_locked: false,
        }
    }

    async fn next_text(ws: &mut TestWs, within: Duration) -> Option<String> {
        match tokio::time::timeout(within, ws.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => Some(text.to_string()),
            _ => None,
        }
    }

    #[tokio::test]
    async fn a_silent_viewer_has_its_held_input_let_go_but_keeps_its_lease_and_microphone() {
        let (mut client_ws, mut helper_ws, sig_tx, task) = proxied(controlling()).await;

        // Nothing from the viewer for the silence limit: the helper is told to let go, once.
        let released = next_text(&mut helper_ws, TEST_RELEASE_AFTER * 4)
            .await
            .expect("held input let go after the silence");
        assert_eq!(released, "r");
        assert_eq!(
            next_text(&mut helper_ws, TEST_RELEASE_AFTER * 4).await,
            None,
            "no second release and no microphone off while the viewer stays silent"
        );

        // A sign of life starts the count again; the socket stayed open the whole time.
        client_ws.send(Message::Text("po,1".into())).await.unwrap();
        assert_eq!(
            next_text(&mut helper_ws, TEST_RELEASE_AFTER).await,
            Some("po,1".into())
        );
        assert_eq!(
            next_text(&mut helper_ws, TEST_RELEASE_AFTER * 4).await,
            Some("r".into())
        );

        drop(sig_tx);
        let _ = client_ws.close(None).await;
        let _ = helper_ws.close(None).await;
        let _ = task.await;
    }

    #[tokio::test]
    async fn a_silent_watcher_sends_nothing_to_the_helper() {
        let mut watching = controlling();
        watching.has_control = false;
        let (mut client_ws, mut helper_ws, sig_tx, task) = proxied(watching).await;
        assert_eq!(
            next_text(&mut helper_ws, TEST_RELEASE_AFTER * 4).await,
            None
        );
        drop(sig_tx);
        let _ = client_ws.close(None).await;
        let _ = helper_ws.close(None).await;
        let _ = task.await;
    }

    #[tokio::test]
    async fn an_ended_lease_closes_the_viewer_socket_with_a_reason_it_does_not_retry() {
        let (mut client_ws, mut helper_ws, sig_tx, task) = proxied(controlling()).await;
        let mut ended = controlling();
        ended.active = false;
        sig_tx.send(ended).unwrap();
        let frame = loop {
            match client_ws.next().await {
                Some(Ok(Message::Close(frame))) => break frame,
                Some(Ok(_)) => continue,
                other => panic!("expected a close frame, got {other:?}"),
            }
        };
        let frame = frame.expect("a close frame with a code");
        assert_eq!(u16::from(frame.code), VIEWER_ENDED_CLOSE_CODE);
        let _ = helper_ws.close(None).await;
        let _ = task.await;
    }

    #[tokio::test]
    async fn an_ended_lease_closes_the_helper_side_of_a_viewer_that_reads_nothing() {
        let (client_ws, mut helper_ws, sig_tx, task) = proxied(controlling()).await;
        // More than the viewer's socket holds, so the proxy is stuck sending it.
        helper_ws
            .send(Message::Binary(vec![0x01; 256 * 1024].into()))
            .await
            .unwrap();
        tokio::time::sleep(TEST_RELEASE_AFTER).await;
        let mut ended = controlling();
        ended.active = false;
        sig_tx.send(ended).unwrap();
        let closed = async {
            while let Some(Ok(message)) = helper_ws.next().await {
                if matches!(message, Message::Close(_)) {
                    return;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(1), closed)
            .await
            .expect("the helper hears of it although the viewer's socket is stuck");
        drop(client_ws);
        let _ = task.await;
    }

    #[tokio::test]
    async fn a_lease_that_ends_as_its_helper_closes_still_tells_the_viewer_why() {
        // `Drop for RunningHelper` ends the lease just before the helper's socket closes. When
        // both are ready at once the viewer must still get 4001, or its page retries a session
        // that is gone. Many rounds, because an unordered loop picks one at random.
        for _ in 0..32 {
            let (mut client_ws, mut helper_ws, sig_tx, task) = proxied(controlling()).await;
            client_ws.send(Message::Text("po,1".into())).await.unwrap();
            assert_eq!(
                next_text(&mut helper_ws, Duration::from_secs(2)).await,
                Some("po,1".into())
            );
            let mut ended = controlling();
            ended.active = false;
            sig_tx.send(ended).unwrap();
            helper_ws.send(Message::Close(None)).await.unwrap();
            let frame = loop {
                match client_ws.next().await {
                    Some(Ok(Message::Close(frame))) => break frame,
                    Some(Ok(_)) => continue,
                    other => panic!("expected a close frame, got {other:?}"),
                }
            };
            assert_eq!(
                frame.map(|frame| u16::from(frame.code)),
                Some(VIEWER_ENDED_CLOSE_CODE)
            );
            let _ = task.await;
        }
    }

    #[tokio::test]
    async fn a_viewer_frame_that_waited_while_the_proxy_was_busy_beats_the_silence_limit() {
        // A frame bigger than the socket buffer keeps the proxy sending to the viewer while the
        // viewer answers and the silence limit runs out. The waiting answer is a sign of life, so
        // the helper gets it and no release. Many rounds, for the same reason as above.
        for _ in 0..12 {
            let (mut client_ws, mut helper_ws, sig_tx, task) = proxied(controlling()).await;
            helper_ws
                .send(Message::Binary(vec![0x01; 256 * 1024].into()))
                .await
                .unwrap();
            client_ws.send(Message::Text("po,1".into())).await.unwrap();
            tokio::time::sleep(TEST_RELEASE_AFTER * 2).await;
            loop {
                match client_ws.next().await {
                    Some(Ok(Message::Binary(_))) => break,
                    Some(Ok(_)) => continue,
                    other => panic!("expected the big frame, got {other:?}"),
                }
            }
            assert_eq!(
                next_text(&mut helper_ws, TEST_RELEASE_AFTER).await,
                Some("po,1".into()),
                "the waiting viewer frame comes first, not a release"
            );
            drop(sig_tx);
            let _ = client_ws.close(None).await;
            let _ = helper_ws.close(None).await;
            let _ = task.await;
        }
    }
}
