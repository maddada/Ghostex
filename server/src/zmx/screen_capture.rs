#[cfg(unix)]
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    time::Duration,
};

#[cfg(unix)]
use super::ipc_frame::{
    parse_zmx_ipc_header, zmx_ipc_header, zmx_socket_directory, ZMX_IPC_HEADER_BYTES,
    ZMX_IPC_TAG_INFO,
};

#[cfg(all(not(unix), not(windows)))]
use crate::toolchain::require_bundled_zmx;

#[cfg(all(not(unix), not(windows)))]
use super::*;

/// Terminal text for one zmx session, read by name.
pub(crate) struct ZmxHistoryCapture {
    pub text: String,
    /// The capture lost its tail (the live screen), so screen-state readers
    /// must not draw conclusions from it. Unix and native Windows wmx both
    /// retain the live tail.
    pub truncated: bool,
}

/*
CDXC:AgentScreenDetection 2026-09-06 DECISION:
User: capture the actual active buffer, only the grid for alternate-screen TUIs and the grid plus bounded recent scrollback for scrolling CLIs, without changing polling or full-history APIs or restarting live sessions.
Capture asks zmx to select rows before formatting and sending them; trimming the History reply here still made the daemon serialize and transfer its entire scrollback.
An Info request follows Capture on the same connection as an ordering barrier: an Info reply without Capture means an old daemon ignored the optional tag, so only that daemon uses the existing History path.
SEE-ALSO: .dependencies/zmx/src/ipc.zig (Capture), .dependencies/zmx/src/terminal.zig (serializeTerminalRange).
*/

/// Recent physical rows in addition to the entire live grid. Codex dialogs
/// inspect 160 lines, composer detection 120 nonblank lines, notices 60 and
/// activity/options 15; 512 leaves space for blank rows and wrapped content.
pub(super) const ZMX_SCREEN_CAPTURE_SCROLLBACK_ROWS: u32 = 512;
/// `ipc.Tag.Capture` and the compatibility ordering barrier `ipc.Tag.Info`.
#[cfg(unix)]
const ZMX_IPC_TAG_CAPTURE: u8 = 22;
/// `ipc.Tag.History`.
#[cfg(unix)]
const ZMX_IPC_TAG_HISTORY: u8 = 8;
/// `@sizeOf(ipc.Capture)`: an extern `struct { format: u8, _reserved: [3]u8,
/// rows: u32 }`, so the row count sits at bytes 4..8 in host byte order. The
/// daemon rejects any other payload length.
#[cfg(unix)]
const ZMX_IPC_CAPTURE_BYTES: usize = 8;
/// `util.HistoryFormat.plain`.
#[cfg(unix)]
pub(super) const ZMX_IPC_HISTORY_FORMAT_PLAIN: u8 = 0;
/// `util.HistoryFormat.vt`.
#[cfg(unix)]
pub(super) const ZMX_IPC_HISTORY_FORMAT_VT: u8 = 1;
/// Matches the 5s poll `zmx history` uses before it gives up on the daemon.
#[cfg(unix)]
pub(super) const ZMX_SCREEN_CAPTURE_TIMEOUT: Duration = Duration::from_millis(5_000);
/// How long the check that a daemon still takes connections waits for its listen queue.
#[cfg(unix)]
const ZMX_SOCKET_CHECK_TIMEOUT: Duration = Duration::from_millis(1_000);
/// Maximum retained text on bounded and legacy captures. Oversized captures
/// retain their newest tail (the live screen) without unbounded memory growth.
const ZMX_SCREEN_CAPTURE_TAIL_BYTES: usize = 256 * 1024;

/// CDXC:ServerDaemon 2026-11-06 DECISION:
/// User: a test gxserver came up with the real server's id (S90), read the shared zmx socket folder and ended every real `S90-…` daemon as unowned, three times in one night; "gxserver must never end zmx daemons it did not start in its own folder". A separate profile (GHOSTEX_HOME) owns its socket folder only when ZMX_DIR points inside that home (`cargo xtask test-server` sets it); otherwise the folder is the default one every profile on this account shares, and nothing found there may be ended as this profile's.
///
/// True only for a separate profile whose socket folder is not inside its home. The default profile's folder is shared too (with `--isolated` variants), so this answers false for it and its cleanup proves ownership per daemon instead (CDXC:ServerDaemon 2026-11-10 on `end_unowned_zmx_session_daemons` in wire_cycle.rs).
#[cfg(unix)]
pub(crate) fn zmx_socket_directory_is_shared() -> bool {
    let Some(home) = std::env::var_os("GHOSTEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
    else {
        return ghostex_paths::uses_separate_profile();
    };
    !std::env::var_os("ZMX_DIR").is_some_and(|dir| PathBuf::from(dir).starts_with(&home))
}

/// Every server id with a live session socket in this profile's folder or in the default folder
/// all profiles share, so a new profile never takes an id whose daemons are already running.
#[cfg(unix)]
pub(crate) fn server_ids_with_live_zmx_sockets() -> std::collections::HashSet<String> {
    let temporary_directory = std::env::var("TMPDIR")
        .unwrap_or_else(|_| "/tmp".to_string())
        .trim_end_matches('/')
        .to_string();
    let uid = unsafe { libc::getuid() };
    let mut folders = vec![
        zmx_socket_directory(),
        PathBuf::from(format!("{temporary_directory}/zmx-{uid}")),
        PathBuf::from(format!("/tmp/zmx-{uid}")),
    ];
    if let Some(xdg_runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        folders.push(PathBuf::from(xdg_runtime_dir).join("zmx"));
    }
    folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let (server_id, _) = name.split_once('-')?;
            crate::ids::is_gxserver_server_id(server_id).then(|| server_id.to_string())
        })
        .collect()
}

#[cfg(unix)]
pub(crate) fn zmx_session_socket_path(session_name: &str) -> PathBuf {
    zmx_socket_directory().join(session_name)
}

/// Whether a daemon still owns this session name, decided from the socket file
/// alone. `Some(false)` means the name is free; `None` means this platform
/// cannot see the daemon's socket namespace at all, so callers must treat the
/// daemon as unobservable rather than absent.
///
/// CDXC:ZmxWireGeneration 2026-08-23: this is the liveness signal for daemons that
/// cannot answer IPC. A probe would time out on a pre-wire-break daemon and on
/// a merely busy one alike, and the second must never be terminated.
#[cfg(unix)]
pub(crate) fn zmx_session_daemon_socket_present(session_name: &str) -> Option<bool> {
    use std::os::unix::fs::FileTypeExt;

    Some(
        fs::symlink_metadata(zmx_session_socket_path(session_name))
            .map(|metadata| metadata.file_type().is_socket())
            .unwrap_or(false),
    )
}

/// Every session socket file currently present in this profile's zmx socket directory, read in
/// one `read_dir` instead of per-session `symlink_metadata` probes across thousands of stopped rows.
/// Returns `None` if the directory cannot be read for a reason other than not existing yet.
#[cfg(unix)]
pub(crate) fn zmx_present_session_sockets() -> Option<std::collections::HashSet<String>> {
    use std::os::unix::fs::FileTypeExt;

    let dir = zmx_socket_directory();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Some(std::collections::HashSet::new());
        }
        Err(_) => return None,
    };
    let mut sockets = std::collections::HashSet::new();
    for entry in entries.flatten() {
        let is_socket = entry
            .file_type()
            .ok()
            .map(|ft| ft.is_socket())
            .unwrap_or_else(|| {
                fs::symlink_metadata(entry.path())
                    .map(|metadata| metadata.file_type().is_socket())
                    .unwrap_or(false)
            });
        if is_socket {
            if let Some(name) = entry.file_name().to_str() {
                sockets.insert(name.to_string());
            }
        }
    }
    Some(sockets)
}

#[cfg(unix)]
pub(crate) fn zmx_socket_accepts_connection(session_name: &str) -> bool {
    // A full listen queue (a live daemon that stopped accepting) ends at the deadline as
    // `TimedOut`, which counts as accepting: a daemon still holds the socket.
    match super::unix_client::connect_unix_with_deadline(
        std::path::Path::new(&zmx_session_socket_path(session_name)),
        std::time::Instant::now() + ZMX_SOCKET_CHECK_TIMEOUT,
    ) {
        Ok(_) => true,
        Err(error) => !matches!(
            error.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
        ),
    }
}

#[cfg(windows)]
pub(crate) fn wmx_lock_held(session_name: &str) -> bool {
    use sha2::{Digest, Sha256};
    let key = hex::encode(Sha256::digest(session_name.as_bytes()));
    let path = std::path::Path::new(&super::session_directory()).join(format!("{key}.lock"));
    super::wmx_client::lock_held_at(&path)
}

#[cfg(windows)]
pub(crate) fn wmx_endpoint_owner_pid(session_name: &str) -> Option<u32> {
    super::wmx_client::endpoint_owner_pid(
        std::path::Path::new(&super::session_directory()),
        session_name,
    )
}

#[cfg(windows)]
pub(crate) fn prune_stale_wmx_session_files() -> usize {
    super::wmx_client::prune_stale_session_files(std::path::Path::new(&super::session_directory()))
}

#[cfg(windows)]
pub(crate) fn zmx_session_daemon_socket_present(session_name: &str) -> Option<bool> {
    Some(super::wmx_client::endpoint_owner_alive(
        std::path::Path::new(&super::session_directory()),
        session_name,
    ))
}

/// Frees a session name whose daemon was signalled rather than asked to quit.
/// zmx unlinks the socket only on its own graceful shutdown, so without this
/// the name stays unusable and the restored session cannot claim it back.
#[cfg(unix)]
pub(crate) fn remove_zmx_session_socket(session_name: &str) {
    let _ = fs::remove_file(zmx_session_socket_path(session_name));
}

/// The session's ACTIVE screen, read straight off the daemon's IPC socket. zmx
/// answers `Capture` through Ghostty's `TerminalFormatter`, which serializes
/// only the screen currently in use: the primary screen together with the tail
/// of its scrollback, or — while a full-screen TUI such as Claude Code holds
/// the alternate screen — that grid alone, since Ghostty gives the alternate
/// screen no scrollback. Primary-screen history is never mixed into an
/// alternate-screen capture. Old daemons use History with a client-side tail cap.
#[cfg(unix)]
pub(crate) fn read_zmx_session_screen_capture(zmx_name: &str) -> Result<ZmxHistoryCapture, String> {
    read_zmx_session_screen_capture_format(
        zmx_name,
        ZMX_IPC_HISTORY_FORMAT_PLAIN,
        ZMX_SCREEN_CAPTURE_SCROLLBACK_ROWS,
    )
}

#[cfg(unix)]
pub(crate) fn read_zmx_session_screen_capture_vt(
    zmx_name: &str,
) -> Result<ZmxHistoryCapture, String> {
    read_zmx_session_screen_capture_format(
        zmx_name,
        ZMX_IPC_HISTORY_FORMAT_VT,
        ZMX_SCREEN_CAPTURE_SCROLLBACK_ROWS,
    )
}

/// The live grid alone, as plain text: no scrollback rows, so the daemon
/// serializes one screenful. Cheap enough to take every second to learn
/// whether the screen changed, never enough to classify it.
#[cfg(unix)]
pub(crate) fn read_zmx_session_grid_capture(zmx_name: &str) -> Result<ZmxHistoryCapture, String> {
    read_zmx_session_screen_capture_format(zmx_name, ZMX_IPC_HISTORY_FORMAT_PLAIN, 0)
}

/// The same with its styles, which ends with the cursor's place.
#[cfg(unix)]
pub(crate) fn read_zmx_session_grid_capture_vt(
    zmx_name: &str,
) -> Result<ZmxHistoryCapture, String> {
    read_zmx_session_screen_capture_format(zmx_name, ZMX_IPC_HISTORY_FORMAT_VT, 0)
}

#[cfg(unix)]
fn read_zmx_session_screen_capture_format(
    zmx_name: &str,
    format: u8,
    scrollback_rows: u32,
) -> Result<ZmxHistoryCapture, String> {
    let mut stream = request_zmx_session_screen_capture(zmx_name, format, scrollback_rows)?;
    read_zmx_screen_capture_reply(&mut stream, format)
}

/// Connects to the session's daemon and asks it for a capture; the reply is
/// read with `read_zmx_screen_capture_reply` on the returned connection, which
/// stays open for a write that must follow the capture (guarded_send.rs).
#[cfg(unix)]
pub(super) fn request_zmx_session_screen_capture(
    zmx_name: &str,
    format: u8,
    scrollback_rows: u32,
) -> Result<std::os::unix::net::UnixStream, String> {
    let socket_path = zmx_session_socket_path(zmx_name);
    /*
    CDXC:ServerDaemon 2026-12-24 WHY:
    A plain connect has no time limit, and on Linux it waits for good once a session daemon that is alive but no longer accepts (stopped, spinning, stuck on a disk) has a full listen queue. Every capture that gave up after its five seconds left one more connection in that queue, and after it filled each later probe of that one session pinned a blocking thread for ever, until the pool was empty and gxserver answered nobody.
    */
    let mut stream = super::unix_client::connect_unix_with_deadline(
        std::path::Path::new(&socket_path),
        std::time::Instant::now() + ZMX_SCREEN_CAPTURE_TIMEOUT,
    )
    .map_err(|error| {
        if error.kind() == std::io::ErrorKind::ConnectionRefused {
            // Same hygiene as `zmx history`: a refused connect means the daemon
            // is gone and only its socket file is left behind.
            let _ = fs::remove_file(&socket_path);
        }
        format!("zmx session screen capture could not reach the session: {error}")
    })?;
    stream
        .set_read_timeout(Some(ZMX_SCREEN_CAPTURE_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(ZMX_SCREEN_CAPTURE_TIMEOUT)))
        .map_err(|error| format!("zmx session screen capture could not arm timeouts: {error}"))?;

    // Send the capture and its ordering barrier in one write.
    let mut request = [0_u8; ZMX_IPC_HEADER_BYTES * 2 + ZMX_IPC_CAPTURE_BYTES];
    request[..ZMX_IPC_HEADER_BYTES].copy_from_slice(&zmx_ipc_header(
        ZMX_IPC_TAG_CAPTURE,
        ZMX_IPC_CAPTURE_BYTES as u32,
    ));
    request[ZMX_IPC_HEADER_BYTES] = format;
    request[ZMX_IPC_HEADER_BYTES + 4..ZMX_IPC_HEADER_BYTES + 8]
        .copy_from_slice(&scrollback_rows.to_ne_bytes());
    request[ZMX_IPC_HEADER_BYTES + ZMX_IPC_CAPTURE_BYTES..]
        .copy_from_slice(&zmx_ipc_header(ZMX_IPC_TAG_INFO, 0));
    stream
        .write_all(&request)
        .map_err(|error| format!("zmx session screen capture could not be requested: {error}"))?;
    Ok(stream)
}

/// Drains one capture reply, retaining only the last
/// `ZMX_SCREEN_CAPTURE_TAIL_BYTES` of payload so a huge scrollback costs
/// bounded memory here regardless of what the daemon serialized.
#[cfg(unix)]
pub(super) fn read_zmx_screen_capture_reply(
    stream: &mut std::os::unix::net::UnixStream,
    format: u8,
) -> Result<ZmxHistoryCapture, String> {
    let mut header = [0_u8; ZMX_IPC_HEADER_BYTES];
    let mut chunk = vec![0_u8; 64 * 1024];
    let mut expected_tag = ZMX_IPC_TAG_CAPTURE;
    loop {
        stream.read_exact(&mut header).map_err(|error| {
            format!("zmx session screen capture reply header was unreadable: {error}")
        })?;
        let (tag, payload_len) = parse_zmx_ipc_header(&header).map_err(|error| {
            format!("zmx session screen capture reply header was invalid: {error}")
        })?;

        let mut remaining = payload_len;
        let mut tail: Vec<u8> = Vec::new();
        let keep = tag == expected_tag;
        while remaining > 0 {
            let want = remaining.min(chunk.len());
            let read = stream.read(&mut chunk[..want]).map_err(|error| {
                format!("zmx session screen capture reply body was unreadable: {error}")
            })?;
            if read == 0 {
                return Err(
                    "zmx session screen capture reply ended before the payload did".to_string(),
                );
            }
            remaining -= read;
            if keep {
                tail.extend_from_slice(&chunk[..read]);
                if tail.len() > ZMX_SCREEN_CAPTURE_TAIL_BYTES {
                    let drop_to = tail.len() - ZMX_SCREEN_CAPTURE_TAIL_BYTES;
                    tail.drain(..drop_to);
                }
            }
        }
        if keep {
            return Ok(ZmxHistoryCapture {
                text: zmx_screen_capture_tail_text(tail, payload_len),
                truncated: false,
            });
        }
        if tag == ZMX_IPC_TAG_INFO && expected_tag == ZMX_IPC_TAG_CAPTURE {
            let mut request = [0_u8; ZMX_IPC_HEADER_BYTES + 1];
            request[..ZMX_IPC_HEADER_BYTES]
                .copy_from_slice(&zmx_ipc_header(ZMX_IPC_TAG_HISTORY, 1));
            request[ZMX_IPC_HEADER_BYTES] = format;
            stream.write_all(&request).map_err(|error| {
                format!("zmx legacy screen capture could not be requested: {error}")
            })?;
            expected_tag = ZMX_IPC_TAG_HISTORY;
        }
        // Any other tag on this connection is a message we did not ask for
        // (or one a newer daemon volunteers); skip it and keep reading.
    }
}

/// Decodes a retained tail into text, starting at the first clean line
/// boundary so a reader never sees half of a dropped line.
fn zmx_screen_capture_tail_text(tail: Vec<u8>, payload_len: usize) -> String {
    let clipped = tail.len() < payload_len;
    let mut text = String::from_utf8_lossy(&tail).into_owned();
    if clipped {
        if let Some(first_newline) = text.find('\n') {
            text.drain(..=first_newline);
        }
    }
    text
}

#[cfg(not(unix))]
pub(crate) fn read_zmx_session_screen_capture(zmx_name: &str) -> Result<ZmxHistoryCapture, String> {
    read_zmx_session_screen_capture_format(zmx_name, false, ZMX_SCREEN_CAPTURE_SCROLLBACK_ROWS)
}

#[cfg(not(unix))]
pub(crate) fn read_zmx_session_screen_capture_vt(
    zmx_name: &str,
) -> Result<ZmxHistoryCapture, String> {
    read_zmx_session_screen_capture_format(zmx_name, true, ZMX_SCREEN_CAPTURE_SCROLLBACK_ROWS)
}

/// The live grid alone, as plain text, for learning whether the screen changed.
#[cfg(not(unix))]
pub(crate) fn read_zmx_session_grid_capture(zmx_name: &str) -> Result<ZmxHistoryCapture, String> {
    read_zmx_session_screen_capture_format(zmx_name, false, 0)
}

/// CDXC:AgentScreenDetection 2026-09-22 SEE-ALSO:
/// Every reader of this text strips all CSI sequences, so the provider must answer with physical rows: one line per grid row, real spaces, and SGR the only escapes. A serializer that replays the grid with cursor motion instead (`ESC[6;1H`, `ESC[3C`) merges rows and deletes spaces, which erases the `rule / marker / rule` composer sandwich and makes every chat send fail its verified clear with the input box on screen.
/// CDXC:AgentScreenDetection 2026-11-24 WHY:
/// Styled (`--vt`) Windows captures routed through `wmx_client::answer` truncated from the head at
/// 256 KiB and returned `truncated: true`, discarding the live screen at the bottom during long
/// ANSI-colored turns and causing screen-state readers (composer readiness, paste verification,
/// notice detection) to bail out. Read raw bytes from `wmx_client::read_screen_capture` and retain
/// the newest 256 KiB tail at a clean newline, matching Unix.
/// SEE-ALSO: .dependencies/wmx/src/history.rs (`styled_row`, `plain_rows`), .dependencies/zmx/src/terminal.zig (`serializeTerminalRange`), server/src/session_chat_options/screen_text.rs (`strip_ansi_sgr`).
#[cfg(windows)]
fn read_zmx_session_screen_capture_format(
    zmx_name: &str,
    vt: bool,
    scrollback_rows: u32,
) -> Result<ZmxHistoryCapture, String> {
    let mut bytes = super::wmx_client::read_screen_capture(
        &super::scripts_windows::session_directory(),
        zmx_name,
        vt,
        scrollback_rows,
    )?;
    let payload_len = bytes.len();
    if payload_len > ZMX_SCREEN_CAPTURE_TAIL_BYTES {
        let drop_to = payload_len - ZMX_SCREEN_CAPTURE_TAIL_BYTES;
        bytes.drain(..drop_to);
    }
    Ok(ZmxHistoryCapture {
        text: zmx_screen_capture_tail_text(bytes, payload_len),
        truncated: false,
    })
}

#[cfg(all(not(unix), not(windows)))]
fn read_zmx_session_screen_capture_format(
    zmx_name: &str,
    vt: bool,
    scrollback_rows: u32,
) -> Result<ZmxHistoryCapture, String> {
    let zmx = require_bundled_zmx()?;
    let result = run_zmx_interaction_command(
        build_zmx_screen_capture_command(zmx_name, &zmx.executable_path, scrollback_rows, vt),
        ZmxCommandOptions {
            allow_stdout_truncation: true,
            stdout_limit_bytes: Some(GXSERVER_ZMX_HISTORY_STDOUT_LIMIT_BYTES),
            ..ZmxCommandOptions::default()
        },
    )
    .map_err(|error| match error {
        ZmxEndpointError::DependencyUnavailable(message) => message,
        ZmxEndpointError::Domain(error) => error.message,
    })?;
    Ok(ZmxHistoryCapture {
        truncated: result.stdout_truncated,
        text: result.stdout,
    })
}

/*
CDXC:SessionChatTerminalActivity 2026-09-04 WHY:
Whether anyone is looking at this session's terminal right now. Every viewer
(the desktop terminal pane, the web and mobile terminals) is a zmx client that
announces its visible, chat, or parked state through ZMX_VISIBLE / ZMX_CHAT /
ZMX_HIDDEN sequences, and `zmx grid` reports that state per client, so "no visible client"
is the daemon's own answer, not a guess from the chat view's state. `None`
when the daemon could not be asked.
*/
pub(crate) fn zmx_session_has_visible_client(zmx_name: &str) -> Option<bool> {
    zmx_grid_has_visible_client(&read_zmx_grid(zmx_name)?)
}

pub(crate) fn zmx_session_has_only_chat_viewers(zmx_name: &str) -> Option<bool> {
    let (visible, chat) = zmx_grid_visibility(&read_zmx_grid(zmx_name)?)?;
    Some(chat && !visible)
}

pub(crate) fn read_zmx_grid(zmx_name: &str) -> Option<String> {
    #[cfg(unix)]
    {
        match super::unix_client::read_grid_info(zmx_name) {
            super::unix_client::GridProbeOutcome::Ok(grid) => return Some(grid),
            super::unix_client::GridProbeOutcome::Unavailable => return None,
            super::unix_client::GridProbeOutcome::ProtocolMismatch => {
                // Already logged once in `unix_client`; fall back to `zmx grid`.
            }
        }
    }
    let zmx = crate::toolchain::require_bundled_zmx().ok()?;
    let result = crate::zmx::run_zmx_interaction_command(
        crate::zmx::build_zmx_grid_command(zmx_name, &zmx.executable_path),
        crate::zmx::ZmxCommandOptions::default(),
    )
    .ok()?;
    if result.exit_code != 0 {
        return None;
    }
    Some(result.stdout)
}

/// Reads zmx's current per-client visibility contract.
pub(crate) fn zmx_grid_has_visible_client(grid_json: &str) -> Option<bool> {
    zmx_grid_visibility(grid_json).map(|(visible, _)| visible)
}

/// CDXC:Zmx 2026-09-06 WHY:
/// GridInfo reports `state`, not the retired `hidden` boolean. Treating a missing `hidden` as invisible allowed chat to dismiss terminal UI that another client was using. Unknown client states must prevent automatic dismissal.
/// SEE-ALSO: .dependencies/zmx/src/loop.zig handleGridInfo.
fn zmx_grid_visibility(grid_json: &str) -> Option<(bool, bool)> {
    let grid: serde_json::Value = serde_json::from_str(grid_json.trim()).ok()?;
    let clients = grid.get("clients")?.as_array()?;
    let mut visible = false;
    let mut chat = false;
    for client in clients {
        match client.get("state")?.as_str()? {
            "visible" => visible = true,
            "chat" => chat = true,
            "parked" => {}
            _ => return None,
        }
    }
    Some((visible, chat))
}
