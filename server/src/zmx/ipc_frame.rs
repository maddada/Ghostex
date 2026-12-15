//! The frame header of zmx's private IPC, for the few requests gxserver writes
//! to a session socket itself instead of running the `zmx` CLI.

use std::io;
use std::path::PathBuf;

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
/// `ipc.Tag.GridInfo`.
pub(crate) const ZMX_IPC_TAG_GRID_INFO: u8 = 208;
/// `ipc.Tag.ProgramStatusSubscribe`.
pub(crate) const ZMX_IPC_TAG_PROGRAM_STATUS_SUBSCRIBE: u8 = 211;
/// `ipc.Tag.ProgramStatus`.
pub(crate) const ZMX_IPC_TAG_PROGRAM_STATUS: u8 = 212;
/// `ipc.Tag.Unsupported`.
pub(crate) const ZMX_IPC_TAG_UNSUPPORTED: u8 = 255;
/// Exact payload size of frozen `ipc.Info` (`@sizeOf(ipc.Info)` in `.dependencies/zmx/src/ipc.zig`):
/// `u64 + i32 + u16 + u16 + [256]u8 + [256]u8 + u64 + u64 + u8 + u8 + [6]u8 = 552`.
pub(crate) const ZMX_IPC_INFO_BYTES: usize = 552;
/// Byte offset of `pid: i32` inside frozen `ipc.Info` (immediately after `clients_len: u64`).
pub(crate) const ZMX_IPC_INFO_PID_OFFSET: usize = 8;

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

/// Validates the protocol version and payload bound of a header read off a session socket,
/// matching `.dependencies/zmx/src/ipc.zig` (`SocketBuffer.next`), and returns `(tag, payload_len)`.
pub(crate) fn parse_zmx_ipc_header(header: &[u8; ZMX_IPC_HEADER_BYTES]) -> io::Result<(u8, usize)> {
    if header[1] != ZMX_IPC_PROTOCOL_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "zmx ipc protocol version mismatch: expected {}, got {}",
                ZMX_IPC_PROTOCOL_VERSION, header[1]
            ),
        ));
    }
    let payload_len = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if payload_len > ZMX_IPC_MAX_PAYLOAD_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "zmx ipc frame exceeds max payload length",
        ));
    }
    Ok((header[0], payload_len))
}
