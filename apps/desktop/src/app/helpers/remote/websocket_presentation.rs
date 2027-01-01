// C1 wave-1 deferred split: apps/desktop/src/app/helpers/remote.rs (~8.2k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds the remote gxserver presentation
// WebSocket client: handshake, frame read/write, and stream/event payload
// handling. See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures::channel::mpsc;

use crate::app::helpers::board_gxserver::typed_operations::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::remote::ide_open::*;
use crate::app::helpers::remote::link_log::*;
use crate::app::helpers::remote::tunnel_liveness::*;
use crate::app::model::runtime_state::*;
use crate::prelude::*;

/// What a remote request says when the other computer's gxserver answered that its database was busy.
///
/// CDXC:RemoteMachines 2026-11-29 WHY: gxserver there was running and reachable but its database stayed locked under many working agents, yet opening a session said "didn't let Ghostex open it. Check that Ghostex is running and up to date there", blaming the user's setup. Only a busy answer gets this (gxserver's plain "Ghostex was busy…" sentence, or the raw "database is locked" an older gxserver sends), the same rule as the phone's `classifyFailure` (apps/mobile/app/src/inventory/client.ts); any other server error keeps the generic failure. Callers that only check the "Remote gxserver request failed" prefix keep working.
pub(crate) const GPUI_REMOTE_GXSERVER_BUSY: &str =
    "Remote gxserver request failed: the remote computer was busy.";

/// Whether a failed answer's body says gxserver's database was busy.
fn gpui_remote_gxserver_answer_is_busy(body: &str) -> bool {
    let body = body.to_ascii_lowercase();
    body.contains("ghostex was busy and couldn't finish that")
        || body.contains("database is locked")
        || body.contains("database table is locked")
        || body.contains("database is busy")
}

pub(crate) fn gpui_remote_gxserver_rpc_result(
    target: &GpuiRemoteGxserverRequestTarget,
    path: &str,
    params: &serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    let (status_code, body) =
        gpui_remote_gxserver_post_typed_operation(target, path, params, timeout)?;
    if !(200..300).contains(&status_code) && gpui_remote_gxserver_answer_is_busy(&body) {
        return Err(GPUI_REMOTE_GXSERVER_BUSY.to_string());
    }
    if !(200..300).contains(&status_code) {
        return Err("Remote gxserver request failed.".to_string());
    }
    parse_gpui_gxserver_rpc_result(&body)
}

/*
CDXC:AddProject 2026-07-30:
The add-project dialog is the one gxserver surface that shows the daemon's own
rejection text ("Workspace root is not a directory: …", "Destination path
already exists and is not empty.", a `gh` lookup failure). Generic errors made
the old remote add-project flow unusable: the user could not tell a bad path
from a dead tunnel. Only the daemon's structured `message` is forwarded, and
only for a rejected request — transport failures stay as fixed local copy so no
tunnel host, port, token, or raw response body can reach the renderer.
*/
pub(crate) fn gpui_remote_gxserver_presentation_stream_loop(
    target: GpuiRemoteGxserverRequestTarget,
    cancel: Arc<AtomicBool>,
    tx: mpsc::UnboundedSender<GpuiRemoteGxserverPresentationStreamMessage>,
) {
    /*
    CDXC:RemoteMachines 2026-11-10 WHY:
    A user reported "a lot of reconnects" between app and remote. This stream is only a sign of life (its frames are dropped; the store's own client reads the machine's rows), yet a connection was allowed four stream ends for its whole life: the fourth ordinary end, hours apart (the far gxserver restarting for an update, a closed socket), reported the tunnel failed and tore down a link that worked. Now only ends in a row count, a stream that ran for a while starts the count over, and when the count is reached the tunnel is asked directly: one that answers a health check is kept and the stream simply tries again later.

    CDXC:RemoteMachines 2026-12-30 WHY:
    Two thirds of the links that ended on the user's computer in a week (205 of 306) ended here, and three quarters of those computers were connected again at the first try. A gxserver that restarts takes a few seconds, the four tries are over in two, and then a health check that is refused threw away an SSH connection that worked, for a wait of 2 s and a connect of 5 to 7 s. A tunnel whose gxserver is away now waits for it, and goes on the moment it is back. One that stays away is started by a sign-in beside the tunnel, as the connect would have done.
    */
    let mut ends_in_a_row = 0;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        let started = Instant::now();
        let ended = gpui_remote_gxserver_presentation_stream_once(&target, cancel.as_ref(), &tx);
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        if started.elapsed() >= GPUI_REMOTE_GXSERVER_PRESENTATION_STREAM_HEALTHY_AFTER {
            ends_in_a_row = 0;
        }
        ends_in_a_row += 1;
        let mut delay = GPUI_REMOTE_GXSERVER_PRESENTATION_STREAM_RECONNECT_DELAY;
        match gpui_wait_for_remote_gxserver_to_return(target.local_port, cancel.as_ref(), &tx) {
            GpuiRemoteGxserverReturn::Cancelled => return,
            GpuiRemoteGxserverReturn::StaysAway => break,
            GpuiRemoteGxserverReturn::After(away) => {
                gpui_log_remote_link_event(
                    "linkBack",
                    serde_json::json!({
                        "machineId": target.machine_id,
                        "awayMs": away.as_millis() as u64,
                    }),
                );
                ends_in_a_row = 0;
                delay = Duration::ZERO;
            }
            GpuiRemoteGxserverReturn::NeverLeft => {}
        }
        if ends_in_a_row >= GPUI_REMOTE_GXSERVER_PRESENTATION_STREAM_ATTEMPTS {
            let probe = gpui_remote_health_probe(
                target.local_port,
                target.token.as_str(),
                GPUI_REMOTE_GXSERVER_HEALTH_TIMEOUT,
            );
            if !matches!(probe, GpuiRemoteHealthProbe::Healthy(_)) {
                break;
            }
            gpui_log_remote_link_event(
                "liveStreamKeepsEnding",
                serde_json::json!({
                    "level": "warning",
                    "reason": ended.err().unwrap_or_default(),
                    "tunnel": "answers",
                }),
            );
            ends_in_a_row = 0;
            delay = GPUI_REMOTE_GXSERVER_PRESENTATION_STREAM_RETRY_WHEN_HEALTHY;
        }
        let deadline = Instant::now() + delay;
        while Instant::now() < deadline {
            if cancel.load(Ordering::SeqCst) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    if !cancel.load(Ordering::SeqCst) {
        let _ = tx.unbounded_send(GpuiRemoteGxserverPresentationStreamMessage::Failed);
    }
}

/// What a tunnel whose stream ended says about the gxserver behind it.
enum GpuiRemoteGxserverReturn {
    NeverLeft,
    /// It was away and answers again; how long that took to see.
    After(Duration),
    StaysAway,
    Cancelled,
}

/// Waits for the gxserver behind the tunnel to answer the open health question.
fn gpui_wait_for_remote_gxserver_to_return(
    local_port: u16,
    cancel: &AtomicBool,
    tx: &mpsc::UnboundedSender<GpuiRemoteGxserverPresentationStreamMessage>,
) -> GpuiRemoteGxserverReturn {
    let started = Instant::now();
    let mut pause = GPUI_REMOTE_GXSERVER_RETURN_FIRST_PAUSE;
    let mut was_away = false;
    let mut said_so = false;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return GpuiRemoteGxserverReturn::Cancelled;
        }
        if ghostex_paths::port_conflict::open_health(
            local_port,
            GPUI_REMOTE_GXSERVER_HEALTH_TIMEOUT,
        )
        .is_some()
        {
            return if was_away {
                GpuiRemoteGxserverReturn::After(started.elapsed())
            } else {
                GpuiRemoteGxserverReturn::NeverLeft
            };
        }
        was_away = true;
        if !said_so && started.elapsed() >= GPUI_REMOTE_GXSERVER_RETURN_SAID_AFTER {
            said_so = true;
            let _ = tx.unbounded_send(GpuiRemoteGxserverPresentationStreamMessage::ServerStaysAway);
        }
        if started.elapsed() >= GPUI_REMOTE_GXSERVER_RETURN_PATIENCE {
            return GpuiRemoteGxserverReturn::StaysAway;
        }
        thread::sleep(pause);
        pause = (pause * 2).min(GPUI_REMOTE_GXSERVER_RETURN_LONGEST_PAUSE);
    }
}

pub(crate) fn gpui_remote_gxserver_presentation_stream_once(
    target: &GpuiRemoteGxserverRequestTarget,
    cancel: &AtomicBool,
    tx: &mpsc::UnboundedSender<GpuiRemoteGxserverPresentationStreamMessage>,
) -> Result<(), String> {
    /*
    CDXC:RemoteMachines 2026-12-26 WHY:
    This stream is only a sign of life: the rows come over the store's own socket (`gx_store/remote_clients.rs`). It used to subscribe to the presentation anyway and drop it, so every connect sent the whole list twice, and a list over this reader's 4 MiB bound ended the stream every half minute for as long as the app ran (over 3,600 times in nine days on one computer). It now asks for the quiet notification stream and no list. A gxserver from before that stream ignores the choice and sends its small live events, which are dropped as before.
    */
    let mut stream = gpui_remote_gxserver_open_presentation_websocket(
        target,
        cancel,
        Some(ghostex_gx_core::protocol::GXSERVER_EVENTS_STREAM_NOTIFICATIONS),
    )?;
    stream
        .set_read_timeout(Some(GPUI_REMOTE_GXSERVER_PRESENTATION_STREAM_READ_TIMEOUT))
        .map_err(|_| "Could not configure remote gxserver event read timeout.".to_string())?;
    let mut liveness = GpuiRemoteGxserverPresentationLiveness::with_pulse(tx.clone());
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        let Some(frame) = gpui_websocket_read_frame(&mut stream, target, &mut liveness, cancel)?
        else {
            return Ok(());
        };
        match frame {
            GpuiWebSocketFrame::Ping(payload) => {
                gpui_websocket_write_control_frame(&mut stream, 0xA, &payload)?;
            }
            GpuiWebSocketFrame::Close => {
                return Err("Remote gxserver event stream closed.".to_string());
            }
            GpuiWebSocketFrame::Text(_) | GpuiWebSocketFrame::Pong | GpuiWebSocketFrame::Other => {}
        }
    }
}

/// `stream` narrows what the socket carries; `None` is the whole hub.
pub(crate) fn gpui_remote_gxserver_open_presentation_websocket(
    target: &GpuiRemoteGxserverRequestTarget,
    cancel: &AtomicBool,
    stream: Option<&str>,
) -> Result<TcpStream, String> {
    let narrowed = stream.map_or_else(String::new, |stream| format!("&stream={stream}"));
    let address = format!("127.0.0.1:{}", target.local_port);
    // The token goes only to a listener of this account (ghostex_paths::loopback_owner).
    ghostex_paths::loopback_owner::check_host_port("127.0.0.1", target.local_port)
        .map_err(|error| error.to_string())?;
    let mut stream = ghostex_paths::loopback_connect::connect(&address)
        .map_err(|_| "Remote gxserver event stream is not reachable.".to_string())?;
    stream
        .set_read_timeout(Some(GPUI_REMOTE_GXSERVER_PRESENTATION_STREAM_READ_TIMEOUT))
        .map_err(|_| "Could not configure remote gxserver event read timeout.".to_string())?;
    stream
        .set_write_timeout(Some(
            GPUI_REMOTE_GXSERVER_PRESENTATION_STREAM_HANDSHAKE_TIMEOUT,
        ))
        .map_err(|_| "Could not configure remote gxserver event write timeout.".to_string())?;
    let request = format!(
        "GET /api/events?protocolVersion={GPUI_GXSERVER_PROTOCOL_VERSION}&authToken={}{narrowed} HTTP/1.1\r\nHost: {address}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        target.token.as_str(),
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|_| "Could not send remote gxserver event handshake.".to_string())?;
    let headers = gpui_read_websocket_handshake_headers(&mut stream, cancel)?;
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|status| status.parse::<u16>().ok())
        .ok_or_else(|| "Remote gxserver returned an invalid event stream status.".to_string())?;
    if status != 101 {
        return Err("Remote gxserver did not accept the event stream.".to_string());
    }
    Ok(stream)
}

pub(crate) fn gpui_read_websocket_handshake_headers(
    stream: &mut TcpStream,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let deadline = Instant::now() + GPUI_REMOTE_GXSERVER_PRESENTATION_STREAM_HANDSHAKE_TIMEOUT;
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    while Instant::now() < deadline {
        if cancel.load(Ordering::SeqCst) {
            return Err("Remote gxserver event stream was cancelled.".to_string());
        }
        match stream.read(&mut byte) {
            Ok(0) => return Err("Remote gxserver closed the event handshake.".to_string()),
            Ok(_) => {
                bytes.push(byte[0]);
                if bytes.ends_with(b"\r\n\r\n") {
                    return String::from_utf8(bytes)
                        .map_err(|_| "Remote gxserver event handshake was invalid.".to_string());
                }
                if bytes.len() > 16 * 1024 {
                    return Err("Remote gxserver event handshake was too large.".to_string());
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => return Err("Could not read remote gxserver event handshake.".to_string()),
        }
    }
    Err("Remote gxserver event handshake timed out.".to_string())
}

pub(crate) enum GpuiWebSocketFrame {
    Close,
    Other,
    Ping(Vec<u8>),
    Pong,
    Text(String),
}

/// A tunnel that is also asked for a sign of life in between, which decides nothing: a silent one
/// only gets another beside it (remote_conn/beside.rs).
struct Pulse {
    next: Instant,
    silent: bool,
    tx: mpsc::UnboundedSender<GpuiRemoteGxserverPresentationStreamMessage>,
}

pub(crate) struct GpuiRemoteGxserverPresentationLiveness {
    pub(crate) next_health_check: Instant,
    /// The same rule the watchdog applies (tunnel_liveness.rs): a quiet stream on a slow link is
    /// not a dead one, so one missed probe no longer ends it (GitHub #361).
    tunnel: GpuiRemoteTunnelLiveness,
    pulse: Option<Pulse>,
}

impl GpuiRemoteGxserverPresentationLiveness {
    pub(crate) fn new() -> Self {
        Self {
            next_health_check: Instant::now() + GPUI_REMOTE_GXSERVER_PRESENTATION_HEALTH_INTERVAL,
            tunnel: GpuiRemoteTunnelLiveness::default(),
            pulse: None,
        }
    }

    fn with_pulse(tx: mpsc::UnboundedSender<GpuiRemoteGxserverPresentationStreamMessage>) -> Self {
        Self {
            pulse: Some(Pulse {
                next: Instant::now() + GPUI_REMOTE_GXSERVER_PULSE_INTERVAL,
                // The stream before this one may have ended on a silence, so the first answer
                // is told.
                silent: true,
                tx,
            }),
            ..Self::new()
        }
    }

    fn feel_pulse(&mut self, local_port: u16) {
        let Some(pulse) = self
            .pulse
            .as_mut()
            .filter(|pulse| Instant::now() >= pulse.next)
        else {
            return;
        };
        // A big read can hold the link longer than the pulse waits, and is a sign of life itself.
        let answers =
            gpui_remote_tunnel_answered_within(local_port, GPUI_REMOTE_GXSERVER_PULSE_INTERVAL)
                || ghostex_paths::port_conflict::open_health(
                    local_port,
                    GPUI_REMOTE_GXSERVER_PULSE_TIMEOUT,
                )
                .is_some();
        // A silent one is asked again at once, so that one that only paused is known to be back
        // before another is opened.
        pulse.next = Instant::now()
            + if answers {
                GPUI_REMOTE_GXSERVER_PULSE_INTERVAL
            } else {
                Duration::ZERO
            };
        let message = if answers {
            GpuiRemoteGxserverPresentationStreamMessage::Answers
        } else {
            GpuiRemoteGxserverPresentationStreamMessage::Silent
        };
        if !answers || pulse.silent {
            let _ = pulse.tx.unbounded_send(message);
        }
        pulse.silent = !answers;
    }

    pub(crate) fn confirm_after_read_timeout(
        &mut self,
        target: &GpuiRemoteGxserverRequestTarget,
    ) -> Result<(), String> {
        self.feel_pulse(target.local_port);
        if Instant::now() < self.next_health_check {
            return Ok(());
        }
        let probe = gpui_remote_health_probe(
            target.local_port,
            target.token.as_str(),
            GPUI_REMOTE_GXSERVER_HEALTH_TIMEOUT,
        );
        let answered_meanwhile = gpui_remote_tunnel_answered_within(
            target.local_port,
            GPUI_REMOTE_GXSERVER_PRESENTATION_HEALTH_INTERVAL + GPUI_REMOTE_GXSERVER_HEALTH_TIMEOUT,
        );
        self.next_health_check = Instant::now() + GPUI_REMOTE_GXSERVER_PRESENTATION_HEALTH_INTERVAL;
        match self.tunnel.record(&probe, answered_meanwhile) {
            GpuiRemoteTunnelVerdict::Dropped => {
                Err("Remote gxserver event stream failed its liveness check.".to_string())
            }
            GpuiRemoteTunnelVerdict::Live | GpuiRemoteTunnelVerdict::Slow => Ok(()),
        }
    }
}

pub(crate) fn gpui_websocket_read_frame(
    stream: &mut TcpStream,
    target: &GpuiRemoteGxserverRequestTarget,
    liveness: &mut GpuiRemoteGxserverPresentationLiveness,
    cancel: &AtomicBool,
) -> Result<Option<GpuiWebSocketFrame>, String> {
    let mut header = [0u8; 2];
    if !gpui_websocket_read_exact(stream, &mut header, target, liveness, cancel)? {
        return Ok(None);
    }
    let fin = header[0] & 0x80 != 0;
    let opcode = header[0] & 0x0F;
    if !fin {
        return Err("Remote gxserver sent a fragmented event frame.".to_string());
    }
    let masked = header[1] & 0x80 != 0;
    let mut payload_len = u64::from(header[1] & 0x7F);
    if payload_len == 126 {
        let mut extended = [0u8; 2];
        if !gpui_websocket_read_exact(stream, &mut extended, target, liveness, cancel)? {
            return Ok(None);
        }
        payload_len = u64::from(u16::from_be_bytes(extended));
    } else if payload_len == 127 {
        let mut extended = [0u8; 8];
        if !gpui_websocket_read_exact(stream, &mut extended, target, liveness, cancel)? {
            return Ok(None);
        }
        payload_len = u64::from_be_bytes(extended);
    }
    if payload_len as usize > GPUI_REMOTE_GXSERVER_PRESENTATION_STREAM_FRAME_MAX_BYTES {
        return Err("Remote gxserver event frame was too large.".to_string());
    }
    let mut mask = [0u8; 4];
    if masked && !gpui_websocket_read_exact(stream, &mut mask, target, liveness, cancel)? {
        return Ok(None);
    }
    let mut payload = vec![0u8; payload_len as usize];
    if !payload.is_empty()
        && !gpui_websocket_read_exact(stream, &mut payload, target, liveness, cancel)?
    {
        return Ok(None);
    }
    if masked {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % mask.len()];
        }
    }
    match opcode {
        0x1 => String::from_utf8(payload)
            .map(GpuiWebSocketFrame::Text)
            .map(Some)
            .map_err(|_| "Remote gxserver event frame was not UTF-8.".to_string()),
        0x8 => Ok(Some(GpuiWebSocketFrame::Close)),
        0x9 => Ok(Some(GpuiWebSocketFrame::Ping(payload))),
        0xA => Ok(Some(GpuiWebSocketFrame::Pong)),
        _ => Ok(Some(GpuiWebSocketFrame::Other)),
    }
}

pub(crate) fn gpui_websocket_read_exact(
    stream: &mut TcpStream,
    buffer: &mut [u8],
    target: &GpuiRemoteGxserverRequestTarget,
    liveness: &mut GpuiRemoteGxserverPresentationLiveness,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    let mut offset = 0;
    while offset < buffer.len() {
        if cancel.load(Ordering::SeqCst) {
            return Ok(false);
        }
        match stream.read(&mut buffer[offset..]) {
            Ok(0) => return Err("Remote gxserver closed the event stream.".to_string()),
            Ok(read_count) => {
                offset += read_count;
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                liveness.confirm_after_read_timeout(target)?;
                continue;
            }
            Err(_) => return Err("Could not read remote gxserver event stream.".to_string()),
        }
    }
    Ok(true)
}

pub(crate) fn gpui_websocket_write_control_frame(
    stream: &mut TcpStream,
    opcode: u8,
    payload: &[u8],
) -> Result<(), String> {
    if payload.len() > 125 {
        return Err("Remote gxserver control frame was too large.".to_string());
    }
    gpui_websocket_write_frame(stream, opcode, payload)
}

pub(crate) fn gpui_websocket_write_frame(
    stream: &mut TcpStream,
    opcode: u8,
    payload: &[u8],
) -> Result<(), String> {
    let mask = gpui_websocket_mask();
    let mut frame = Vec::with_capacity(payload.len() + 14);
    frame.push(0x80 | (opcode & 0x0F));
    if payload.len() <= 125 {
        frame.push(0x80 | payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (index, byte) in payload.iter().enumerate() {
        frame.push(*byte ^ mask[index % mask.len()]);
    }
    stream
        .write_all(&frame)
        .map_err(|_| "Could not write remote gxserver event frame.".to_string())
}

pub(crate) fn gpui_websocket_mask() -> [u8; 4] {
    (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u32)
        .wrapping_add(std::process::id())
        .to_be_bytes()
}
