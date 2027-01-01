//! Cross-platform host lock-screen detection and verified lock-on-end execution.
//!
//! Viewers see a clean locked state instead of a black/frozen frame, screen calls are refused while
//! the screen is locked (`endpoint/access.rs` says whose), and a lock-on-end request only reports
//! `Locked` after `is_screen_locked()` actually observes the locked state.

use std::time::{Duration, Instant};

use ghostex_gx_protocol::remote_screen::RemoteScreenLockStatus;

/// How long [`lock_screen_and_verify`] polls [`is_screen_locked`] after invoking the OS lock API.
const LOCK_VERIFY_TIMEOUT: Duration = Duration::from_secs(3);
const LOCK_VERIFY_POLL: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LockResult {
    pub(crate) status: RemoteScreenLockStatus,
    pub(crate) locked: bool,
    pub(crate) error: Option<String>,
}

/// Returns `true` when this computer's interactive session is currently locked (or, on Windows,
/// switched to the Winlogon/UAC secure desktop).
pub(crate) fn is_screen_locked() -> bool {
    #[cfg(test)]
    if let Some(forced) = test_locked_override() {
        return forced;
    }
    #[cfg(target_os = "linux")]
    {
        linux_screen_locked()
    }
    #[cfg(target_os = "macos")]
    {
        macos_screen_locked()
    }
    #[cfg(windows)]
    {
        windows_screen_locked()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        false
    }
}

/// [`is_screen_locked`] from async code: on Linux it runs a guaranteed-fresh check (bypassing
/// cached `/proc` snapshots and negative discovery caches) because callers like
/// `remote_screen::endpoint::agent` use it as an access-control gate.
pub(crate) async fn is_screen_locked_off_thread() -> bool {
    #[cfg(test)]
    if let Some(forced) = test_locked_override() {
        return forced;
    }
    tokio::task::spawn_blocking(is_screen_locked_fresh)
        .await
        .unwrap_or(false)
}

#[cfg(test)]
thread_local! {
    static TEST_LOCKED_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn test_locked_override() -> Option<bool> {
    if let Some(forced) = TEST_LOCKED_OVERRIDE.with(std::cell::Cell::get) {
        return Some(forced);
    }
    match std::env::var("GX_TEST_SCREEN_LOCKED").ok().as_deref() {
        Some("1" | "true") => Some(true),
        Some("0" | "false") => Some(false),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) struct TestLockOverrideGuard {
    previous: Option<bool>,
}

#[cfg(test)]
impl Drop for TestLockOverrideGuard {
    fn drop(&mut self) {
        TEST_LOCKED_OVERRIDE.with(|cell| cell.set(self.previous));
    }
}

/// Overrides [`is_screen_locked`] on the current test thread until the returned guard drops, so
/// unit tests stay deterministic whether the developer's machine is currently locked or unlocked.
#[cfg(test)]
pub(crate) fn set_test_locked_override(locked: bool) -> TestLockOverrideGuard {
    let previous = TEST_LOCKED_OVERRIDE.with(|cell| cell.replace(Some(locked)));
    TestLockOverrideGuard { previous }
}

/// Locks this computer's screen and waits up to [`LOCK_VERIFY_TIMEOUT`] for [`is_screen_locked`]
/// to confirm that the screen actually locked. Blocking: run via `spawn_blocking`.
pub(crate) fn lock_screen_and_verify() -> LockResult {
    if crate::config::is_test_server() {
        return LockResult {
            status: RemoteScreenLockStatus::Failed,
            locked: false,
            error: Some("A test server never locks the screen of whoever runs it.".to_string()),
        };
    }
    // On Windows an administrator prompt or a screen saver also reads as locked, so the lock is
    // always asked for there and the reading only confirms it.
    #[cfg(windows)]
    if let Err(error) = windows_lock_screen() {
        return LockResult {
            status: RemoteScreenLockStatus::Failed,
            locked: false,
            error: Some(error),
        };
    }
    lock_and_verify_with(
        trigger_os_lock,
        is_screen_locked_fresh,
        LOCK_VERIFY_TIMEOUT,
        LOCK_VERIFY_POLL,
    )
}

/// Guaranteed-fresh lock check used by [`lock_screen_and_verify`] so lock confirmation on Linux
/// never waits on a cached `/proc` snapshot.
fn is_screen_locked_fresh() -> bool {
    #[cfg(test)]
    if let Some(forced) = test_locked_override() {
        return forced;
    }
    #[cfg(target_os = "linux")]
    {
        linux::locked(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        is_screen_locked()
    }
}

fn lock_and_verify_with<T, C>(
    trigger: T,
    mut check_locked: C,
    timeout: Duration,
    poll: Duration,
) -> LockResult
where
    T: FnOnce() -> Result<(), String>,
    C: FnMut() -> bool,
{
    if check_locked() {
        return LockResult {
            status: RemoteScreenLockStatus::AlreadyLocked,
            locked: true,
            error: None,
        };
    }
    if let Err(err) = trigger() {
        if check_locked() {
            return LockResult {
                status: RemoteScreenLockStatus::Locked,
                locked: true,
                error: None,
            };
        }
        return LockResult {
            status: RemoteScreenLockStatus::Failed,
            locked: false,
            error: Some(err),
        };
    }
    let deadline = Instant::now() + timeout;
    loop {
        if check_locked() {
            return LockResult {
                status: RemoteScreenLockStatus::Locked,
                locked: true,
                error: None,
            };
        }
        let now = Instant::now();
        if now >= deadline {
            return LockResult {
                status: RemoteScreenLockStatus::Unknown,
                locked: false,
                error: Some(
                    "Lock was requested, but this computer did not confirm it is locked."
                        .to_string(),
                ),
            };
        }
        std::thread::sleep(poll.min(deadline - now));
    }
}

fn trigger_os_lock() -> Result<(), String> {
    // A test must never lock the screen of whoever runs it.
    if cfg!(test) {
        return Err("Tests never lock the screen.".to_string());
    }
    #[cfg(target_os = "macos")]
    {
        macos_lock_screen()
    }
    #[cfg(target_os = "linux")]
    {
        linux_lock_screen()
    }
    #[cfg(windows)]
    {
        windows_lock_screen()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Err("Locking the screen is not supported on this platform.".to_string())
    }
}

#[cfg(target_os = "linux")]
fn linux_screen_locked() -> bool {
    linux::locked(true)
}

#[cfg(target_os = "linux")]
fn linux_lock_screen() -> Result<(), String> {
    linux::lock()
}

/// CDXC:RemoteScreen 2026-12-23 WHY: gxserver's own `XDG_SESSION_ID` is often not the desktop's (it may have been started over SSH or outlive a login), and `loginctl lock-session` answers success although nothing listens for it: on Omarchy the screen stayed open while Ghostex said it had asked for the lock. So the graphical login session is looked up, a lock counts only when it is seen, and the desktop's own locker runs when logind's request changed nothing.
/// logind's `LockedHint` is set by GNOME and KDE only; elsewhere a running lock program says it, and on Hyprland the compositor (Omarchy's lock has no process of its own).
#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CStr, CString};
    use std::io::{Read as _, Write as _};
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::io::FromRawFd as _;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant, SystemTime};

    use crate::platform::linux_desktop_env::{get, systemd_user_environment};
    use crate::platform::process::{background_command, run_bounded, Keep, RunLimits};

    const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
    const IPC_TIMEOUT: Duration = Duration::from_secs(1);
    /// How long logind's request may take to lock before the desktop's own locker is run.
    const LOGIND_WAIT: Duration = Duration::from_millis(1200);
    /// How long to cache negative desktop/D-Bus discovery (e.g. headless/non-Hyprland host) or a
    /// resolved logind display session path before re-checking.
    const DISCOVERY_CACHE_TTL: Duration = Duration::from_secs(30);
    const MAX_HYPR_MONITORS_BYTES: u64 = 256 * 1024;

    const LOCK_PROGRAMS: &[&str] = &[
        "hyprlock",
        "swaylock",
        "gtklock",
        "waylock",
        "i3lock",
        "xsecurelock",
        "kscreenlocker_g",
    ];

    /// The lockers a desktop without a logind listener comes with, most specific first.
    const LOCKERS: &[&[&str]] = &[
        &["omarchy-system-lock"],
        &["hyprlock"],
        &["swaylock", "-f"],
        &["xdg-screensaver", "lock"],
    ];

    type Environment = Vec<(String, String)>;

    /// Last PID observed running a known lock program, checked in one `/proc/<pid>` read before
    /// scanning the rest of `/proc`.
    static LAST_LOCK_PID: AtomicU32 = AtomicU32::new(0);

    fn answer(mut command: Command, environment: &Environment) -> Option<String> {
        command.envs(environment.iter().map(|(key, value)| (key, value)));
        let limits = RunLimits {
            timeout: COMMAND_TIMEOUT,
            stdin: None,
            stdout: Keep::Head(256 * 1024),
            stderr: Keep::Head(0),
        };
        run_bounded(command, limits)
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .filter(|text| !text.is_empty())
    }

    fn runtime_dir() -> PathBuf {
        std::env::var_os("XDG_RUNTIME_DIR").map_or_else(
            || {
                PathBuf::from(format!(
                    "/run/user/{}",
                    crate::proc_snapshot_linux::current_uid()
                ))
            },
            PathBuf::from,
        )
    }

    /// The user's graphical login session (used by the one-shot `lock()` path).
    fn desktop_session(environment: &Environment) -> Option<String> {
        let uid = crate::proc_snapshot_linux::current_uid().to_string();
        let mut command = background_command("loginctl");
        command.args(["show-user", &uid, "-p", "Display", "--value"]);
        answer(command, &Vec::new())
            .or_else(|| get(environment, "XDG_SESSION_ID").map(str::to_string))
            .or_else(|| std::env::var("XDG_SESSION_ID").ok())
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
    }

    struct DirGuard(*mut libc::DIR);

    impl Drop for DirGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    libc::closedir(self.0);
                }
            }
        }
    }

    fn read_pid_comm_if_owned(proc_fd: libc::c_int, pid_bytes: &[u8], uid: u32) -> Option<bool> {
        // Stack buffer for `<pid>\0` and `<pid>/comm\0` (PID <= 10 digits).
        if pid_bytes.is_empty() || pid_bytes.len() > 12 {
            return None;
        }
        let mut name_buf = [0u8; 24];
        name_buf[..pid_bytes.len()].copy_from_slice(pid_bytes);
        name_buf[pid_bytes.len()] = 0;

        let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::fstatat(
                proc_fd,
                name_buf.as_ptr().cast::<libc::c_char>(),
                &mut stat_buf,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc != 0 || stat_buf.st_uid != uid {
            return Some(false);
        }

        const SUFFIX: &[u8] = b"/comm\0";
        name_buf[pid_bytes.len()..pid_bytes.len() + SUFFIX.len()].copy_from_slice(SUFFIX);
        let fd = unsafe {
            libc::openat(
                proc_fd,
                name_buf.as_ptr().cast::<libc::c_char>(),
                libc::O_RDONLY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Some(false);
        }
        let mut comm_buf = [0u8; 32];
        let n = unsafe {
            libc::read(
                fd,
                comm_buf.as_mut_ptr().cast::<libc::c_void>(),
                comm_buf.len(),
            )
        };
        unsafe {
            libc::close(fd);
        }
        if n <= 0 {
            return Some(false);
        }
        let comm = std::str::from_utf8(&comm_buf[..n as usize]).ok()?.trim();
        Some(LOCK_PROGRAMS.contains(&comm))
    }

    fn last_lock_pid_running(uid: u32) -> bool {
        let pid = LAST_LOCK_PID.load(Ordering::Relaxed);
        if pid == 0 {
            return false;
        }
        let Ok(proc_c) = CString::new("/proc") else {
            return false;
        };
        let proc_fd = unsafe {
            libc::open(
                proc_c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if proc_fd < 0 {
            return false;
        }
        let pid_str = pid.to_string();
        let matched = read_pid_comm_if_owned(proc_fd, pid_str.as_bytes(), uid) == Some(true);
        unsafe {
            libc::close(proc_fd);
        }
        if !matched {
            LAST_LOCK_PID.store(0, Ordering::Relaxed);
        }
        matched
    }

    /// Checks whether any known screen-locker program owned by this user is running.
    /// Reuses the shared `proc_snapshot_linux` table when already fresh (0 syscalls), otherwise
    /// performs a zero-allocation UID-filtered `/proc` scan that skips all non-user processes
    /// before opening `/proc/<pid>/comm`.
    fn lock_program_runs(allow_cached_proc_snapshot: bool) -> bool {
        let uid = crate::proc_snapshot_linux::current_uid();
        if last_lock_pid_running(uid) {
            return true;
        }
        if allow_cached_proc_snapshot {
            if let Some(snapshot) = crate::proc_snapshot_linux::snapshot_if_fresh() {
                for entry in snapshot.entries().values() {
                    if entry.uid == Some(uid) && LOCK_PROGRAMS.contains(&entry.stat.name.as_str()) {
                        LAST_LOCK_PID.store(entry.pid, Ordering::Relaxed);
                        return true;
                    }
                }
                return false;
            }
        }
        let Ok(proc_c) = CString::new("/proc") else {
            return false;
        };
        let dir = unsafe { libc::opendir(proc_c.as_ptr()) };
        if dir.is_null() {
            return false;
        }
        let _guard = DirGuard(dir);
        let proc_fd = unsafe { libc::dirfd(dir) };
        if proc_fd < 0 {
            return false;
        }
        loop {
            let entry = unsafe { libc::readdir(dir) };
            if entry.is_null() {
                break;
            }
            let name_bytes = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name_bytes.is_empty() || !name_bytes.iter().all(|b| b.is_ascii_digit()) {
                continue;
            }
            if read_pid_comm_if_owned(proc_fd, name_bytes, uid) == Some(true) {
                if let Ok(pid) = std::str::from_utf8(name_bytes)
                    .ok()
                    .and_then(|s| s.parse::<u32>().ok())
                    .ok_or(())
                {
                    LAST_LOCK_PID.store(pid, Ordering::Relaxed);
                }
                return true;
            }
        }
        false
    }

    pub(super) fn parse_hyprland_monitors_locked(text: &str) -> bool {
        serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .is_some_and(|monitors| {
                monitors.as_array().is_some_and(|monitors| {
                    monitors.iter().any(|monitor| {
                        monitor["solitaryBlockedBy"]
                            .as_array()
                            .is_some_and(|reasons| reasons.iter().any(|reason| reason == "LOCK"))
                    })
                })
            })
    }

    fn connect_unix_with_timeout(
        socket_path: &Path,
        timeout: Duration,
    ) -> Result<UnixStream, std::io::Error> {
        let path_bytes = socket_path.as_os_str().as_bytes();
        let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        if path_bytes.is_empty()
            || path_bytes.contains(&0)
            || path_bytes.len() >= addr.sun_path.len()
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid unix socket path",
            ));
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                path_bytes.as_ptr().cast::<libc::c_char>(),
                addr.sun_path.as_mut_ptr(),
                path_bytes.len(),
            );
        }
        let fd = unsafe {
            libc::socket(
                libc::AF_UNIX,
                libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                0,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        struct FdGuard(libc::c_int);
        impl Drop for FdGuard {
            fn drop(&mut self) {
                if self.0 >= 0 {
                    unsafe {
                        libc::close(self.0);
                    }
                }
            }
        }
        let mut guard = FdGuard(fd);
        let addr_len = (std::mem::offset_of!(libc::sockaddr_un, sun_path) + path_bytes.len() + 1)
            as libc::socklen_t;
        let rc = unsafe {
            libc::connect(
                guard.0,
                (&addr as *const libc::sockaddr_un).cast::<libc::sockaddr>(),
                addr_len,
            )
        };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            let raw = err.raw_os_error();
            if raw != Some(libc::EINPROGRESS) && raw != Some(libc::EAGAIN) {
                return Err(err);
            }
            let deadline = Instant::now() + timeout;
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "unix socket connect timed out",
                    ));
                }
                let mut pfd = libc::pollfd {
                    fd: guard.0,
                    events: libc::POLLOUT,
                    revents: 0,
                };
                let wait_ms = remaining.as_millis().min(i32::MAX as u128).max(1) as libc::c_int;
                let ready = unsafe { libc::poll(&mut pfd, 1, wait_ms) };
                if ready < 0 {
                    let poll_err = std::io::Error::last_os_error();
                    if poll_err.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(poll_err);
                }
                if ready == 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "unix socket connect timed out",
                    ));
                }
                let mut so_error: libc::c_int = 0;
                let mut so_len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
                let opt_rc = unsafe {
                    libc::getsockopt(
                        guard.0,
                        libc::SOL_SOCKET,
                        libc::SO_ERROR,
                        (&mut so_error as *mut libc::c_int).cast::<libc::c_void>(),
                        &mut so_len,
                    )
                };
                if opt_rc != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if so_error != 0 {
                    return Err(std::io::Error::from_raw_os_error(so_error));
                }
                break;
            }
        }
        let flags = unsafe { libc::fcntl(guard.0, libc::F_GETFL) };
        if flags < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if unsafe { libc::fcntl(guard.0, libc::F_SETFL, flags & !libc::O_NONBLOCK) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let raw_fd = guard.0;
        guard.0 = -1;
        Ok(unsafe { UnixStream::from_raw_fd(raw_fd) })
    }

    pub(super) fn query_hyprland_socket_locked(socket_path: &Path) -> Result<bool, std::io::Error> {
        let mut socket = connect_unix_with_timeout(socket_path, IPC_TIMEOUT)?;
        let _ = socket.set_read_timeout(Some(IPC_TIMEOUT));
        let _ = socket.set_write_timeout(Some(IPC_TIMEOUT));
        socket.write_all(b"j/monitors")?;
        let mut text = String::new();
        socket
            .take(MAX_HYPR_MONITORS_BYTES)
            .read_to_string(&mut text)?;
        Ok(parse_hyprland_monitors_locked(&text))
    }

    #[derive(Default)]
    struct HyprSocketCache {
        /// `Some(Some(path))` = live socket, `Some(None)` = no Hyprland socket present.
        socket: Option<Option<PathBuf>>,
        checked_at: Option<Instant>,
    }

    fn hypr_cache() -> &'static Mutex<HyprSocketCache> {
        static CACHE: OnceLock<Mutex<HyprSocketCache>> = OnceLock::new();
        CACHE.get_or_init(Default::default)
    }

    fn discover_hyprland_socket() -> Option<PathBuf> {
        let folder = runtime_dir().join("hypr");
        if let Some(sig) = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE") {
            let sig_str = sig.to_string_lossy();
            if !sig_str.is_empty() && !sig_str.contains('/') && sig_str != "." && sig_str != ".." {
                let candidate = folder.join(&sig).join(".socket.sock");
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
        let candidates: Vec<PathBuf> = std::fs::read_dir(&folder)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let sock = entry.path().join(".socket.sock");
                sock.exists().then_some(sock)
            })
            .collect();
        if candidates.is_empty() {
            return None;
        }
        if candidates.len() == 1 {
            return candidates.into_iter().next();
        }
        // Multiple Hyprland sockets exist without `HYPRLAND_INSTANCE_SIGNATURE` in gxserver's own
        // env: bind lock evidence to the instance selected by the systemd user environment rather
        // than guessing by mtime.
        let env = systemd_user_environment()?;
        let sig = get(&env, "HYPRLAND_INSTANCE_SIGNATURE")?;
        if sig.contains('/') || sig == "." || sig == ".." {
            return None;
        }
        let candidate = folder.join(sig).join(".socket.sock");
        candidate.exists().then_some(candidate)
    }

    /// Hyprland names the session lock among the reasons a monitor can't show one window alone.
    /// Talks directly to `$XDG_RUNTIME_DIR/hypr/<instance>/.socket.sock` (`j/monitors`) with zero
    /// subprocess spawns.
    fn hyprland_locked(force_fresh: bool) -> bool {
        let cached = {
            let mut guard = hypr_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let fresh = !force_fresh
                && guard
                    .checked_at
                    .is_some_and(|at| at.elapsed() < DISCOVERY_CACHE_TTL);
            match (&guard.socket, fresh) {
                (Some(Some(path)), true) => Some(path.clone()),
                (Some(None), true) => return false,
                _ => {
                    let found = discover_hyprland_socket();
                    guard.socket = Some(found.clone());
                    guard.checked_at = Some(Instant::now());
                    found
                }
            }
        };
        let Some(socket_path) = cached else {
            return false;
        };
        match query_hyprland_socket_locked(&socket_path) {
            Ok(locked) => locked,
            Err(_) => {
                // Hyprland may have restarted with a new instance signature; refresh once.
                let refreshed = discover_hyprland_socket();
                {
                    let mut guard = hypr_cache()
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.socket = Some(refreshed.clone());
                    guard.checked_at = Some(Instant::now());
                }
                match refreshed {
                    Some(next) if next != socket_path => {
                        query_hyprland_socket_locked(&next).unwrap_or(false)
                    }
                    _ => false,
                }
            }
        }
    }

    struct CachedLogindSession {
        object_path: Option<zbus::zvariant::OwnedObjectPath>,
        resolved_at: Instant,
        user_state_mtime: Option<SystemTime>,
    }

    #[derive(Default)]
    struct LogindClient {
        bus: Option<zbus::blocking::Connection>,
        bus_retry_after: Option<Instant>,
        session: Option<CachedLogindSession>,
    }

    fn logind_client() -> &'static Mutex<LogindClient> {
        static CLIENT: OnceLock<Mutex<LogindClient>> = OnceLock::new();
        CLIENT.get_or_init(Default::default)
    }

    fn systemd_user_state_mtime(uid: u32) -> Option<SystemTime> {
        std::fs::metadata(format!("/run/systemd/users/{uid}"))
            .ok()?
            .modified()
            .ok()
    }

    fn resolve_logind_session_path(
        bus: &zbus::blocking::Connection,
    ) -> Result<Option<zbus::zvariant::OwnedObjectPath>, zbus::Error> {
        let display_reply = bus.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/user/self",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.User", "Display"),
        );
        let display_err = match display_reply {
            Ok(reply) => {
                let owned = reply.body().deserialize::<zbus::zvariant::OwnedValue>()?;
                if let Ok(structure) = zbus::zvariant::Structure::try_from(owned) {
                    let fields = structure.into_fields();
                    if fields.len() == 2 {
                        let id = match &fields[0] {
                            zbus::zvariant::Value::Str(s) => s.as_str().trim(),
                            _ => "",
                        };
                        if !id.is_empty() {
                            if let zbus::zvariant::Value::ObjectPath(path) = &fields[1] {
                                if let Ok(owned_path) =
                                    zbus::zvariant::OwnedObjectPath::try_from(path.as_str())
                                {
                                    return Ok(Some(owned_path));
                                }
                            }
                        }
                    }
                }
                None
            }
            Err(err) => Some(err),
        };
        let xdg_session = std::env::var("XDG_SESSION_ID")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let Some(xdg_session) = xdg_session else {
            return match display_err {
                Some(err) => Err(err),
                None => Ok(None),
            };
        };
        let reply = bus.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "GetSession",
            &(xdg_session.as_str(),),
        )?;
        let path = reply
            .body()
            .deserialize::<zbus::zvariant::OwnedObjectPath>()?;
        Ok(Some(path))
    }

    fn query_logind_locked_hint(
        bus: &zbus::blocking::Connection,
        session_path: &zbus::zvariant::OwnedObjectPath,
    ) -> Result<bool, zbus::Error> {
        let reply = bus.call_method(
            Some("org.freedesktop.login1"),
            session_path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.Session", "LockedHint"),
        )?;
        let owned = reply.body().deserialize::<zbus::zvariant::OwnedValue>()?;
        Ok(bool::try_from(owned).unwrap_or(false))
    }

    /// Queries systemd-logind's `LockedHint` over a persistent system D-Bus connection with zero
    /// subprocess spawns.
    fn logind_locked(force_fresh: bool) -> bool {
        let uid = crate::proc_snapshot_linux::current_uid();
        let mut client = logind_client()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if client.bus.is_none() {
            if !force_fresh
                && client
                    .bus_retry_after
                    .is_some_and(|until| Instant::now() < until)
            {
                return false;
            }
            let has_bus_socket = std::env::var_os("DBUS_SYSTEM_BUS_ADDRESS").is_some()
                || Path::new("/run/dbus/system_bus_socket").exists();
            if !has_bus_socket {
                client.bus_retry_after = Some(Instant::now() + DISCOVERY_CACHE_TTL);
                return false;
            }
            match zbus::blocking::connection::Builder::system()
                .and_then(|builder| builder.method_timeout(IPC_TIMEOUT).build())
            {
                Ok(bus) => {
                    client.bus = Some(bus);
                    client.bus_retry_after = None;
                }
                Err(_) => {
                    client.bus_retry_after = Some(Instant::now() + DISCOVERY_CACHE_TTL);
                    return false;
                }
            }
        }
        let user_mtime = systemd_user_state_mtime(uid);
        let needs_resolve = force_fresh
            || match &client.session {
                Some(cached) => {
                    cached.resolved_at.elapsed() >= DISCOVERY_CACHE_TTL
                        || cached.user_state_mtime != user_mtime
                }
                None => true,
            };
        if needs_resolve {
            let resolved = client.bus.as_ref().map(resolve_logind_session_path);
            match resolved {
                Some(Ok(path)) => {
                    client.session = Some(CachedLogindSession {
                        object_path: path,
                        resolved_at: Instant::now(),
                        user_state_mtime: user_mtime,
                    });
                }
                _ => {
                    client.bus = None;
                    client.session = None;
                    client.bus_retry_after = Some(Instant::now() + DISCOVERY_CACHE_TTL);
                    return false;
                }
            }
        }
        let Some(session_path) = client
            .session
            .as_ref()
            .and_then(|cached| cached.object_path.clone())
        else {
            return false;
        };
        let Some(bus) = client.bus.as_ref() else {
            return false;
        };
        match query_logind_locked_hint(bus, &session_path) {
            Ok(locked) => locked,
            Err(_) => {
                // Session or bus may have restarted; invalidate and retry next call.
                client.session = None;
                client.bus = None;
                false
            }
        }
    }

    pub(super) fn locked(allow_cached_proc_snapshot: bool) -> bool {
        let uid = crate::proc_snapshot_linux::current_uid();
        if last_lock_pid_running(uid) {
            return true;
        }
        let force_fresh = !allow_cached_proc_snapshot;
        if hyprland_locked(force_fresh) || logind_locked(force_fresh) {
            return true;
        }
        lock_program_runs(allow_cached_proc_snapshot)
    }

    fn becomes_locked(within: Duration) -> bool {
        let deadline = Instant::now() + within;
        loop {
            if locked(false) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    pub(super) fn lock() -> Result<(), String> {
        let environment = systemd_user_environment().unwrap_or_default();
        if let Some(session) = desktop_session(&environment) {
            let mut command = background_command("loginctl");
            command.args(["lock-session", &session]);
            let _ = answer(command, &Vec::new());
            if becomes_locked(LOGIND_WAIT) {
                return Ok(());
            }
        }
        let path = get(&environment, "PATH")
            .map(str::to_string)
            .or_else(|| std::env::var("PATH").ok())
            .unwrap_or_default();
        for locker in LOCKERS {
            let Some(program) = std::env::split_paths(&path)
                .map(|folder| folder.join(locker[0]))
                .find(|program| program.is_file())
            else {
                continue;
            };
            let mut command = background_command(program);
            command
                .args(&locker[1..])
                .envs(environment.iter().map(|(key, value)| (key, value)))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // A locker may run for as long as the screen is locked: it is not waited for here.
            if let Ok(mut child) = command.spawn() {
                let _ = std::thread::Builder::new()
                    .name("gx-screen-locker".to_string())
                    .spawn(move || child.wait());
                return Ok(());
            }
        }
        Err("This desktop has no screen locker Ghostex knows.".to_string())
    }
}

#[cfg(target_os = "macos")]
fn macos_screen_locked() -> bool {
    if let Some(locked) = macos_screen_locked_via_cg_session() {
        return locked;
    }
    macos_screen_locked_via_ioreg_plist().unwrap_or(false)
}

#[cfg(target_os = "macos")]
struct CgSessionApi {
    copy_current_dict: unsafe extern "C" fn() -> *const libc::c_void,
    dict_get_value:
        unsafe extern "C" fn(*const libc::c_void, *const libc::c_void) -> *const libc::c_void,
    string_from_cstr:
        unsafe extern "C" fn(*const libc::c_void, *const libc::c_char, u32) -> *const libc::c_void,
    get_type_id: unsafe extern "C" fn(*const libc::c_void) -> usize,
    bool_type_id: unsafe extern "C" fn() -> usize,
    bool_value: unsafe extern "C" fn(*const libc::c_void) -> u8,
    number_type_id: unsafe extern "C" fn() -> usize,
    number_value: unsafe extern "C" fn(*const libc::c_void, isize, *mut libc::c_void) -> u8,
    cf_release: unsafe extern "C" fn(*const libc::c_void),
}

#[cfg(target_os = "macos")]
fn cg_session_api() -> Option<&'static CgSessionApi> {
    use std::ffi::CString;
    use std::sync::OnceLock;

    static API: OnceLock<Option<CgSessionApi>> = OnceLock::new();
    API.get_or_init(|| {
        const CG_FRAMEWORK: &str = "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics";
        const CF_FRAMEWORK: &str =
            "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation";
        let cg_path = CString::new(CG_FRAMEWORK).ok()?;
        let cf_path = CString::new(CF_FRAMEWORK).ok()?;
        // SAFETY: System frameworks are opened once with valid NUL-terminated paths and kept
        // resident for the lifetime of the process; every looked-up symbol matches Apple's C ABI.
        unsafe {
            let cg = libc::dlopen(cg_path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
            let cf = libc::dlopen(cf_path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
            if cg.is_null() || cf.is_null() {
                return None;
            }
            macro_rules! load_sym {
                ($handle:expr, $name:literal, $ty:ty) => {{
                    let sym_c = CString::new($name).ok()?;
                    let ptr = libc::dlsym($handle, sym_c.as_ptr());
                    if ptr.is_null() {
                        return None;
                    }
                    std::mem::transmute::<*mut libc::c_void, $ty>(ptr)
                }};
            }
            Some(CgSessionApi {
                copy_current_dict: load_sym!(
                    cg,
                    "CGSessionCopyCurrentDictionary",
                    unsafe extern "C" fn() -> *const libc::c_void
                ),
                dict_get_value: load_sym!(
                    cf,
                    "CFDictionaryGetValue",
                    unsafe extern "C" fn(
                        *const libc::c_void,
                        *const libc::c_void,
                    ) -> *const libc::c_void
                ),
                string_from_cstr: load_sym!(
                    cf,
                    "CFStringCreateWithCString",
                    unsafe extern "C" fn(
                        *const libc::c_void,
                        *const libc::c_char,
                        u32,
                    ) -> *const libc::c_void
                ),
                get_type_id: load_sym!(
                    cf,
                    "CFGetTypeID",
                    unsafe extern "C" fn(*const libc::c_void) -> usize
                ),
                bool_type_id: load_sym!(cf, "CFBooleanGetTypeID", unsafe extern "C" fn() -> usize),
                bool_value: load_sym!(
                    cf,
                    "CFBooleanGetValue",
                    unsafe extern "C" fn(*const libc::c_void) -> u8
                ),
                number_type_id: load_sym!(cf, "CFNumberGetTypeID", unsafe extern "C" fn() -> usize),
                number_value: load_sym!(
                    cf,
                    "CFNumberGetValue",
                    unsafe extern "C" fn(*const libc::c_void, isize, *mut libc::c_void) -> u8
                ),
                cf_release: load_sym!(cf, "CFRelease", unsafe extern "C" fn(*const libc::c_void)),
            })
        }
    })
    .as_ref()
}

/// Queries macOS's in-process CoreGraphics session dictionary (`CGSessionCopyCurrentDictionary`).
/// Returns `None` when no Aqua GUI session is attached to the calling process (falling back to
/// `ioreg -n Root -d1 -a` plist parsing).
#[cfg(target_os = "macos")]
fn macos_screen_locked_via_cg_session() -> Option<bool> {
    const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const CF_NUMBER_SINT64_TYPE: isize = 4;

    let api = cg_session_api()?;
    // SAFETY: `copy_current_dict` returns an owned `CFDictionaryRef` (or NULL). We release both
    // the dictionary and every temporary `CFStringRef` key before returning.
    unsafe {
        let dict = (api.copy_current_dict)();
        if dict.is_null() {
            return None;
        }
        let read_bool = |key_bytes: &[u8]| -> Option<bool> {
            let key = (api.string_from_cstr)(
                std::ptr::null(),
                key_bytes.as_ptr() as *const libc::c_char,
                CF_STRING_ENCODING_UTF8,
            );
            if key.is_null() {
                return None;
            }
            let val = (api.dict_get_value)(dict, key);
            (api.cf_release)(key);
            if val.is_null() {
                return None;
            }
            let tid = (api.get_type_id)(val);
            if tid == (api.bool_type_id)() {
                return Some((api.bool_value)(val) != 0);
            }
            if tid == (api.number_type_id)() {
                let mut n: i64 = 0;
                let ok = (api.number_value)(
                    val,
                    CF_NUMBER_SINT64_TYPE,
                    (&mut n as *mut i64).cast::<libc::c_void>(),
                );
                if ok != 0 {
                    return Some(n != 0);
                }
            }
            None
        };

        let screen_locked = read_bool(b"CGSSessionScreenIsLocked\0");
        let on_console = read_bool(b"kCGSSessionOnConsoleKey\0");
        (api.cf_release)(dict);

        if screen_locked == Some(true) || on_console == Some(false) {
            Some(true)
        } else {
            Some(false)
        }
    }
}

/// Fallback macOS lock check using Apple's structured XML plist output (`ioreg -n Root -d1 -a`),
/// independent of human-readable text formatting or whitespace.
#[cfg(target_os = "macos")]
fn macos_screen_locked_via_ioreg_plist() -> Option<bool> {
    let output = std::process::Command::new("ioreg")
        .args(["-n", "Root", "-d1", "-a"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let xml = String::from_utf8_lossy(&output.stdout);
    // SAFETY: `geteuid()` is always safe to call on Unix.
    let uid = unsafe { libc::geteuid() };
    parse_macos_ioreg_plist_locked(&xml, Some(uid))
}

/// Parses `ioreg -n Root -d1 -a` XML plist output and determines whether the active macOS console
/// session (preferring `current_uid` when present, otherwise the `kCGSSessionOnConsoleKey` entry)
/// is locked.
#[cfg(any(target_os = "macos", test))]
fn parse_macos_ioreg_plist_locked(xml: &str, current_uid: Option<u32>) -> Option<bool> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, options).ok()?;
    let plist = doc
        .root()
        .children()
        .find(|n| n.is_element() && n.has_tag_name("plist"))?;
    let top = plist.children().find(|n| n.is_element())?;
    let root_dict = if top.has_tag_name("dict") {
        top
    } else if top.has_tag_name("array") {
        top.children()
            .find(|n| n.is_element() && n.has_tag_name("dict"))?
    } else {
        return None;
    };

    let console_users =
        plist_dict_value(root_dict, "IOConsoleUsers").filter(|n| n.has_tag_name("array"))?;

    struct ConsoleUser {
        uid: Option<u32>,
        on_console: Option<bool>,
        screen_locked: Option<bool>,
    }

    let mut users = Vec::new();
    for entry in console_users
        .children()
        .filter(|n| n.is_element() && n.has_tag_name("dict"))
    {
        users.push(ConsoleUser {
            uid: plist_dict_value(entry, "kCGSSessionUserIDKey").and_then(plist_u32),
            on_console: plist_dict_value(entry, "kCGSSessionOnConsoleKey").and_then(plist_bool),
            screen_locked: plist_dict_value(entry, "CGSSessionScreenIsLocked").and_then(plist_bool),
        });
    }

    if users.is_empty() {
        return Some(false);
    }

    if let Some(uid) = current_uid {
        if let Some(mine) = users.iter().find(|u| u.uid == Some(uid)) {
            return Some(mine.screen_locked == Some(true) || mine.on_console == Some(false));
        }
    }

    let active = users
        .iter()
        .find(|u| u.on_console == Some(true))
        .unwrap_or(&users[0]);
    Some(active.screen_locked == Some(true))
}

#[cfg(any(target_os = "macos", test))]
fn plist_dict_value<'a, 'input>(
    dict: roxmltree::Node<'a, 'input>,
    target_key: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    let mut children = dict.children().filter(|n| n.is_element());
    while let Some(key_node) = children.next() {
        let value_node = children.next()?;
        if key_node.has_tag_name("key") && key_node.text().map(str::trim) == Some(target_key) {
            return Some(value_node);
        }
    }
    None
}

#[cfg(any(target_os = "macos", test))]
fn plist_bool(node: roxmltree::Node<'_, '_>) -> Option<bool> {
    if node.has_tag_name("true") {
        Some(true)
    } else if node.has_tag_name("false") {
        Some(false)
    } else if node.has_tag_name("integer") {
        node.text()?.trim().parse::<i64>().ok().map(|n| n != 0)
    } else {
        None
    }
}

#[cfg(any(target_os = "macos", test))]
fn plist_u32(node: roxmltree::Node<'_, '_>) -> Option<u32> {
    if node.has_tag_name("integer") {
        node.text()?.trim().parse::<u32>().ok()
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn resolve_macos_lock_fn() -> Result<unsafe extern "C" fn(), String> {
    use std::ffi::CString;

    const LOGIN_FRAMEWORK: &str =
        "/System/Library/PrivateFrameworks/login.framework/Versions/Current/login";
    let path = CString::new(LOGIN_FRAMEWORK).map_err(|_| "Invalid framework path.".to_string())?;
    let sym_name =
        CString::new("SACLockScreenImmediate").map_err(|_| "Invalid symbol name.".to_string())?;
    // SAFETY: `dlopen` / `dlsym` are called with valid NUL-terminated C strings. We intentionally
    // leave the system framework loaded for the lifetime of gxserver rather than unloading a
    // system PrivateFramework.
    unsafe {
        let handle = libc::dlopen(path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
        if handle.is_null() {
            return Err("macOS login framework is unavailable on this system.".to_string());
        }
        let sym = libc::dlsym(handle, sym_name.as_ptr());
        if sym.is_null() {
            return Err("SACLockScreenImmediate is unavailable on this macOS version.".to_string());
        }
        Ok(std::mem::transmute::<
            *mut libc::c_void,
            unsafe extern "C" fn(),
        >(sym))
    }
}

/// Immediately locks the active macOS GUI session via `login.framework`'s
/// `SACLockScreenImmediate` (no root, no Accessibility prompt, does not sleep or switch users).
#[cfg(target_os = "macos")]
fn macos_lock_screen() -> Result<(), String> {
    let lock_fn = resolve_macos_lock_fn()?;
    // SAFETY: `SACLockScreenImmediate` takes no arguments and locks the current Aqua session.
    unsafe {
        lock_fn();
    }
    Ok(())
}

#[cfg(windows)]
fn windows_screen_locked() -> bool {
    use std::ffi::c_void;
    const DESKTOP_READOBJECTS: u32 = 0x0001;
    const UOI_NAME: i32 = 2;

    unsafe extern "system" {
        fn OpenInputDesktop(dw_flags: u32, f_inherit: i32, dw_desired_access: u32) -> *mut c_void;
        fn CloseDesktop(h_desktop: *mut c_void) -> i32;
        fn GetUserObjectInformationW(
            h_obj: *mut c_void,
            n_index: i32,
            pv_info: *mut c_void,
            n_length: u32,
            lpn_length_needed: *mut u32,
        ) -> i32;
    }

    unsafe {
        let desk = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desk.is_null() {
            // Access denied on Winlogon / UAC Secure Desktop from a standard user process.
            return true;
        }
        let mut buf = [0u16; 128];
        let mut needed: u32 = 0;
        let ok = GetUserObjectInformationW(
            desk,
            UOI_NAME,
            buf.as_mut_ptr() as *mut c_void,
            (buf.len() * 2) as u32,
            &mut needed,
        );
        CloseDesktop(desk);
        if ok == 0 {
            return true;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let name = String::from_utf16_lossy(&buf[..len]);
        !name.eq_ignore_ascii_case("Default")
    }
}

#[cfg(windows)]
fn windows_lock_screen() -> Result<(), String> {
    unsafe extern "system" {
        fn LockWorkStation() -> i32;
    }
    // SAFETY: Standard Win32 user32 API with no arguments.
    let ok = unsafe { LockWorkStation() };
    if ok != 0 {
        Ok(())
    } else {
        Err("Windows refused LockWorkStation.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn already_locked_does_not_retrigger() {
        let called = AtomicBool::new(false);
        let result = lock_and_verify_with(
            || {
                called.store(true, Ordering::SeqCst);
                Ok(())
            },
            || true,
            Duration::from_millis(50),
            Duration::from_millis(5),
        );
        assert!(!called.load(Ordering::SeqCst));
        assert_eq!(result.status, RemoteScreenLockStatus::AlreadyLocked);
        assert!(result.locked);
        assert!(result.error.is_none());
    }

    #[test]
    fn confirms_lock_once_os_reports_locked() {
        let checks = AtomicUsize::new(0);
        let result = lock_and_verify_with(
            || Ok(()),
            || checks.fetch_add(1, Ordering::SeqCst) >= 3,
            Duration::from_millis(200),
            Duration::from_millis(5),
        );
        assert_eq!(result.status, RemoteScreenLockStatus::Locked);
        assert!(result.locked);
        assert!(result.error.is_none());
    }

    #[test]
    fn unconfirmed_lock_reports_unknown_not_locked() {
        let result = lock_and_verify_with(
            || Ok(()),
            || false,
            Duration::from_millis(30),
            Duration::from_millis(5),
        );
        assert_eq!(result.status, RemoteScreenLockStatus::Unknown);
        assert!(!result.locked);
        assert!(result.error.is_some());
    }

    #[test]
    fn trigger_failure_reports_failed() {
        let result = lock_and_verify_with(
            || Err("no locker".to_string()),
            || false,
            Duration::from_millis(30),
            Duration::from_millis(5),
        );
        assert_eq!(result.status, RemoteScreenLockStatus::Failed);
        assert!(!result.locked);
        assert_eq!(result.error.as_deref(), Some("no locker"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_hyprland_socket_detects_lock_without_subprocesses() {
        use std::io::{Read as _, Write as _};
        use std::os::unix::net::UnixListener;

        assert!(!linux::parse_hyprland_monitors_locked("[]"));
        assert!(!linux::parse_hyprland_monitors_locked(
            r#"[{"name":"DP-1","solitaryBlockedBy":["ALPHA"]}]"#
        ));
        assert!(linux::parse_hyprland_monitors_locked(
            r#"[{"name":"DP-1","solitaryBlockedBy":["LOCK"]}]"#
        ));

        let dir = tempfile::tempdir().unwrap();
        let sock_path = dir.path().join(".socket.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let server = std::thread::spawn(move || {
            for response in [
                r#"[{"name":"DP-1","solitaryBlockedBy":[]}]"#,
                r#"[{"name":"DP-1","solitaryBlockedBy":["LOCK"]}]"#,
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req = [0u8; 32];
                let n = stream.read(&mut req).unwrap();
                assert_eq!(&req[..n], b"j/monitors");
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        assert!(!linux::query_hyprland_socket_locked(&sock_path).unwrap());
        assert!(linux::query_hyprland_socket_locked(&sock_path).unwrap());
        server.join().unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_lock_symbol_resolves_without_invoking() {
        assert!(resolve_macos_lock_fn().is_ok());
    }

    #[test]
    fn parse_macos_ioreg_plist_detects_locked_unlocked_and_multi_user_sessions() {
        let locked_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>IOConsoleLocked</key><true/>
  <key>IOConsoleUsers</key>
  <array><dict>
    <key>CGSSessionScreenIsLocked</key><true/>
    <key>kCGSSessionOnConsoleKey</key><true/>
    <key>kCGSSessionUserIDKey</key><integer>501</integer>
  </dict></array>
</dict></plist>"#;
        assert_eq!(
            parse_macos_ioreg_plist_locked(locked_xml, Some(501)),
            Some(true)
        );
        assert_eq!(parse_macos_ioreg_plist_locked(locked_xml, None), Some(true));

        let unlocked_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>IOConsoleUsers</key>
  <array><dict>
    <key>kCGSSessionOnConsoleKey</key><true/>
    <key>kCGSSessionUserIDKey</key><integer>501</integer>
  </dict></array>
</dict></plist>"#;
        assert_eq!(
            parse_macos_ioreg_plist_locked(unlocked_xml, Some(501)),
            Some(false)
        );

        let int_locked_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>IOConsoleUsers</key>
  <array><dict>
    <key>CGSSessionScreenIsLocked</key><integer>1</integer>
    <key>kCGSSessionOnConsoleKey</key><integer>1</integer>
    <key>kCGSSessionUserIDKey</key><integer>501</integer>
  </dict></array>
</dict></plist>"#;
        assert_eq!(
            parse_macos_ioreg_plist_locked(int_locked_xml, Some(501)),
            Some(true)
        );

        // Fast User Switching: uid 501 switched off console while uid 502 is active -> 501 sees locked.
        let fus_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>IOConsoleUsers</key>
  <array>
    <dict>
      <key>kCGSSessionOnConsoleKey</key><false/>
      <key>kCGSSessionUserIDKey</key><integer>501</integer>
    </dict>
    <dict>
      <key>kCGSSessionOnConsoleKey</key><true/>
      <key>kCGSSessionUserIDKey</key><integer>502</integer>
    </dict>
  </array>
</dict></plist>"#;
        assert_eq!(
            parse_macos_ioreg_plist_locked(fus_xml, Some(501)),
            Some(true)
        );
        assert_eq!(
            parse_macos_ioreg_plist_locked(fus_xml, Some(502)),
            Some(false)
        );

        assert_eq!(
            parse_macos_ioreg_plist_locked("<not-plist/>", Some(501)),
            None
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_session_dict_and_ioreg_plist_agree_on_live_host() {
        let ioreg_locked = macos_screen_locked_via_ioreg_plist()
            .expect("ioreg -n Root -d1 -a must parse cleanly on macOS");
        let cg_locked = macos_screen_locked_via_cg_session();
        let live_locked = macos_screen_locked();
        if let Some(cg) = cg_locked {
            assert_eq!(
                cg, ioreg_locked,
                "CGSessionCopyCurrentDictionary ({cg}) and ioreg plist ({ioreg_locked}) must agree"
            );
            assert_eq!(live_locked, cg);
        } else {
            assert_eq!(live_locked, ioreg_locked);
        }
        // Read-only live verification when the host screen is currently locked: calling
        // lock_screen_and_verify() short-circuits at check_locked() -> AlreadyLocked without
        // invoking SACLockScreenImmediate, and authorize_screen_caller refuses with 423.
        if live_locked {
            let receipt = lock_screen_and_verify();
            assert_eq!(receipt.status, RemoteScreenLockStatus::AlreadyLocked);
            assert!(receipt.locked);
            assert!(receipt.error.is_none());

            let temp = tempfile::tempdir().unwrap();
            let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
            std::fs::create_dir_all(&paths.app_config_dir).unwrap();
            std::fs::write(
                crate::shared_settings_file::shared_settings_path(&paths),
                r#"{"remoteScreenEnabled":true}"#,
            )
            .unwrap();
            let owner = crate::security::Principal::Owner {
                device_id: "owner-mac".into(),
            };
            let err = super::super::windows::authorize_screen_caller(&paths, &owner, false, None)
                .unwrap_err();
            assert_eq!(err.0, axum::http::StatusCode::LOCKED);
            assert_eq!(err.1, "remoteScreenLocked");
        }
        eprintln!(
            "live macOS lock probe (read-only): cg_session={cg_locked:?}, ioreg_plist={ioreg_locked}, is_screen_locked={live_locked}"
        );
    }
}
