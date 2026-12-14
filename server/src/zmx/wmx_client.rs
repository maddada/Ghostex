//! wmx's one-shot session requests answered inside gxserver, over the session host's own loopback
//! connection, instead of by starting `wmx.exe` for each one.
//!
//! CDXC:PlatformSupport 2026-11-04 WHY:
//! gxserver read every native session's screen (`wmx history … --scrollback 512 [--vt]`) and grid by starting `wmx.exe`, and each start also brought up a `conhost.exe` and a Defender scan of the image: about 1.4 starts a second with eight sessions open (measured 2026-11-03 on a Ryzen 9 5900X, half of all Ghostex process starts). The request those commands make is a single authenticated JSON line to the session host's loopback port, read from the host's registry record, so gxserver makes it itself, the way it reads a zmx daemon's Unix socket directly on macOS and Linux (`screen_capture.rs`). The answers and exit codes are the ones the wmx command would give, so every caller keeps its contract; verbs that need more than one request (`send`, `kill`, `list`, `start`) still run wmx.
//! SEE-ALSO: .dependencies/wmx/src/protocol.rs (`Endpoint`, `path`, frames), .dependencies/wmx/src/client.rs (`request`), .dependencies/wmx/src/cli.rs (each verb's output).

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE, STILL_ACTIVE},
    System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_QUERY_LIMITED_INFORMATION,
    },
};

use super::types::{
    ZmxCommandOptions, ZmxCommandResult, GXSERVER_ZMX_COMMAND_STDOUT_LIMIT_BYTES,
    ZMX_LIFECYCLE_COMMAND_TIMEOUT_MS,
};

/// `protocol::MAX_FRAME` in wmx.
const MAX_FRAME: usize = 2 * 1024 * 1024;
/// `client::connect` in wmx.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// The fields of wmx's registry record (`protocol::Endpoint`) a request needs.
#[derive(Clone, Deserialize)]
pub(super) struct Endpoint {
    protocol: u32,
    pub(super) name: String,
    port: u16,
    token: String,
    #[serde(default)]
    pub(super) pid: Option<u32>,
    #[serde(default)]
    pub(super) shell_pid: Option<u32>,
}

struct ProcessHandle(HANDLE);
impl Drop for ProcessHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Whether `lock_path` is currently held by a running `wmx.exe` session host.
pub(super) fn lock_held_at(lock_path: &Path) -> bool {
    let Ok(file) = OpenOptions::new().read(true).write(true).open(lock_path) else {
        return false;
    };
    matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}

/// Verifies `pid` is a still-running `wmx.exe` (or legacy `ghostex-session-host.exe`) started
/// before `endpoint_path` was last written, matching `.dependencies/wmx/src/process_owner.rs`
/// in-process without spawning `wmx.exe inspect`.
pub(super) fn endpoint_pid_alive(endpoint_path: &Path, pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    // SAFETY: handle is wrapped in ProcessHandle and closed on drop.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        return false;
    }
    let process = ProcessHandle(raw);
    let mut exit_code = 0u32;
    // SAFETY: `process.0` is a valid process handle with PROCESS_QUERY_LIMITED_INFORMATION.
    if unsafe { GetExitCodeProcess(process.0, &mut exit_code) } == 0
        || exit_code != STILL_ACTIVE as u32
    {
        return false;
    }
    let mut image_buf = [0u16; 1024];
    let mut len = image_buf.len() as u32;
    // SAFETY: `image_buf` holds `len` UTF-16 code units.
    let image =
        if unsafe { QueryFullProcessImageNameW(process.0, 0, image_buf.as_mut_ptr(), &mut len) }
            != 0
        {
            String::from_utf16_lossy(&image_buf[..len as usize])
        } else {
            let mut wide = vec![0u16; 32_768];
            let mut wide_len = wide.len() as u32;
            if unsafe { QueryFullProcessImageNameW(process.0, 0, wide.as_mut_ptr(), &mut wide_len) }
                == 0
            {
                return false;
            }
            String::from_utf16_lossy(&wide[..wide_len as usize])
        };
    let Some(filename) = Path::new(&image).file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if !filename.eq_ignore_ascii_case("wmx.exe")
        && !filename.eq_ignore_ascii_case("ghostex-session-host.exe")
    {
        return false;
    }
    let mut created: FILETIME = unsafe { std::mem::zeroed() };
    let mut exited = created;
    let mut kernel = created;
    let mut user = created;
    if unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) } == 0
    {
        return false;
    }
    let created_100ns =
        (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    let Ok(modified) = fs::metadata(endpoint_path)
        .and_then(|meta| meta.modified())
        .and_then(|time| {
            time.duration_since(UNIX_EPOCH)
                .map_err(std::io::Error::other)
        })
    else {
        return false;
    };
    let modified_100ns = modified.as_nanos() / 100 + 116_444_736_000_000_000;
    u128::from(created_100ns) <= modified_100ns
}

fn endpoint_json_path(directory: &Path, name: &str) -> PathBuf {
    let key = hex::encode(Sha256::digest(name.as_bytes()));
    directory.join(format!("{key}.json"))
}

/// Returns the verified live `wmx.exe` PID owning `name`'s registry record, or `None` if absent
/// or stale (PID dead, exited, reused by another image, or started after the record was written).
pub(super) fn endpoint_owner_pid(directory: &Path, name: &str) -> Option<u32> {
    let json_path = endpoint_json_path(directory, name);
    let bytes = fs::read(&json_path).ok()?;
    let endpoint: Endpoint = serde_json::from_slice(&bytes).ok()?;
    if endpoint.name != name {
        return None;
    }
    let pid = endpoint.pid?;
    endpoint_pid_alive(&json_path, pid).then_some(pid)
}

/// Whether `name` has a live `wmx.exe` owner according to its kernel lock or verified endpoint PID.
/// Never treats bare `.json` presence as live, and runs in-process without spawning `wmx.exe`.
pub(super) fn endpoint_owner_alive(directory: &Path, name: &str) -> bool {
    let json_path = endpoint_json_path(directory, name);
    if lock_held_at(&json_path.with_extension("lock")) {
        return true;
    }
    endpoint_owner_pid(directory, name).is_some()
}

/// Removes a confirmed-dead `.json` record (and its unlocked `.lock` sibling) while holding both
/// the per-session in-process start gate and the session's exclusive OS `.lock` file across
/// validation and removal, so no newly starting `wmx` host can publish a replacement `.json`
/// between re-verification and `remove_file`.
fn prune_dead_endpoint_files(json_path: &Path, dead_pid: u32, dead_token: &str) {
    let Some(key_hex) = json_path.file_stem().and_then(|stem| stem.to_str()) else {
        return;
    };
    let lock_path = json_path.with_extension("lock");
    let _ = super::launch::with_wmx_session_gate(key_hex, || {
        let Ok(lock_file) = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
        else {
            return;
        };
        if lock_file.try_lock().is_err() {
            return;
        }
        let still_dead = fs::read(json_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Endpoint>(&bytes).ok())
            .is_some_and(|current| {
                current.pid == Some(dead_pid)
                    && current.token == dead_token
                    && !endpoint_pid_alive(json_path, dead_pid)
            });
        if still_dead {
            let _ = fs::remove_file(json_path);
        }
        let json_gone = !json_path.exists();
        drop(lock_file);
        if json_gone {
            try_remove_unlocked_lock(&lock_path);
        }
    });
}

fn try_remove_unlocked_lock(lock_path: &Path) -> bool {
    let Ok(file) = OpenOptions::new().read(true).write(true).open(lock_path) else {
        return false;
    };
    if file.try_lock().is_err() {
        return false;
    }
    drop(file);
    // On Windows a concurrent `wmx start` that opened the lock file without FILE_SHARE_DELETE
    // causes remove_file to fail harmlessly with ERROR_SHARING_VIOLATION.
    fs::remove_file(lock_path).is_ok()
}

/// Prunes stale `.json` records whose host lock is free and PID is dead, plus orphaned unlocked
/// `.lock` files with no `.json` record, in `directory`. Serializes validation and removal under
/// both the per-session start gate and the session's exclusive `.lock` file so a concurrent host
/// startup can never lose its newly published `.json`.
pub(crate) fn prune_stale_session_files(directory: &Path) -> usize {
    let Ok(entries) = fs::read_dir(directory) else {
        return 0;
    };
    let mut json_paths = Vec::new();
    let mut lock_paths = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("json") => json_paths.push(path),
            Some("lock") => lock_paths.push(path),
            _ => {}
        }
    }
    let mut pruned = 0usize;
    for json_path in json_paths {
        let lock_path = json_path.with_extension("lock");
        if lock_held_at(&lock_path) {
            continue;
        }
        let probably_live = fs::read(&json_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Endpoint>(&bytes).ok())
            .is_some_and(|ep| {
                ep.pid
                    .is_some_and(|pid| endpoint_pid_alive(&json_path, pid))
            });
        if probably_live {
            continue;
        }
        let Some(key_hex) = json_path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let mut removed_json = false;
        let _ = super::launch::with_wmx_session_gate(key_hex, || {
            let Ok(lock_file) = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&lock_path)
            else {
                return;
            };
            if lock_file.try_lock().is_err() {
                return;
            }
            let is_live = fs::read(&json_path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Endpoint>(&bytes).ok())
                .is_some_and(|ep| {
                    ep.pid
                        .is_some_and(|pid| endpoint_pid_alive(&json_path, pid))
                });
            if !is_live && fs::remove_file(&json_path).is_ok() {
                removed_json = true;
            }
            let json_gone = !json_path.exists();
            drop(lock_file);
            if json_gone {
                try_remove_unlocked_lock(&lock_path);
            }
        });
        if removed_json {
            pruned += 1;
        }
    }
    for lock_path in lock_paths {
        if lock_path.with_extension("json").exists() {
            continue;
        }
        let Some(key_hex) = lock_path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let mut removed_lock = false;
        let _ = super::launch::with_wmx_session_gate(key_hex, || {
            if !lock_path.with_extension("json").exists() && try_remove_unlocked_lock(&lock_path) {
                removed_lock = true;
            }
        });
        if removed_lock {
            pruned += 1;
        }
    }
    pruned
}

enum Failure {
    /// What wmx would print to stderr before exiting 1.
    Message(String),
    /// The host did not answer within the command's time box.
    TimedOut,
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        if matches!(
            error.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        ) {
            Failure::TimedOut
        } else {
            Failure::Message(error.to_string())
        }
    }
}

/// The result `wmx <args>` would give, for the verbs that are one request to the session host; `None` for every other command, which still runs wmx.
pub(super) fn answer(
    args: &[String],
    session_directory: &str,
    options: &ZmxCommandOptions,
) -> Option<ZmxCommandResult> {
    let verb = args.first()?.as_str();
    let name = args.get(1)?.as_str();
    let timeout = Duration::from_millis(
        options
            .timeout_ms
            .unwrap_or(ZMX_LIFECYCLE_COMMAND_TIMEOUT_MS),
    );
    let directory = Path::new(session_directory);
    let ask = |operation: &str, data: Value| request(directory, name, operation, data, timeout);
    let outcome: Result<Vec<u8>, Failure> = match verb {
        "history" | "hi" => {
            let vt = args.iter().any(|arg| arg == "--vt");
            let scrollback = match args
                .iter()
                .position(|arg| arg == "--scrollback")
                .and_then(|index| args.get(index + 1))
            {
                Some(value) => value.parse::<u32>().ok()?,
                None => 10_000,
            };
            fetch_history(directory, name, vt, scrollback, timeout)
        }
        "grid" => ask("grid", Value::Null).map(|reply| format!("{reply}\n").into_bytes()),
        "exists" => ask("ping", Value::Null).map(|_| Vec::new()),
        "refresh" => ask("refresh", Value::Null).map(|_| Vec::new()),
        "resize" => {
            let rows = args.get(2)?.parse::<u16>().ok()?;
            let cols = args.get(3)?.parse::<u16>().ok()?;
            ask("resize", json!({"rows": rows, "cols": cols})).map(|_| Vec::new())
        }
        "refresh-if-stale" => {
            let rows = args.get(2)?.parse::<u16>().ok()?;
            let cols = args.get(3)?.parse::<u16>().ok()?;
            ask("refresh-if-stale", json!({"rows": rows, "cols": cols})).and_then(|reply| {
                let applied = reply["applied"]
                    .as_bool()
                    .ok_or_else(|| Failure::Message("Missing refresh acknowledgement".into()))?;
                Ok(format!(
                    "refresh-if-stale {}\n",
                    if applied { "applied" } else { "skipped" }
                )
                .into_bytes())
            })
        }
        "prompt-editor-capability" => ask("prompt-editor-capability", Value::Null).map(|reply| {
            format!("{}\n", reply["capability"].as_str().unwrap_or("editor")).into_bytes()
        }),
        _ => return None,
    };
    Some(command_result(outcome, options, timeout))
}

/// Reads one session's raw history bytes directly from its wmx host without head truncation, so
/// `screen_capture.rs` can keep the newest 256 KiB tail the way Unix captures do.
pub(super) fn read_screen_capture(
    session_directory: &str,
    name: &str,
    vt: bool,
    scrollback: u32,
) -> Result<Vec<u8>, String> {
    let timeout = Duration::from_millis(ZMX_LIFECYCLE_COMMAND_TIMEOUT_MS);
    fetch_history(Path::new(session_directory), name, vt, scrollback, timeout).map_err(|failure| {
        match failure {
            Failure::Message(message) => message,
            Failure::TimedOut => format!(
                "zmx lifecycle command timed out after {}ms",
                timeout.as_millis()
            ),
        }
    })
}

fn fetch_history(
    directory: &Path,
    name: &str,
    vt: bool,
    scrollback: u32,
    timeout: Duration,
) -> Result<Vec<u8>, Failure> {
    request(
        directory,
        name,
        "history",
        json!({"vt": vt, "scrollback": scrollback}),
        timeout,
    )
    .and_then(|reply| {
        if vt {
            let output = reply["output"]
                .as_str()
                .ok_or_else(|| Failure::Message("Missing terminal snapshot".into()))?;
            STANDARD
                .decode(output)
                .map_err(|error| Failure::Message(error.to_string()))
        } else {
            reply["text"]
                .as_str()
                .map(|text| text.as_bytes().to_vec())
                .ok_or_else(|| Failure::Message("Missing terminal text".into()))
        }
    })
}

/// Shapes an answer the way `run_zsh_script_blocking` shapes a finished wmx command: trimmed output, exit 124 on a timeout, and the head of an oversized stdout with exit 125.
fn command_result(
    outcome: Result<Vec<u8>, Failure>,
    options: &ZmxCommandOptions,
    timeout: Duration,
) -> ZmxCommandResult {
    match outcome {
        Ok(mut stdout) => {
            let limit = options
                .stdout_limit_bytes
                .unwrap_or(GXSERVER_ZMX_COMMAND_STDOUT_LIMIT_BYTES);
            let truncated = stdout.len() > limit;
            stdout.truncate(limit);
            ZmxCommandResult {
                exit_code: if truncated { 125 } else { 0 },
                stderr: if truncated {
                    format!("zmx command stdout exceeded {limit} bytes")
                } else {
                    String::new()
                },
                stdout: String::from_utf8_lossy(&stdout).trim().to_string(),
                stdout_truncated: truncated,
            }
        }
        Err(Failure::Message(message)) => ZmxCommandResult {
            exit_code: 1,
            stderr: message.trim().to_string(),
            stdout: String::new(),
            stdout_truncated: false,
        },
        Err(Failure::TimedOut) => ZmxCommandResult {
            exit_code: 124,
            stderr: format!(
                "zmx lifecycle command timed out after {}ms",
                timeout.as_millis()
            ),
            stdout: String::new(),
            stdout_truncated: false,
        },
    }
}

/// `client::request` in wmx: one frame out, one frame back, an `error` field as the failure.
///
/// CDXC:PlatformSupport 2026-12-14 WHY:
/// A stale `<key>.json` whose `wmx.exe` exited or rebooted left gxserver calling
/// `TcpStream::connect_timeout` on a dead loopback port, stalling 515-2,000 ms per call in
/// Windows TCP SYN retries and piling up `SynSent` sockets. Verify the session lock or recorded
/// `wmx.exe` PID/image/creation time in-process BEFORE connecting, and prune confirmed-dead files.
fn request(
    directory: &Path,
    name: &str,
    operation: &str,
    data: Value,
    timeout: Duration,
) -> Result<Value, Failure> {
    let (json_path, endpoint) = endpoint(directory, name)?;
    if !lock_held_at(&json_path.with_extension("lock")) {
        if let Some(pid) = endpoint.pid {
            if !endpoint_pid_alive(&json_path, pid) {
                prune_dead_endpoint_files(&json_path, pid, &endpoint.token);
                return Err(Failure::Message("Session host is not running".into()));
            }
        }
    }
    request_endpoint(&endpoint, operation, data, timeout)
}

fn request_endpoint(
    endpoint: &Endpoint,
    operation: &str,
    data: Value,
    timeout: Duration,
) -> Result<Value, Failure> {
    let address = SocketAddr::from(([127, 0, 0, 1], endpoint.port));
    let stream = connect(&address, CONNECT_TIMEOUT.min(timeout))?;
    stream.set_read_timeout(Some(READ_TIMEOUT.min(timeout)))?;
    stream.set_write_timeout(Some(READ_TIMEOUT.min(timeout)))?;
    stream.set_nodelay(true)?;
    let mut frame = serde_json::to_vec(&json!({
        "token": endpoint.token,
        "operation": operation,
        "data": data,
    }))
    .map_err(|error| Failure::Message(error.to_string()))?;
    frame.push(b'\n');
    (&stream).write_all(&frame)?;
    (&stream).flush()?;
    let reply = read_frame(&mut BufReader::new(&stream))?;
    if let Some(message) = reply.get("error").and_then(Value::as_str) {
        return Err(Failure::Message(message.to_string()));
    }
    Ok(reply)
}

/// In-process equivalent of `wmx list`: scans `directory` for live session records, prunes
/// confirmed-dead records whose lock is free, and pings live candidates (in parallel when
/// multiple exist) without spawning `wmx.exe` or `conhost.exe`.
pub(super) fn list_live_endpoints(directory: &Path) -> Result<Vec<Endpoint>, String> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(endpoint) = serde_json::from_slice::<Endpoint>(&bytes) else {
            continue;
        };
        if endpoint.protocol != 1 || endpoint.name.is_empty() {
            continue;
        }
        let lock_path = path.with_extension("lock");
        if !lock_held_at(&lock_path) {
            if let Some(pid) = endpoint.pid {
                if !endpoint_pid_alive(&path, pid) {
                    prune_dead_endpoint_files(&path, pid, &endpoint.token);
                    continue;
                }
            }
        }
        candidates.push(endpoint);
    }
    if candidates.len() <= 1 {
        candidates.retain(|ep| request_endpoint(ep, "ping", Value::Null, CONNECT_TIMEOUT).is_ok());
        return Ok(candidates);
    }
    let live = std::thread::scope(|scope| {
        let handles: Vec<_> = candidates
            .into_iter()
            .map(|ep| {
                scope.spawn(move || {
                    request_endpoint(&ep, "ping", Value::Null, CONNECT_TIMEOUT)
                        .is_ok()
                        .then_some(ep)
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok().flatten())
            .collect::<Vec<_>>()
    });
    Ok(live)
}

/// In-process equivalent of `wmx process-snapshot`: lists live session hosts via
/// `list_live_endpoints` and walks only their descendant process trees with `ProcessTable`
/// (preserving the Windows PID-reuse creation-time guard) and `NtQueryInformationProcess`,
/// avoiding spawning `wmx.exe` + `conhost.exe` every few seconds and avoiding scanning unrelated
/// OS processes.
///
/// Returns `(snapshot_text, whole)`, where `whole` is `false` if a live session tree had more than
/// `MAX_SNAPSHOT_PROCESSES` unique processes so callers never treat a truncated tree as complete.
pub(super) fn windows_process_snapshot(directory: &Path) -> Result<(String, bool), String> {
    use crate::agent_hooks::nested_agent::ProcessTable;
    use crate::agent_hooks::wmx_pane::Process;
    use std::collections::{HashSet, VecDeque};

    const MAX_SNAPSHOT_PROCESSES: usize = 4096;

    let sessions = list_live_endpoints(directory)?;
    let mut output = String::from("__GHOSTEX_ZMX_LIST__\n");
    let mut root_pids = Vec::new();
    for session in &sessions {
        if let Some(shell_pid) = session.shell_pid.filter(|pid| *pid > 0) {
            output.push_str(&format!("name={} pid={shell_pid}\n", session.name));
            root_pids.push(shell_pid);
        }
    }
    output.push_str("__GHOSTEX_PS__\n");
    if root_pids.is_empty() {
        return Ok((output, true));
    }

    let table = ProcessTable::read();
    if table.executable_stem(std::process::id()).is_none() {
        return Err("CreateToolhelp32Snapshot returned an unreadable process table".to_string());
    }

    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();
    for root in root_pids {
        if table.executable_stem(root).is_some() {
            queue.push_back((root, 0_u32));
        }
    }
    let mut emitted = 0usize;
    let mut truncated = false;
    while let Some((pid, parent)) = queue.pop_front() {
        if !seen.insert(pid) {
            continue;
        }
        if emitted >= MAX_SNAPSHOT_PROCESSES {
            truncated = true;
            break;
        }
        let command = Process::open(pid)
            .and_then(|process| process.command_line())
            .map(|line| line.replace(['\r', '\n'], " "))
            .unwrap_or_default();
        output.push_str(&format!("{pid} {parent} ?? {command}\n"));
        emitted += 1;
        for child in table.recorded_children(pid) {
            if table.parent(child) == Some(pid) {
                queue.push_back((child, pid));
            }
        }
    }
    Ok((output, !truncated))
}

/// CDXC:PlatformSupport 2026-11-05 WHY: A failed connect is a missing session host (exit 1, what `wmx.exe` prints for it), never a timeout. Windows refuses a loopback connect to a closed port only after about 2s of SYN retries, so the 2s connect limit fires first with `TimedOut`; mapped to exit 124 that made every session whose host died while its registry record stayed (a reboot) probe as "unknown", which is never woken, so it could not be opened or sent to (observed 2026-11-05 on four sessions). A host that accepts but does not answer still times out as "unknown", so a busy live session is never restarted.
fn connect(address: &SocketAddr, timeout: Duration) -> Result<TcpStream, Failure> {
    TcpStream::connect_timeout(address, timeout)
        .map_err(|error| Failure::Message(error.to_string()))
}

/// `protocol::endpoint` in wmx: the record is `<directory>\<sha256(name)>.json`.
fn endpoint(directory: &Path, name: &str) -> Result<(PathBuf, Endpoint), Failure> {
    let json_path = endpoint_json_path(directory, name);
    let bytes = std::fs::read(&json_path).map_err(|error| Failure::Message(error.to_string()))?;
    let endpoint: Endpoint =
        serde_json::from_slice(&bytes).map_err(|error| Failure::Message(error.to_string()))?;
    if endpoint.protocol != 1 {
        return Err(Failure::Message(
            "This native session uses an unsupported protocol version".into(),
        ));
    }
    if endpoint.name != name {
        return Err(Failure::Message(
            "Session endpoint identity does not match".into(),
        ));
    }
    Ok((json_path, endpoint))
}

/// `protocol::read_frame` in wmx: one newline-terminated JSON value of at most `MAX_FRAME` bytes.
fn read_frame(reader: &mut impl BufRead) -> Result<Value, Failure> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Err(Failure::Message("Session connection closed".into()));
        }
        let count = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|index| index + 1)
            .unwrap_or(available.len());
        if bytes.len() + count > MAX_FRAME {
            return Err(Failure::Message(
                "Session message exceeds its size limit".into(),
            ));
        }
        bytes.extend_from_slice(&available[..count]);
        reader.consume(count);
        if bytes.last() == Some(&b'\n') {
            break;
        }
    }
    serde_json::from_slice(&bytes).map_err(|_| Failure::Message("Invalid session message".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A stand-in session host: holds its session lock, writes the registry record, answers one
    /// request with `reply`, and returns what it was asked.
    fn host(directory: &Path, name: &str, reply: Value) -> std::thread::JoinHandle<Value> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let key = hex::encode(Sha256::digest(name.as_bytes()));
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join(format!("{key}.lock")))
            .unwrap();
        lock.try_lock().unwrap();
        std::fs::write(
            directory.join(format!("{key}.json")),
            json!({"protocol": 1, "name": name, "port": port, "token": "secret", "pid": 1, "shell_pid": 2}).to_string(),
        )
        .unwrap();
        std::thread::spawn(move || {
            let _lock = lock;
            let (stream, _) = listener.accept().unwrap();
            let request = read_frame(&mut BufReader::new(&stream)).ok().unwrap();
            (&stream)
                .write_all(format!("{reply}\n").as_bytes())
                .unwrap();
            request
        })
    }

    fn args(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn history_asks_the_host_and_prints_its_text() {
        let directory = tempfile::tempdir().unwrap();
        let asked = host(
            directory.path(),
            "S1-P1-G1",
            json!({"text": "  line one\nline two\n"}),
        );
        let result = answer(
            &args("history S1-P1-G1 --scrollback 512"),
            &directory.path().to_string_lossy(),
            &ZmxCommandOptions::default(),
        )
        .unwrap();
        let request = asked.join().unwrap();
        assert_eq!(request["token"], "secret");
        assert_eq!(request["operation"], "history");
        assert_eq!(request["data"], json!({"vt": false, "scrollback": 512}));
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout, "line one\nline two");
    }

    #[test]
    fn vt_history_decodes_the_snapshot_and_keeps_the_head_at_the_limit() {
        let directory = tempfile::tempdir().unwrap();
        let output = STANDARD.encode(b"\x1b[1mbold\x1b[0m and more");
        let _asked = host(directory.path(), "S1-P1-G2", json!({"output": output}));
        let result = answer(
            &args("history S1-P1-G2 --scrollback 512 --vt"),
            &directory.path().to_string_lossy(),
            &ZmxCommandOptions {
                allow_stdout_truncation: true,
                stdout_limit_bytes: Some(12),
                ..ZmxCommandOptions::default()
            },
        )
        .unwrap();
        assert_eq!(result.exit_code, 125);
        assert!(result.stdout_truncated);
        assert_eq!(result.stdout, "\x1b[1mbold\x1b[0m");
    }

    #[test]
    fn a_host_error_and_a_missing_session_exit_one() {
        let directory = tempfile::tempdir().unwrap();
        let _asked = host(
            directory.path(),
            "S1-P1-G3",
            json!({"error": "Unknown session operation"}),
        );
        let failed = answer(
            &args("grid S1-P1-G3"),
            &directory.path().to_string_lossy(),
            &ZmxCommandOptions::default(),
        )
        .unwrap();
        assert_eq!(failed.exit_code, 1);
        assert_eq!(failed.stderr, "Unknown session operation");
        let missing = answer(
            &args("exists S1-P1-G4"),
            &directory.path().to_string_lossy(),
            &ZmxCommandOptions::default(),
        )
        .unwrap();
        assert_eq!(missing.exit_code, 1);
    }

    #[test]
    fn commands_that_are_not_one_request_still_run_wmx() {
        for command in [
            "send S1-P1-G1",
            "kill S1-P1-G1",
            "list --short",
            "start-encoded abc",
        ] {
            assert!(answer(&args(command), "unused", &ZmxCommandOptions::default()).is_none());
        }
    }
}
