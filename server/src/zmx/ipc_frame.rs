//! The frame header of zmx's private IPC, for the few requests gxserver writes
//! to a session socket itself instead of running the `zmx` CLI.

use std::{
    fs,
    io::{self, Read as _, Write as _},
    os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd},
    os::unix::{ffi::OsStrExt as _, fs::FileTypeExt as _, net::UnixStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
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
/// Exact payload size of frozen `ipc.Info` (`@sizeOf(ipc.Info)` in `.dependencies/zmx/src/ipc.zig`):
/// `u64 + i32 + u16 + u16 + [256]u8 + [256]u8 + u64 + u64 + u8 + u8 + [6]u8 = 552`.
pub(crate) const ZMX_IPC_INFO_BYTES: usize = 552;
/// Matches `zmx`'s per-socket probe timeout (`ipc.probeSession`).
pub(crate) const ZMX_IPC_PROBE_TIMEOUT: Duration = Duration::from_millis(1_000);
/// Overall deadline across a full `list_zmx_sessions_unix()` directory scan, matching the former
/// 5-second `zmx list` command cap (`GXSERVER_ZMX_COMMAND_TIMEOUT_MS`).
pub(crate) const ZMX_IPC_LIST_TIMEOUT: Duration = Duration::from_secs(5);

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

/// Connects to a Unix domain stream socket without blocking past `deadline` (even if a Linux
/// listener's listen backlog is full and `connect()` returns `EINPROGRESS`/`EAGAIN`).
pub(crate) fn connect_unix_with_deadline(
    socket_path: &Path,
    deadline: Instant,
) -> io::Result<UnixStream> {
    let path_bytes = socket_path.as_os_str().as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if path_bytes.is_empty() || path_bytes.len() >= addr.sun_path.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "zmx socket path exceeds sockaddr_un limit",
        ));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    unsafe {
        std::ptr::copy_nonoverlapping(
            path_bytes.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            path_bytes.len(),
        );
    }
    let addr_len = (std::mem::offset_of!(libc::sockaddr_un, sun_path) + path_bytes.len() + 1)
        as libc::socklen_t;
    #[cfg(target_os = "macos")]
    {
        addr.sun_len = addr_len as u8;
    }

    let raw_fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if raw_fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let owned = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    let fd = owned.as_raw_fd();
    unsafe {
        if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
            return Err(io::Error::last_os_error());
        }
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }

    let connect_rc = unsafe {
        libc::connect(
            fd,
            (&addr as *const libc::sockaddr_un).cast::<libc::sockaddr>(),
            addr_len,
        )
    };
    if connect_rc < 0 {
        let err = io::Error::last_os_error();
        let raw = err.raw_os_error();
        if raw != Some(libc::EINPROGRESS) && raw != Some(libc::EAGAIN) {
            return Err(err);
        }
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "zmx socket connect timed out",
                ));
            }
            let timeout_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLOUT,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc < 0 {
                let poll_err = io::Error::last_os_error();
                if poll_err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(poll_err);
            }
            if rc == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "zmx socket connect timed out",
                ));
            }
            let mut so_error: libc::c_int = 0;
            let mut so_len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
            let gs_rc = unsafe {
                libc::getsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    (&mut so_error as *mut libc::c_int).cast(),
                    &mut so_len,
                )
            };
            if gs_rc < 0 {
                return Err(io::Error::last_os_error());
            }
            if so_error != 0 {
                return Err(io::Error::from_raw_os_error(so_error));
            }
            break;
        }
    }

    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(UnixStream::from(owned))
}

fn remaining_or_timeout(deadline: Instant) -> io::Result<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "zmx ipc probe timed out",
        ));
    }
    Ok(remaining)
}

/// Probes one zmx session socket with `ipc.Tag.Info` under an absolute `deadline` and returns its
/// root PTY child PID (bytes `8..12` of the frozen `ipc.Info` struct in `.dependencies/zmx/src/ipc.zig`).
pub(crate) fn probe_zmx_socket_info_pid_until(
    socket_path: &Path,
    deadline: Instant,
) -> io::Result<i64> {
    let mut stream = connect_unix_with_deadline(socket_path, deadline)?;
    let write_timeout = remaining_or_timeout(deadline)?;
    stream.set_write_timeout(Some(write_timeout))?;
    let req = zmx_ipc_header(ZMX_IPC_TAG_INFO, 0);
    stream.write_all(&req)?;

    let mut header = [0_u8; ZMX_IPC_HEADER_BYTES];
    let mut payload = Vec::new();
    for _ in 0..8 {
        stream.set_read_timeout(Some(remaining_or_timeout(deadline)?))?;
        stream.read_exact(&mut header)?;
        let (tag, payload_len) = parse_zmx_ipc_header(&header)?;
        payload.resize(payload_len, 0);
        if payload_len > 0 {
            stream.set_read_timeout(Some(remaining_or_timeout(deadline)?))?;
            stream.read_exact(&mut payload)?;
        }
        if tag == ZMX_IPC_TAG_INFO {
            if payload.len() != ZMX_IPC_INFO_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "zmx ipc Info payload size mismatch: expected {}, got {}",
                        ZMX_IPC_INFO_BYTES,
                        payload.len()
                    ),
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

/// Probes one zmx session socket with `ipc.Tag.Info` and returns its root PTY child PID
/// (bytes `8..12` of the frozen `ipc.Info` struct in `.dependencies/zmx/src/ipc.zig`).
pub(crate) fn probe_zmx_socket_info_pid(socket_path: &Path, timeout: Duration) -> io::Result<i64> {
    probe_zmx_socket_info_pid_until(socket_path, Instant::now() + timeout)
}

/// Lists every responsive zmx session in `zmx_socket_directory()` and its root PID by probing
/// each socket directly over Unix IPC under one overall `ZMX_IPC_LIST_TIMEOUT` (5s) deadline.
/// Cleans up stale sockets (`ConnectionRefused`) matching the `zmx` CLI, and returns `Err` if
/// directory enumeration or any live socket probe fails or exceeds the overall deadline so callers
/// never treat an incomplete scan as authoritative.
pub(crate) fn list_zmx_sessions_unix() -> io::Result<Vec<(String, i64)>> {
    let deadline = Instant::now() + ZMX_IPC_LIST_TIMEOUT;
    let dir = zmx_socket_directory();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut sessions = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        };
        if !meta.file_type().is_socket() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() || name.starts_with('.') {
            continue;
        }
        let remaining = remaining_or_timeout(deadline)?;
        let probe_deadline = Instant::now() + remaining.min(ZMX_IPC_PROBE_TIMEOUT);
        match probe_zmx_socket_info_pid_until(&path, probe_deadline) {
            Ok(pid) => sessions.push((name, pid)),
            Err(err) if err.kind() == io::ErrorKind::ConnectionRefused => {
                // Match zmx CLI's `socket.cleanupStaleSocket` on ECONNREFUSED.
                let _ = fs::remove_file(&path);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    sessions.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(sessions)
}
