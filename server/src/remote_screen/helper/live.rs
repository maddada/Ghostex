use std::io::Write;
use std::time::Duration;

use super::{
    active_target,
    launch::trail,
    lock_live_session, running,
    session::{HelperLiveStats, HelperTarget, RunningHelper},
};
use crate::paths::GxserverPaths;

const STATS_TIMEOUT: Duration = Duration::from_secs(2);

fn write_stdin_lines(session: &mut RunningHelper, lines: impl IntoIterator<Item = String>) {
    let Some(stdin) = session
        .capture
        .as_mut()
        .and_then(|c| c.child.as_mut()?.stdin.as_mut())
    else {
        return;
    };
    for line in lines {
        if stdin.write_all(line.as_bytes()).is_err() {
            break;
        }
    }
    let _ = stdin.flush();
}

/// Lets the running helper's viewers hear this computer, or stops their sound at once.
///
/// CDXC:RemoteScreen 2026-12-17 WHY: a line on the helper's stdin, not one of its HTTP routes: the
/// viewer reaches those through the ticket proxy (proxy.rs), and whoever is watching must not be
/// able to turn the sound back on.
/// SEE-ALSO: apps/screen-helper/src/main.rs (`SOUND_FLAG`).
pub(crate) fn sync_sound(paths: &GxserverPaths) {
    let mut guard = running();
    let Some(helper) = guard.as_mut() else {
        return;
    };
    let blocked = helper.window_scope_locked || helper.capture_read_only;
    // Read under the same lock as the write: two callers at once must not leave the helper with
    // the older choice. Sessions locked to one window keep host system audio off.
    let on = !blocked && crate::remote_screen::gate::remote_screen_sound_enabled(paths);
    let line = if on { "sound on\n" } else { "sound off\n" };
    write_stdin_lines(helper, [line.to_string()]);
}

/// Gives the running helper this computer's Remote screen quality (`remoteScreenQuality`), which
/// it applies to the next frame (apps/screen-helper/src/main.rs `MOTION_FRAMERATE_LINE`).
pub(crate) fn sync_quality(paths: &GxserverPaths) {
    if let Some(helper) = running().as_mut() {
        let quality = crate::remote_screen::gate::remote_screen_quality(paths);
        let line = format!(
            "motion-framerate {} {}\n",
            quality.motion_framerate(),
            quality.roomy_motion_framerate()
        );
        write_stdin_lines(helper, [line]);
    }
}

/// Synchronizes the running helper's microphone gate and Linux FIFO over stdin when
/// `remoteScreenMic` changes.
pub(crate) fn sync_mic(paths: &GxserverPaths) {
    // Built before the lock: on Linux this runs `pactl`, and a stuck sound server must not hold up
    // every other Remote screen call.
    if running().is_none() {
        return;
    }
    let lines = crate::remote_screen::mic::helper_stdin_sync_lines(paths);
    if let Some(helper) = running().as_mut() {
        write_stdin_lines(helper, lines);
    }
}

/// [`sync_mic`] from async code.
pub(crate) async fn sync_mic_off_thread(paths: &GxserverPaths) {
    let paths = paths.clone();
    let _ = tokio::task::spawn_blocking(move || sync_mic(&paths)).await;
}

/// Mutes or unmutes the phone microphone for the current sharing session only, without changing
/// the persisted `remoteScreenMic` setting. Returns `None` if no session is running, or
/// `Some((mic_muted, setting_mic_enabled))`.
pub(crate) fn set_session_mic_muted(paths: &GxserverPaths, muted: bool) -> Option<(bool, bool)> {
    lock_live_session().as_ref()?;
    let setting_enabled = crate::remote_screen::mic::mic_enabled(paths);
    crate::remote_screen::mic::set_session_muted(muted);
    // Before the lock, as in `sync_mic`.
    let lines = crate::remote_screen::mic::helper_stdin_sync_lines(paths);
    let mut guard = lock_live_session();
    let session = guard.as_mut()?;
    session.mic_enabled = setting_enabled;
    // When unmuting, publish the updated LeaseSignal BEFORE writing `mic on` to helper stdin so
    // `proxy_ws` already allows the `micOffer` frame voxl emits immediately on stdin.
    if !muted {
        session.broadcast_signals();
    }
    write_stdin_lines(session, lines);
    if muted {
        session.broadcast_signals();
    }
    trail(if muted {
        "muted phone microphone for this sharing session"
    } else {
        "unmuted phone microphone for this sharing session"
    });
    Some((crate::remote_screen::mic::session_muted(), setting_enabled))
}

/// Updates live proxy policy signals (clipboard, file transfers, sound, mic, idle timeout) on
/// every active lease.
pub(crate) fn sync_policies(paths: &GxserverPaths) {
    let mut guard = running();
    let Some(session) = guard.as_mut() else {
        return;
    };
    let next_mic = crate::remote_screen::gate::remote_screen_mic_enabled(paths);
    if next_mic != session.mic_enabled {
        // Explicitly toggling the setting on this computer clears any earlier session mute.
        crate::remote_screen::mic::reset_session_mute();
    }
    session.clipboard_setting = crate::remote_screen::gate::remote_screen_clipboard_setting(paths);
    session.shares_clipboard = crate::remote_screen::gate::remote_screen_shares_clipboard(paths);
    session.file_transfers_enabled =
        crate::remote_screen::gate::remote_screen_file_transfer_enabled(paths);
    session.sound_enabled = crate::remote_screen::gate::remote_screen_sound_enabled(paths);
    session.mic_enabled = next_mic;
    session.idle_timeout = crate::remote_screen::gate::remote_screen_idle_timeout(paths);
    session.broadcast_signals();
}

/// Polls `voxl`'s `GET /stats` once to read client count, audio listening and microphone activity.
pub(crate) async fn live_stats() -> Option<HelperLiveStats> {
    let target = active_target()?;
    let stats = request_helper(&target, axum::http::Method::GET, "/stats", None);
    let Ok(Ok((200, _, body))) = tokio::time::timeout(STATS_TIMEOUT, stats).await else {
        return None;
    };
    let stats: serde_json::Value = serde_json::from_slice(&body).ok()?;
    let clients = stats.get("clients")?.as_array()?;
    let listening = clients.iter().any(|client| {
        client
            .get("audio")
            .and_then(serde_json::Value::as_u64)
            .is_some_and(|mode| mode != 0)
    });
    let mic_obj = stats.get("mic");
    let mic_active = mic_obj
        .and_then(|m| m.get("active"))
        .and_then(serde_json::Value::as_bool)
        .or_else(|| stats.get("micActive").and_then(serde_json::Value::as_bool))
        .unwrap_or_else(|| {
            clients.iter().any(|client| {
                client
                    .get("mic")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
            })
        });
    Some(HelperLiveStats {
        listening,
        mic_active,
    })
}

/// Sends an authenticated HTTP request to the running loopback helper.
pub(crate) async fn request_helper(
    target: &HelperTarget,
    method: axum::http::Method,
    path_and_query: &str,
    json_body: Option<&serde_json::Value>,
) -> Result<(u16, Vec<(String, String)>, Vec<u8>), String> {
    use axum::body::{to_bytes, Body};
    use base64::Engine as _;
    use hyper_util::rt::TokioIo;

    let stream = tokio::net::TcpStream::connect(("127.0.0.1", target.port))
        .await
        .map_err(|e| format!("connect helper: {e}"))?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| format!("helper handshake: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!(":{}", target.password))
    );
    let body_bytes = match json_body {
        Some(v) => serde_json::to_vec(v).map_err(|e| format!("encode helper body: {e}"))?,
        None => Vec::new(),
    };
    let mut builder = axum::http::Request::builder()
        .method(method)
        .uri(path_and_query)
        .header("host", format!("127.0.0.1:{}", target.port))
        .header("authorization", auth);
    if json_body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Body::from(body_bytes))
        .map_err(|e| format!("build helper request: {e}"))?;
    let resp = sender
        .send_request(req)
        .await
        .map_err(|e| format!("helper request failed: {e}"))?;
    let status = resp.status().as_u16();
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| {
            Some((
                k.as_str().to_ascii_lowercase(),
                v.to_str().ok()?.to_string(),
            ))
        })
        .collect();
    let bytes = to_bytes(Body::new(resp.into_body()), 64 << 20)
        .await
        .map_err(|e| format!("read helper body: {e}"))?
        .to_vec();
    Ok((status, headers, bytes))
}
