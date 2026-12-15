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
    os::unix::{ffi::OsStrExt, fs::FileTypeExt, net::UnixStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use serde_json::json;

use super::ipc_frame::{
    parse_zmx_ipc_header, zmx_ipc_header, zmx_socket_directory, ZMX_IPC_HEADER_BYTES,
    ZMX_IPC_INFO_BYTES, ZMX_IPC_INFO_PID_OFFSET, ZMX_IPC_TAG_GRID_INFO, ZMX_IPC_TAG_INFO,
    ZMX_IPC_TAG_UNSUPPORTED,
};

/// Upper bound on worker threads probing `ZMX_DIR` sockets concurrently.
const MAX_PROBE_WORKERS: usize = 16;
/// Portable read/write timeout per socket probe, matching `zmx`'s `probeSession`
/// and `roundTripForTag` 1,000 ms budget.
const PROBE_IO_TIMEOUT: Duration = Duration::from_millis(1_000);
/// Avoid redundant `setsockopt(SO_RCVTIMEO)` calls on sub-50 ms local replies
/// while still tightening the remaining budget whenever a peer trickles data.
const TIMEOUT_REFRESH_THRESHOLD: Duration = Duration::from_millis(50);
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
    /// The socket did not answer within `PROBE_IO_TIMEOUT` (never unlinked).
    TimedOut,
    /// Connect/I/O failed without proving the daemon dead (e.g. `EACCES`/`EPERM`/EOF; never unlinked).
    Unresponsive,
    /// Protocol version or `Info` payload size mismatch; callers fall back to `zmx` CLI.
    ProtocolMismatch,
}

/// Reason a full `ZMX_DIR` listing must fall back to the `zmx list` CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnixListError {
    ReadDir,
    ProtocolMismatch,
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

enum ReadFrameError {
    TimedOut,
    Io,
}

/// Enumerates `zmx_socket_directory()` and probes every candidate Unix socket in
/// parallel (up to `MAX_PROBE_WORKERS` threads) with `Tag::Info` only, returning
/// `session_name -> pid` for every daemon that answered.
pub(crate) fn list_live_sessions() -> Result<HashMap<String, i64>, UnixListError> {
    list_live_sessions_in_dir(&zmx_socket_directory())
}

fn list_live_sessions_in_dir(dir: &Path) -> Result<HashMap<String, i64>, UnixListError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => {
            log_fallback_once(&format!("zmx socket directory read_dir failed: {error}"));
            return Err(UnixListError::ReadDir);
        }
    };

    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_socket = entry
            .file_type()
            .ok()
            .map(|ft| ft.is_socket())
            .unwrap_or_else(|| {
                fs::symlink_metadata(&path)
                    .map(|metadata| metadata.file_type().is_socket())
                    .unwrap_or(false)
            });
        if !is_socket || !socket_path_fits_sun_path(&path) {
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
        return match probe_socket_info_path(&path) {
            SocketProbeOutcome::Alive(pid) => {
                let mut live = HashMap::with_capacity(1);
                live.insert(name, pid);
                Ok(live)
            }
            SocketProbeOutcome::ProtocolMismatch => Err(UnixListError::ProtocolMismatch),
            SocketProbeOutcome::Missing
            | SocketProbeOutcome::TimedOut
            | SocketProbeOutcome::Unresponsive => Ok(HashMap::new()),
        };
    }

    let worker_count = candidates.len().min(MAX_PROBE_WORKERS);
    let next_index = AtomicUsize::new(0);
    let candidates_ref = &candidates;
    let next_ref = &next_index;

    let (results, saw_protocol_mismatch) = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..worker_count)
            .map(|_| {
                scope.spawn(move || {
                    let mut local_live = Vec::new();
                    let mut local_mismatch = false;
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        let Some((name, path)) = candidates_ref.get(idx) else {
                            break;
                        };
                        match probe_socket_info_path(path) {
                            SocketProbeOutcome::Alive(pid) => {
                                local_live.push((name.clone(), pid));
                            }
                            SocketProbeOutcome::ProtocolMismatch => {
                                local_mismatch = true;
                            }
                            SocketProbeOutcome::Missing
                            | SocketProbeOutcome::TimedOut
                            | SocketProbeOutcome::Unresponsive => {}
                        }
                    }
                    (local_live, local_mismatch)
                })
            })
            .collect();

        let mut merged = Vec::new();
        let mut mismatch = false;
        for handle in handles {
            if let Ok((local_live, local_mismatch)) = handle.join() {
                merged.extend(local_live);
                mismatch |= local_mismatch;
            }
        }
        (merged, mismatch)
    });

    if saw_protocol_mismatch {
        return Err(UnixListError::ProtocolMismatch);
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
    probe_socket_info_path(&path)
}

/// Reads `Tag::GridInfo` directly from `session_name`'s Unix socket.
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

    let mut stream = match UnixStream::connect(&path) {
        Ok(stream) => stream,
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
            // Definitively dead socket; same hygiene as `request_zmx_session_screen_capture`.
            let _ = fs::remove_file(&path);
            return GridProbeOutcome::Unavailable;
        }
        Err(_) => return GridProbeOutcome::Unavailable,
    };
    if stream.set_read_timeout(Some(PROBE_IO_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(PROBE_IO_TIMEOUT)).is_err()
    {
        return GridProbeOutcome::Unavailable;
    }

    let request = zmx_ipc_header(ZMX_IPC_TAG_GRID_INFO, 0);
    if stream.write_all(&request).is_err() {
        return GridProbeOutcome::Unavailable;
    }

    let started = Instant::now();
    let deadline = started + PROBE_IO_TIMEOUT;
    let mut header = [0_u8; ZMX_IPC_HEADER_BYTES];
    for _ in 0..MAX_SKIPPED_FRAMES {
        if read_exact_with_deadline(&mut stream, &mut header, started, deadline).is_err() {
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
            if read_exact_with_deadline(&mut stream, &mut payload, started, deadline).is_err() {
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
        if drain_payload(&mut stream, payload_len, started, deadline).is_err() {
            return GridProbeOutcome::Unavailable;
        }
    }
    GridProbeOutcome::Unavailable
}

/// Probes a verified Unix socket path with only the 8-byte `Tag::Info` frame.
/// Unlinks `socket_path` ONLY on `ErrorKind::ConnectionRefused`; never unlinks
/// on timeouts, `WouldBlock`, permission errors, or protocol mismatches.
fn probe_socket_info_path(socket_path: &Path) -> SocketProbeOutcome {
    let mut stream = match UnixStream::connect(socket_path) {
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

    if stream.set_read_timeout(Some(PROBE_IO_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(PROBE_IO_TIMEOUT)).is_err()
    {
        return SocketProbeOutcome::Unresponsive;
    }

    // Send ONLY `Tag::Info` (skip `Tag::LabelGet` to avoid zmx list's 50 ms
    // poll wait on unlabeled daemons).
    let request = zmx_ipc_header(ZMX_IPC_TAG_INFO, 0);
    if let Err(error) = stream.write_all(&request) {
        return if is_timeout_error(&error) {
            SocketProbeOutcome::TimedOut
        } else {
            SocketProbeOutcome::Unresponsive
        };
    }

    let started = Instant::now();
    let deadline = started + PROBE_IO_TIMEOUT;
    let mut header = [0_u8; ZMX_IPC_HEADER_BYTES];
    for _ in 0..MAX_SKIPPED_FRAMES {
        if let Err(error) = read_exact_with_deadline(&mut stream, &mut header, started, deadline) {
            return match error {
                ReadFrameError::TimedOut => SocketProbeOutcome::TimedOut,
                ReadFrameError::Io => SocketProbeOutcome::Unresponsive,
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
            if let Err(error) =
                read_exact_with_deadline(&mut stream, &mut payload, started, deadline)
            {
                return match error {
                    ReadFrameError::TimedOut => SocketProbeOutcome::TimedOut,
                    ReadFrameError::Io => SocketProbeOutcome::Unresponsive,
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
        if let Err(error) = drain_payload(&mut stream, payload_len, started, deadline) {
            return match error {
                ReadFrameError::TimedOut => SocketProbeOutcome::TimedOut,
                ReadFrameError::Io => SocketProbeOutcome::Unresponsive,
            };
        }
    }

    SocketProbeOutcome::Unresponsive
}

fn read_exact_with_deadline(
    stream: &mut UnixStream,
    buf: &mut [u8],
    started: Instant,
    deadline: Instant,
) -> Result<(), ReadFrameError> {
    let mut offset = 0;
    while offset < buf.len() {
        let now = Instant::now();
        let Some(remaining) = deadline.checked_duration_since(now) else {
            return Err(ReadFrameError::TimedOut);
        };
        if remaining.is_zero() {
            return Err(ReadFrameError::TimedOut);
        }
        if offset > 0 || now.saturating_duration_since(started) >= TIMEOUT_REFRESH_THRESHOLD {
            if stream.set_read_timeout(Some(remaining)).is_err() {
                return Err(ReadFrameError::Io);
            }
        }
        match stream.read(&mut buf[offset..]) {
            Ok(0) => return Err(ReadFrameError::Io),
            Ok(read) => offset += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if is_timeout_error(&error) => return Err(ReadFrameError::TimedOut),
            Err(_) => return Err(ReadFrameError::Io),
        }
    }
    Ok(())
}

fn drain_payload(
    stream: &mut UnixStream,
    mut remaining_bytes: usize,
    started: Instant,
    deadline: Instant,
) -> Result<(), ReadFrameError> {
    let mut scratch = [0_u8; 4096];
    while remaining_bytes > 0 {
        let want = remaining_bytes.min(scratch.len());
        read_exact_with_deadline(stream, &mut scratch[..want], started, deadline)?;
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
        event: "zmxUnixProbeFallback".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(reason.to_string()),
        details: Some(json!({ "fallback": "zmxCli" })),
    });
}
