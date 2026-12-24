//! In-process Unix domain socket prober for `zmx` session daemons, replacing
//! `bash -c ... exec zmx list [--short]` and `zmx grid` subprocess spawns on
//! Linux and macOS (GitHub #1600), mirroring Windows `wmx_client.rs`.
//!
//! CDXC:Zmx 2026-12-15 WHY:
//! Every 2-3 s presentation, self-heal, and process-identity tick spawned a shell
//! and `zmx list [--short]`, which also sequentially polled each unlabeled daemon
//! for 50 ms waiting on `Tag::LabelData`. Probing `ZMX_DIR` sockets directly in
//! parallel with only the frozen 8-byte `Tag::Info` frame (and single-socket
//! probes for single-session callers and `Tag::GridInfo`) eliminates those
//! subprocesses while staying 100% compatible with existing wire-generation-3
//! `zmx` binaries and automatically falling back to the `zmx` CLI on unexpected
//! `read_dir` errors or protocol/payload mismatches.
//! SEE-ALSO: `.dependencies/zmx/src/ipc.zig` (`Header`, `Info`, `Tag.Info`, `Tag.GridInfo`),
//! `.dependencies/zmx/src/util.zig` (`get_session_entries`), `server/src/zmx/wmx_client.rs`.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::FileTypeExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use serde_json::json;

use super::{
    ipc_frame::{
        parse_zmx_ipc_header, zmx_ipc_header, zmx_socket_directory, ZMX_IPC_HEADER_BYTES,
        ZMX_IPC_INFO_BYTES, ZMX_IPC_INFO_PID_OFFSET, ZMX_IPC_TAG_GRID_INFO, ZMX_IPC_TAG_INFO,
        ZMX_IPC_TAG_UNSUPPORTED,
    },
    ZMX_LIFECYCLE_COMMAND_TIMEOUT_MS,
};

/// Upper bound on worker threads probing `ZMX_DIR` sockets concurrently.
const MAX_PROBE_WORKERS: usize = 16;
/// Portable connect/read/write timeout per socket probe, matching `zmx`'s
/// `probeSession` and `roundTripForTag` 1,000 ms budget.
const PROBE_IO_TIMEOUT: Duration = Duration::from_millis(1_000);
/// Shared deadline across a full `ZMX_DIR` scan, matching the previous 5 s
/// `zmx list` lifecycle command timeout.
const SCAN_TIMEOUT: Duration = Duration::from_millis(ZMX_LIFECYCLE_COMMAND_TIMEOUT_MS);
/// Initial retry backoff when a non-blocking Linux `AF_UNIX` `connect` returns
/// `EAGAIN` because a live daemon's listen backlog is temporarily full.
const CONNECT_EAGAIN_INITIAL_BACKOFF: Duration = Duration::from_millis(5);
/// Maximum retry backoff while waiting on `EAGAIN` during `connect`.
const CONNECT_EAGAIN_MAX_BACKOFF: Duration = Duration::from_millis(50);
/// Minimum positive socket timeout (`tv_usec >= 1`) so sub-microsecond
/// remaining budgets never degenerate to an infinite timeout.
const MIN_SOCKET_TIMEOUT: Duration = Duration::from_micros(1);
/// Maximum non-target frames skipped on one probe connection before giving up.
const MAX_SKIPPED_FRAMES: usize = 64;
/// Upper bound on a `Tag::GridInfo` JSON reply read into memory.
const MAX_GRID_INFO_BYTES: usize = 1024 * 1024;
/// Cap distinct fallback warning reasons remembered for log deduplication.
const MAX_LOGGED_FALLBACK_REASONS: usize = 64;

/// Maximum usable byte length for a Unix domain socket path (`sun_path` minus NUL),
/// matching `socket.max_socket_path_len` in `.dependencies/zmx/src/socket.zig`.
#[cfg(target_os = "macos")]
const MAX_SOCKET_PATH_BYTES: usize = 103;
#[cfg(not(target_os = "macos"))]
const MAX_SOCKET_PATH_BYTES: usize = 107;

/// Outcome of probing a single `zmx` session daemon with `Tag::Info`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SocketProbeOutcome {
    /// The daemon answered a valid `Tag::Info` frame; carries `info.pid`.
    Alive(i64),
    /// The socket is absent, not a Unix socket, or definitively refused (`ECONNREFUSED`, unlinked).
    Missing,
    /// The socket did not answer within its deadline (never unlinked).
    TimedOut,
    /// Connect/I/O failed without proving the daemon dead (e.g. `EACCES`/`EPERM`/EOF; never unlinked).
    Unresponsive,
    /// Protocol version or `Info` payload size mismatch; callers fall back to `zmx` CLI.
    ProtocolMismatch,
}

/// Reason a full `ZMX_DIR` listing could not return a complete in-process result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnixListError {
    /// Directory open, traversal, or entry metadata check failed; fall back to `zmx list`.
    ReadDir,
    /// Protocol version or `Info` payload size mismatch; fall back to `zmx list`.
    ProtocolMismatch,
    /// The full-scan deadline expired before every candidate finished; do not publish a partial list.
    TimedOut,
    /// A probe worker panicked before finishing; do not publish a partial list.
    Incomplete,
}

/// Outcome of probing a single `zmx` session daemon with `Tag::GridInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GridProbeOutcome {
    /// Valid UTF-8 JSON reply from `Tag::GridInfo`.
    Ok(String),
    /// Missing, unresponsive, timed out, or daemon answered `Tag::Unsupported`.
    Unavailable,
    /// Wire framing or payload mismatch; caller falls back to `zmx grid` CLI.
    ProtocolMismatch,
}

enum FrameIoError {
    TimedOut,
    Io,
}

/// Enumerates `zmx_socket_directory()` and probes every candidate Unix socket in
/// parallel (up to `MAX_PROBE_WORKERS` threads, bounded by a shared `SCAN_TIMEOUT`
/// deadline) with `Tag::Info` only, returning `session_name -> pid` for every
/// daemon that answered.
pub(crate) fn list_live_sessions() -> Result<HashMap<String, i64>, UnixListError> {
    list_live_sessions_in_dir(&zmx_socket_directory())
}

fn list_live_sessions_in_dir(dir: &Path) -> Result<HashMap<String, i64>, UnixListError> {
    let scan_deadline = Instant::now() + SCAN_TIMEOUT;
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => {
            log_fallback_once(&format!("zmx socket directory read_dir failed: {error}"));
            return Err(UnixListError::ReadDir);
        }
    };

    let mut candidates = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                log_fallback_once(&format!("zmx socket directory iteration failed: {error}"));
                return Err(UnixListError::ReadDir);
            }
        };
        let path = entry.path();
        if !socket_path_fits_sun_path(&path) {
            continue;
        }
        // `DirEntry::file_type()` never follows symlinks and falls back to `lstat`
        // internally when `d_type == DT_UNKNOWN`; skip vanished entries, propagate
        // unexpected errors instead of returning a partial session list.
        let is_socket = match entry.file_type() {
            Ok(ft) => ft.is_socket(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                log_fallback_once(&format!(
                    "zmx socket directory entry file_type failed: {error}"
                ));
                return Err(UnixListError::ReadDir);
            }
        };
        if !is_socket {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        candidates.push((name, path));
    }

    if candidates.is_empty() {
        return Ok(HashMap::new());
    }

    if candidates.len() == 1 {
        let (name, path) = candidates.pop().expect("single candidate");
        let now = Instant::now();
        if now >= scan_deadline {
            log_probe_warning_once("zmx socket directory scan exceeded deadline", false);
            return Err(UnixListError::TimedOut);
        }
        let socket_deadline = now + PROBE_IO_TIMEOUT;
        let truncated_by_scan = socket_deadline > scan_deadline;
        let effective_deadline = if truncated_by_scan {
            scan_deadline
        } else {
            socket_deadline
        };
        return match probe_socket_info_path_until(&path, effective_deadline) {
            SocketProbeOutcome::Alive(pid) => {
                let mut live = HashMap::with_capacity(1);
                live.insert(name, pid);
                Ok(live)
            }
            SocketProbeOutcome::ProtocolMismatch => Err(UnixListError::ProtocolMismatch),
            SocketProbeOutcome::TimedOut if truncated_by_scan => {
                log_probe_warning_once("zmx socket directory scan exceeded deadline", false);
                Err(UnixListError::TimedOut)
            }
            SocketProbeOutcome::Missing
            | SocketProbeOutcome::TimedOut
            | SocketProbeOutcome::Unresponsive => Ok(HashMap::new()),
        };
    }

    let worker_count = candidates.len().min(MAX_PROBE_WORKERS);
    let helper_count = worker_count.saturating_sub(1);
    let next_index = AtomicUsize::new(0);
    let scan_timed_out = AtomicBool::new(false);
    let saw_protocol_mismatch = AtomicBool::new(false);
    let candidates_ref = &candidates;
    let next_ref = &next_index;
    let timed_out_ref = &scan_timed_out;
    let mismatch_ref = &saw_protocol_mismatch;

    let run_worker = move || {
        let mut local_live = Vec::new();
        loop {
            if mismatch_ref.load(Ordering::Relaxed) || timed_out_ref.load(Ordering::Relaxed) {
                break;
            }
            let idx = next_ref.fetch_add(1, Ordering::Relaxed);
            let Some((name, path)) = candidates_ref.get(idx) else {
                break;
            };
            let now = Instant::now();
            if now >= scan_deadline {
                timed_out_ref.store(true, Ordering::Relaxed);
                break;
            }
            let socket_deadline = now + PROBE_IO_TIMEOUT;
            let truncated_by_scan = socket_deadline > scan_deadline;
            let effective_deadline = if truncated_by_scan {
                scan_deadline
            } else {
                socket_deadline
            };
            match probe_socket_info_path_until(path, effective_deadline) {
                SocketProbeOutcome::Alive(pid) => {
                    local_live.push((name.clone(), pid));
                }
                SocketProbeOutcome::ProtocolMismatch => {
                    mismatch_ref.store(true, Ordering::Relaxed);
                    break;
                }
                SocketProbeOutcome::TimedOut if truncated_by_scan => {
                    timed_out_ref.store(true, Ordering::Relaxed);
                    break;
                }
                SocketProbeOutcome::Missing
                | SocketProbeOutcome::TimedOut
                | SocketProbeOutcome::Unresponsive => {}
            }
        }
        local_live
    };

    let (results, worker_panicked) = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(helper_count);
        for _ in 0..helper_count {
            match std::thread::Builder::new()
                .name("zmx-probe".to_string())
                .spawn_scoped(scope, run_worker)
            {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    log_probe_warning_once(
                        &format!("zmx probe worker thread spawn failed: {error}"),
                        false,
                    );
                    break;
                }
            }
        }

        // The calling thread always runs one worker loop, so even under thread
        // exhaustion the scan finishes cleanly within `scan_deadline` without
        // panicking or publishing a partial list.
        let mut merged = run_worker();
        let mut panicked = false;
        for handle in handles {
            match handle.join() {
                Ok(local_live) => merged.extend(local_live),
                Err(_) => {
                    log_probe_warning_once("zmx probe worker thread panicked", false);
                    panicked = true;
                }
            }
        }
        (merged, panicked)
    });

    if saw_protocol_mismatch.load(Ordering::Relaxed) {
        return Err(UnixListError::ProtocolMismatch);
    }
    if scan_timed_out.load(Ordering::Relaxed) {
        log_probe_warning_once("zmx socket directory scan exceeded deadline", false);
        return Err(UnixListError::TimedOut);
    }
    if worker_panicked {
        return Err(UnixListError::Incomplete);
    }

    let mut live = HashMap::with_capacity(results.len());
    for (name, pid) in results {
        live.insert(name, pid);
    }
    Ok(live)
}

/// Probes only `session_name`'s single socket in `zmx_socket_directory()` with
/// `Tag::Info`, without scanning sibling sockets.
pub(crate) fn probe_session_info(session_name: &str) -> SocketProbeOutcome {
    let Some(path) = session_socket_path_checked(session_name) else {
        return SocketProbeOutcome::Missing;
    };
    let is_socket = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata.file_type().is_socket(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return SocketProbeOutcome::Missing;
        }
        Err(_) => return SocketProbeOutcome::Unresponsive,
    };
    if !is_socket {
        return SocketProbeOutcome::Missing;
    }
    probe_socket_info_path_until(&path, Instant::now() + PROBE_IO_TIMEOUT)
}

/// Reads `Tag::GridInfo` directly from `session_name`'s Unix socket.
/// Never unlinks the socket on `ConnectionRefused`: a starting daemon can briefly
/// refuse connections between `bind()` and `listen()`, and stale-socket cleanup
/// belongs to the `Info`/list probes (matching `zmx grid`).
pub(crate) fn read_grid_info(session_name: &str) -> GridProbeOutcome {
    let Some(path) = session_socket_path_checked(session_name) else {
        return GridProbeOutcome::Unavailable;
    };
    let is_socket = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata.file_type().is_socket(),
        Err(_) => return GridProbeOutcome::Unavailable,
    };
    if !is_socket {
        return GridProbeOutcome::Unavailable;
    }

    let deadline = Instant::now() + PROBE_IO_TIMEOUT;
    let mut stream = match connect_unix_with_deadline(&path, deadline) {
        Ok(stream) => stream,
        Err(_) => return GridProbeOutcome::Unavailable,
    };

    let request = zmx_ipc_header(ZMX_IPC_TAG_GRID_INFO, 0);
    if write_all_with_deadline(&mut stream, &request, deadline).is_err() {
        return GridProbeOutcome::Unavailable;
    }

    let mut header = [0_u8; ZMX_IPC_HEADER_BYTES];
    for _ in 0..MAX_SKIPPED_FRAMES {
        if read_exact_with_deadline(&mut stream, &mut header, deadline).is_err() {
            return GridProbeOutcome::Unavailable;
        }
        let (tag, payload_len) = match parse_zmx_ipc_header(&header) {
            Ok(parsed) => parsed,
            Err(error) => {
                log_fallback_once(&error.to_string());
                return GridProbeOutcome::ProtocolMismatch;
            }
        };
        if tag == ZMX_IPC_TAG_UNSUPPORTED {
            return GridProbeOutcome::Unavailable;
        }
        if tag == ZMX_IPC_TAG_GRID_INFO {
            if payload_len > MAX_GRID_INFO_BYTES {
                log_fallback_once(&format!(
                    "zmx ipc GridInfo payload exceeds limit: {payload_len} > {MAX_GRID_INFO_BYTES}"
                ));
                return GridProbeOutcome::ProtocolMismatch;
            }
            let mut payload = vec![0_u8; payload_len];
            if read_exact_with_deadline(&mut stream, &mut payload, deadline).is_err() {
                return GridProbeOutcome::Unavailable;
            }
            return match String::from_utf8(payload) {
                Ok(text) => GridProbeOutcome::Ok(text.trim().to_string()),
                Err(_) => {
                    log_fallback_once("zmx ipc GridInfo reply was not valid UTF-8");
                    GridProbeOutcome::ProtocolMismatch
                }
            };
        }
        if drain_payload(&mut stream, payload_len, deadline).is_err() {
            return GridProbeOutcome::Unavailable;
        }
    }
    GridProbeOutcome::Unavailable
}

/// Probes a verified Unix socket path with only the 8-byte `Tag::Info` frame
/// within `deadline`. Unlinks `socket_path` ONLY on `ErrorKind::ConnectionRefused`;
/// never unlinks on timeouts, `WouldBlock`, permission errors, or protocol mismatches.
fn probe_socket_info_path_until(socket_path: &Path, deadline: Instant) -> SocketProbeOutcome {
    let mut stream = match connect_unix_with_deadline(socket_path, deadline) {
        Ok(stream) => stream,
        Err(error) => {
            return match error.kind() {
                io::ErrorKind::ConnectionRefused => {
                    // Only unlink when the kernel definitively proved no daemon is
                    // listening on this socket (`ECONNREFUSED`).
                    let _ = fs::remove_file(socket_path);
                    SocketProbeOutcome::Missing
                }
                io::ErrorKind::NotFound => SocketProbeOutcome::Missing,
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => SocketProbeOutcome::TimedOut,
                _ => SocketProbeOutcome::Unresponsive,
            };
        }
    };

    // Send ONLY `Tag::Info` (skip `Tag::LabelGet` to avoid zmx list's 50 ms
    // poll wait on unlabeled daemons).
    let request = zmx_ipc_header(ZMX_IPC_TAG_INFO, 0);
    if let Err(error) = write_all_with_deadline(&mut stream, &request, deadline) {
        return match error {
            FrameIoError::TimedOut => SocketProbeOutcome::TimedOut,
            FrameIoError::Io => SocketProbeOutcome::Unresponsive,
        };
    }

    let mut header = [0_u8; ZMX_IPC_HEADER_BYTES];
    for _ in 0..MAX_SKIPPED_FRAMES {
        if let Err(error) = read_exact_with_deadline(&mut stream, &mut header, deadline) {
            return match error {
                FrameIoError::TimedOut => SocketProbeOutcome::TimedOut,
                FrameIoError::Io => SocketProbeOutcome::Unresponsive,
            };
        }
        let (tag, payload_len) = match parse_zmx_ipc_header(&header) {
            Ok(parsed) => parsed,
            Err(error) => {
                log_fallback_once(&error.to_string());
                return SocketProbeOutcome::ProtocolMismatch;
            }
        };
        if tag == ZMX_IPC_TAG_INFO {
            if payload_len != ZMX_IPC_INFO_BYTES {
                log_fallback_once(&format!(
                    "zmx ipc Info payload size mismatch: expected {ZMX_IPC_INFO_BYTES}, got {payload_len}"
                ));
                return SocketProbeOutcome::ProtocolMismatch;
            }
            let mut payload = [0_u8; ZMX_IPC_INFO_BYTES];
            if let Err(error) = read_exact_with_deadline(&mut stream, &mut payload, deadline) {
                return match error {
                    FrameIoError::TimedOut => SocketProbeOutcome::TimedOut,
                    FrameIoError::Io => SocketProbeOutcome::Unresponsive,
                };
            }
            let pid = i32::from_ne_bytes([
                payload[ZMX_IPC_INFO_PID_OFFSET],
                payload[ZMX_IPC_INFO_PID_OFFSET + 1],
                payload[ZMX_IPC_INFO_PID_OFFSET + 2],
                payload[ZMX_IPC_INFO_PID_OFFSET + 3],
            ]);
            return SocketProbeOutcome::Alive(i64::from(pid));
        }
        if tag == ZMX_IPC_TAG_UNSUPPORTED {
            log_fallback_once("zmx daemon answered Info with Unsupported");
            return SocketProbeOutcome::ProtocolMismatch;
        }
        if let Err(error) = drain_payload(&mut stream, payload_len, deadline) {
            return match error {
                FrameIoError::TimedOut => SocketProbeOutcome::TimedOut,
                FrameIoError::Io => SocketProbeOutcome::Unresponsive,
            };
        }
    }

    SocketProbeOutcome::Unresponsive
}

/// Connects a Unix domain stream socket to `path` with a portable POSIX deadline
/// (`O_NONBLOCK` + `poll(POLLOUT)` + bounded `EAGAIN` retry), preventing a
/// wedged Linux daemon whose listen backlog is full from blocking indefinitely.
pub(super) fn connect_unix_with_deadline(path: &Path, deadline: Instant) -> io::Result<UnixStream> {
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "unix socket connect timed out",
        ));
    }

    let bytes = path.as_os_str().as_bytes();
    // SAFETY: `sockaddr_un` is a plain C struct; zero-initialization ensures
    // NUL termination of `sun_path` and zeroes any padding fields.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.is_empty() || bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid unix socket path",
        ));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    // SAFETY: `bytes.len() < addr.sun_path.len()`, so the copy stays inside
    // `sun_path` and leaves at least one trailing NUL byte.
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            bytes.len(),
        );
    }
    let addr_len =
        (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1) as libc::socklen_t;
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
    ))]
    {
        addr.sun_len = addr_len as u8;
    }

    // SAFETY: Standard POSIX socket creation; valid fds are immediately wrapped
    // in `OwnedFd` so they close on every error path.
    let raw_fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if raw_fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };

    let fd_flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
    if fd_flags < 0
        || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, fd_flags | libc::FD_CLOEXEC) } < 0
    {
        return Err(io::Error::last_os_error());
    }

    #[cfg(target_os = "macos")]
    {
        let one: libc::c_int = 1;
        let _ = unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_NOSIGPIPE,
                (&one as *const libc::c_int).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
    }

    let fl_flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if fl_flags < 0
        || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, fl_flags | libc::O_NONBLOCK) } < 0
    {
        return Err(io::Error::last_os_error());
    }

    let mut backoff = CONNECT_EAGAIN_INITIAL_BACKOFF;
    loop {
        let rc = unsafe {
            libc::connect(
                fd.as_raw_fd(),
                (&addr as *const libc::sockaddr_un).cast::<libc::sockaddr>(),
                addr_len,
            )
        };
        if rc == 0 {
            break;
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EISCONN) => break,
            Some(libc::EINTR) => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "unix socket connect timed out",
                    ));
                }
            }
            Some(libc::EINPROGRESS | libc::EALREADY) => {
                wait_connect_writable(fd.as_raw_fd(), deadline)?;
                break;
            }
            Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK => {
                // On Linux, non-blocking `AF_UNIX` `SOCK_STREAM` `connect` fails
                // with `EAGAIN` when the listener's backlog is full without
                // queuing the socket; wait briefly and retry until `deadline`.
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "unix socket connect timed out",
                    ));
                };
                if remaining.is_zero() {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "unix socket connect timed out",
                    ));
                }
                std::thread::sleep(backoff.min(remaining));
                backoff = (backoff * 2).min(CONNECT_EAGAIN_MAX_BACKOFF);
            }
            _ => return Err(error),
        }
    }

    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, fl_flags & !libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }

    if Instant::now() > deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "unix socket connect timed out",
        ));
    }

    Ok(UnixStream::from(fd))
}

fn wait_connect_writable(raw_fd: libc::c_int, deadline: Instant) -> io::Result<()> {
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "unix socket connect timed out",
            ));
        };
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "unix socket connect timed out",
            ));
        }
        let timeout_ms = remaining.as_millis().clamp(1, libc::c_int::MAX as u128) as libc::c_int;
        let mut poll_fd = libc::pollfd {
            fd: raw_fd,
            events: libc::POLLOUT,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut poll_fd, 1, timeout_ms) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if ready == 0 {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "unix socket connect timed out",
            ));
        }
        let mut so_error: libc::c_int = 0;
        let mut opt_len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                raw_fd,
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                (&mut so_error as *mut libc::c_int).cast(),
                &mut opt_len,
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        if so_error == 0 {
            return Ok(());
        }
        return Err(io::Error::from_raw_os_error(so_error));
    }
}

fn write_all_with_deadline(
    stream: &mut UnixStream,
    buf: &[u8],
    deadline: Instant,
) -> Result<(), FrameIoError> {
    let mut offset = 0;
    while offset < buf.len() {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(FrameIoError::TimedOut);
        };
        if remaining.is_zero() {
            return Err(FrameIoError::TimedOut);
        }
        if stream
            .set_write_timeout(Some(remaining.max(MIN_SOCKET_TIMEOUT)))
            .is_err()
        {
            return Err(FrameIoError::Io);
        }
        match stream.write(&buf[offset..]) {
            Ok(0) => return Err(FrameIoError::Io),
            Ok(written) => offset += written,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if is_timeout_error(&error) => return Err(FrameIoError::TimedOut),
            Err(_) => return Err(FrameIoError::Io),
        }
    }
    if Instant::now() > deadline {
        return Err(FrameIoError::TimedOut);
    }
    Ok(())
}

fn read_exact_with_deadline(
    stream: &mut UnixStream,
    buf: &mut [u8],
    deadline: Instant,
) -> Result<(), FrameIoError> {
    let mut offset = 0;
    while offset < buf.len() {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(FrameIoError::TimedOut);
        };
        if remaining.is_zero() {
            return Err(FrameIoError::TimedOut);
        }
        if stream
            .set_read_timeout(Some(remaining.max(MIN_SOCKET_TIMEOUT)))
            .is_err()
        {
            return Err(FrameIoError::Io);
        }
        match stream.read(&mut buf[offset..]) {
            Ok(0) => return Err(FrameIoError::Io),
            Ok(read) => offset += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if is_timeout_error(&error) => return Err(FrameIoError::TimedOut),
            Err(_) => return Err(FrameIoError::Io),
        }
    }
    if Instant::now() > deadline {
        return Err(FrameIoError::TimedOut);
    }
    Ok(())
}

fn drain_payload(
    stream: &mut UnixStream,
    mut remaining_bytes: usize,
    deadline: Instant,
) -> Result<(), FrameIoError> {
    let mut scratch = [0_u8; 4096];
    while remaining_bytes > 0 {
        let want = remaining_bytes.min(scratch.len());
        read_exact_with_deadline(stream, &mut scratch[..want], deadline)?;
        remaining_bytes -= want;
    }
    Ok(())
}

fn session_socket_path_checked(session_name: &str) -> Option<PathBuf> {
    if session_name.is_empty()
        || session_name == "."
        || session_name == ".."
        || session_name.contains('/')
        || session_name.contains('\0')
    {
        return None;
    }
    let path = zmx_socket_directory().join(session_name);
    socket_path_fits_sun_path(&path).then_some(path)
}

fn socket_path_fits_sun_path(path: &Path) -> bool {
    let bytes = path.as_os_str().as_bytes();
    !bytes.is_empty() && bytes.len() <= MAX_SOCKET_PATH_BYTES && !bytes.contains(&0)
}

fn is_timeout_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

/// Logs each distinct fallback reason once so protocol mismatches or directory
/// errors surface in `gxserver.jsonl` without spamming every poll tick.
fn log_fallback_once(reason: &str) {
    log_probe_warning_once(reason, true);
}

fn log_probe_warning_once(reason: &str, cli_fallback: bool) {
    use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};

    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    let should_log = {
        let mut guard = seen.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.contains(reason) || guard.len() >= MAX_LOGGED_FALLBACK_REASONS {
            false
        } else {
            guard.insert(reason.to_string());
            true
        }
    };
    if !should_log {
        return;
    }

    static LOGGER: OnceLock<GxserverLogger> = OnceLock::new();
    let logger = LOGGER.get_or_init(|| GxserverLogger::new(crate::paths::get_gxserver_paths(None)));
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: if cli_fallback {
            "zmxUnixProbeFallback".to_string()
        } else {
            "zmxUnixProbeWarning".to_string()
        },
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(reason.to_string()),
        details: cli_fallback.then(|| json!({ "fallback": "zmxCli" })),
    });
}
