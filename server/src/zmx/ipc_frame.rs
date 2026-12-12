//! The frame header of zmx's private IPC, for the few requests gxserver writes
//! to a session socket itself instead of running the `zmx` CLI.

use std::{
    fs,
    io::{self, Read as _, Write as _},
    os::unix::{fs::FileTypeExt as _, net::UnixStream},
    path::{Path, PathBuf},
    time::Duration,
};

/// `@sizeOf(ipc.Header)`.
pub(crate) const ZMX_IPC_HEADER_BYTES: usize = 8;
/// `ipc.PROTOCOL_VERSION`.
const ZMX_IPC_PROTOCOL_VERSION: u8 = 1;
/// `ipc.MAX_PAYLOAD_LEN`.
pub(crate) const ZMX_IPC_MAX_PAYLOAD_LEN: usize = 64 * 1024 * 1024;
/// `ipc.Tag.Info`.
pub(crate) const ZMX_IPC_TAG_INFO: u8 = 6;
/// `ipc.Tag.TitleSubscribe`.
pub(crate) const ZMX_IPC_TAG_TITLE_SUBSCRIBE: u8 = 201;
/// `ipc.Tag.TitleObserved`.
pub(crate) const ZMX_IPC_TAG_TITLE_OBSERVED: u8 = 202;
/// `ipc.Tag.ProgramStatusSubscribe`.
pub(crate) const ZMX_IPC_TAG_PROGRAM_STATUS_SUBSCRIBE: u8 = 211;
/// `ipc.Tag.ProgramStatus`.
pub(crate) const ZMX_IPC_TAG_PROGRAM_STATUS: u8 = 212;
/// Minimum payload bytes of frozen `ipc.Info` needed to read `pid: i32` at bytes `8..12`
/// (`.dependencies/zmx/src/ipc.zig`).
const ZMX_IPC_INFO_PID_END: usize = 12;
/// Matches `zmx`'s probe timeout (`ipc.probeSession`).
pub(crate) const ZMX_IPC_PROBE_TIMEOUT: Duration = Duration::from_millis(1_000);

/// Directory the zmx daemon binds its session sockets in, resolved exactly as
/// `Cfg.socketDir` does in `.dependencies/zmx/src/main.zig`. Both ends agree: gxserver exports
/// this same environment into every daemon it launches, and the macOS launchd
/// supervisor already watches the resulting path as its liveness signal.
pub(crate) fn zmx_socket_directory() -> PathBuf {
    if let Some(zmx_dir) = std::env::var_os("ZMX_DIR") {
        return PathBuf::from(zmx_dir);
    }
    if let Some(xdg_runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(xdg_runtime_dir).join("zmx");
    }
    let temporary_directory = std::env::var("TMPDIR")
        .unwrap_or_else(|_| "/tmp".to_string())
        .trim_end_matches('/')
        .to_string();
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("{temporary_directory}/zmx-{uid}"))
}

/// The header for a message with `tag` and a payload of `payload_len` bytes.
///
/// CDXC:ZmxWireGeneration 2026-10-24 WHY:
/// zmx wire generation 3 adopted upstream's frozen header, an 8-byte `extern struct { tag: u8, protocol_version: u8, _reserved: u16, len: u32 }` in host byte order. A daemon discards every frame whose protocol_version differs, so a frame in the old layout (length at bytes 1..5) is ignored without an error: the chat claim would silently stop holding the grid.
/// SEE-ALSO: .dependencies/zmx/src/ipc.zig (Header, PROTOCOL_VERSION, WIRE_GENERATION), server/src/zmx/screen_capture.rs, server/src/session_chat_grid_claim.rs.
pub(crate) fn zmx_ipc_header(tag: u8, payload_len: u32) -> [u8; ZMX_IPC_HEADER_BYTES] {
    let mut header = [0_u8; ZMX_IPC_HEADER_BYTES];
    header[0] = tag;
    header[1] = ZMX_IPC_PROTOCOL_VERSION;
    header[4..8].copy_from_slice(&payload_len.to_ne_bytes());
    header
}

/// The tag and payload length of a header read off a session socket.
pub(crate) fn parse_zmx_ipc_header(header: &[u8; ZMX_IPC_HEADER_BYTES]) -> (u8, usize) {
    let payload_len = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
    (header[0], payload_len as usize)
}

/// Probes one zmx session socket with `ipc.Tag.Info` and returns its root PTY child PID
/// (bytes `8..12` of the frozen `ipc.Info` struct in `.dependencies/zmx/src/ipc.zig`).
pub(crate) fn probe_zmx_socket_info_pid(socket_path: &Path, timeout: Duration) -> io::Result<i64> {
    let mut stream = UnixStream::connect(socket_path)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let req = zmx_ipc_header(ZMX_IPC_TAG_INFO, 0);
    stream.write_all(&req)?;

    let mut header = [0_u8; ZMX_IPC_HEADER_BYTES];
    let mut payload = Vec::new();
    for _ in 0..8 {
        stream.read_exact(&mut header)?;
        let (tag, payload_len) = parse_zmx_ipc_header(&header);
        if payload_len > ZMX_IPC_MAX_PAYLOAD_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "zmx ipc frame exceeds max payload length",
            ));
        }
        payload.resize(payload_len, 0);
        if payload_len > 0 {
            stream.read_exact(&mut payload)?;
        }
        if tag == ZMX_IPC_TAG_INFO {
            if payload.len() < ZMX_IPC_INFO_PID_END {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "zmx ipc Info payload truncated",
                ));
            }
            let pid = i32::from_ne_bytes([payload[8], payload[9], payload[10], payload[11]]);
            return Ok(i64::from(pid));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "zmx daemon did not answer Info probe",
    ))
}

/// Lists every responsive zmx session in `zmx_socket_directory()` and its root PID by probing
/// each socket directly over Unix IPC instead of spawning `/bin/zsh -f -c "zmx list"`.
pub(crate) fn list_zmx_sessions_unix() -> io::Result<Vec<(String, i64)>> {
    let dir = zmx_socket_directory();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut sessions = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_socket = fs::symlink_metadata(&path)
            .map(|meta| meta.file_type().is_socket())
            .unwrap_or(false);
        if !is_socket {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() || name.starts_with('.') {
            continue;
        }
        if let Ok(pid) = probe_zmx_socket_info_pid(&path, ZMX_IPC_PROBE_TIMEOUT) {
            sessions.push((name, pid));
        }
    }
    sessions.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(sessions)
}
