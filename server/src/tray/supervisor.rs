//! Starts the `ghostex-tray` helper with gxserver and stops it when gxserver stops, so the tray
//! icon is there exactly while the server runs, app open or not.
//!
//! CDXC:Tray 2026-12-06 DECISION: User picks on the tray page (Q656 to Q659, Q681 to Q684): "a small tray program the server starts", showing the number of working agents, with status, Open Ghostex, sessions by project, Restart server, Stop server, Start at login and Update available in its menu. macOS shows the number beside the flower, Windows and the Linux tray a badge on it, Omarchy a bar widget with the number as text, and Stop server asks in a small window first. "please don't show the dot on top right for needs you".
//! SEE-ALSO: apps/tray-helper (the helper), server/src/tray/status.rs (`/api/trayStatus`), apps/desktop/src/app/helpers/os_cli/attention_and_menu_bar.rs (the app's own macOS item steps aside).

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

use serde_json::json;

use crate::server::AppState;

/// Bumped when the hello line changes in a way an older helper cannot read.
const TRAY_PROTOCOL: u32 = 1;
const TICK: Duration = Duration::from_secs(2);
const FIRST_RETRY: Duration = Duration::from_secs(2);
const LAST_RETRY: Duration = Duration::from_secs(300);
/// How often a server without a desktop looks for one that was opened since.
const DESKTOP_RETRY: Duration = Duration::from_secs(20);
/// Turns the helper on for a test or isolated server (`on`) or off for the real one (`off`).
const TRAY_VARIABLE: &str = "GHOSTEX_TRAY";
/// Overrides where the helper is, for a test build.
const HELPER_PATH_VARIABLE: &str = "GHOSTEX_TRAY_HELPER";
/// Rotates `tray-helper.log` to `tray-helper.log.1` once it reaches 4 MiB (Q1709, 2026-12-16).
const TRAY_LOG_MAX_BYTES: u64 = 4 * 1024 * 1024;

struct Running {
    child: Child,
    /// Kept open: the helper quits when it closes, also when gxserver dies without stopping it.
    _stdin: ChildStdin,
}

#[derive(Default)]
struct Supervisor {
    running: Option<Running>,
    retry_at: Option<Instant>,
    retry_wait: Option<Duration>,
    /// An update, Setup or Go back holds the helper off (`swap_in_progress`).
    held_for_swap: bool,
}

static SUPERVISOR: Mutex<Supervisor> = Mutex::new(Supervisor {
    running: None,
    retry_at: None,
    retry_wait: None,
    held_for_swap: false,
});
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

fn supervisor() -> MutexGuard<'static, Supervisor> {
    SUPERVISOR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether this gxserver shows the tray icon: the user's own server, on a computer with a desktop
/// session. A test or isolated server (its own GHOSTEX_HOME or a dev port) shows none unless
/// GHOSTEX_TRAY=on, so a test run never puts a second icon on the user's screen.
fn wanted(state: &AppState) -> bool {
    match std::env::var(TRAY_VARIABLE).ok().as_deref() {
        Some("off") | Some("0") => false,
        Some("on") | Some("1") => true,
        _ => !crate::config::is_isolated_profile(state.config.listeners.local.port),
    }
}

/// Whether a server started now may use the user's desktop: not a test or isolated one, unless
/// GHOSTEX_TRAY=on.
#[cfg(target_os = "linux")]
pub(crate) fn may_use_desktop() -> bool {
    matches!(
        std::env::var(TRAY_VARIABLE).ok().as_deref(),
        Some("on") | Some("1")
    ) || crate::config::read_selected_local_api_port()
        .is_ok_and(|port| !crate::config::is_isolated_profile(port))
}

/// The variables the helper needs besides gxserver's own to reach the desktop; `None` when there
/// is no desktop. A Linux server with no display (a headless box) has no tray, but a desktop can
/// open after it started (an SSH login started it before anyone signed in at the screen, or the
/// user signed out and in again), so its display is looked up at each start of the helper.
fn desktop_session() -> Option<Vec<(String, String)>> {
    #[cfg(target_os = "linux")]
    {
        let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        let overrides = crate::platform::linux_desktop_env::desktop_session_overrides();
        let display = set("WAYLAND_DISPLAY") || set("DISPLAY") || !overrides.is_empty();
        let bus = "DBUS_SESSION_BUS_ADDRESS";
        let bus = set(bus) || overrides.iter().any(|(name, _)| name == bus);
        (display && bus).then_some(overrides)
    }
    #[cfg(not(target_os = "linux"))]
    Some(Vec::new())
}

/// The helper: GHOSTEX_TRAY_HELPER, else beside gxserver (on macOS, its own GhostexTray.app in
/// the package, so macOS treats it as an app without a Dock icon).
fn helper_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(HELPER_PATH_VARIABLE) {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let bin_dir = crate::ghostex_cli::launchers::package_bin_dir(&exe)?;
    if cfg!(target_os = "macos") {
        let bundled = bin_dir
            .parent()?
            .join("GhostexTray.app/Contents/MacOS/ghostex-tray");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    let beside = bin_dir.join(format!("ghostex-tray{}", std::env::consts::EXE_SUFFIX));
    if beside.is_file() {
        return Some(beside);
    }
    windows_installed_helper()
}

/// On Windows gxserver runs from its managed copy under Ghostex's data folder, which holds only
/// gxserver.exe and wmx.exe (apps/desktop/src/windows_terminal_backend/native_package.rs), so the
/// helper is taken from the installed app: the folder the app last recorded, then the per-user
/// install (the order code_server_prompt_editor_command in ghostex_cli/editors/prompt.rs uses).
#[cfg(windows)]
fn windows_installed_helper() -> Option<PathBuf> {
    windows_helper_places()
        .into_iter()
        .find(|helper| helper.is_file())
}

/// Where the installed app's helper is or will be, whether or not it is there right now.
#[cfg(windows)]
fn windows_helper_places() -> Vec<PathBuf> {
    let recorded =
        std::fs::read_to_string(crate::ghostex_cli::rpc::storage_paths().windows_app_dir_file())
            .ok()
            .map(|dir| dir.trim().to_string())
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from);
    let per_user = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|root| root.join("Ghostex").join("current"));
    [recorded, per_user]
        .into_iter()
        .flatten()
        .map(|app| ghostex_paths::windows_tray_pause::helper_in(&app))
        .collect()
}

#[cfg(not(windows))]
fn windows_installed_helper() -> Option<PathBuf> {
    None
}

/// An update, Setup or Go back is swapping the Windows app folder the helper runs from
/// (`ghostex_paths::windows_tray_pause`): no helper may run from it until that is over. The places
/// are checked whether or not the helper is there, since mid-swap it may not be.
#[cfg(windows)]
fn swap_in_progress() -> bool {
    let chosen = std::env::var_os(HELPER_PATH_VARIABLE).map(PathBuf::from);
    chosen
        .into_iter()
        .chain(helper_binary())
        .chain(windows_helper_places())
        .any(|helper| ghostex_paths::windows_tray_pause::is_paused(&helper))
}

#[cfg(not(windows))]
fn swap_in_progress() -> bool {
    false
}

/// Starts the supervisor thread, which runs for the life of gxserver, and stops the helper the
/// moment gxserver's stop is broadcast.
pub(crate) fn start_supervisor(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let _ = std::thread::Builder::new()
        .name("tray-shutdown".to_string())
        .spawn(move || {
            let _ = shutdown.blocking_recv();
            SHUTTING_DOWN.store(true, Ordering::SeqCst);
            stop_now();
        });
    let _ = std::thread::Builder::new()
        .name("tray-supervisor".to_string())
        .spawn(move || loop {
            if SHUTTING_DOWN.load(Ordering::SeqCst) {
                return;
            }
            supervise_once(&state);
            std::thread::sleep(TICK);
        });
}

fn supervise_once(state: &AppState) {
    if !wanted(state) {
        stop_now();
        return;
    }
    if swap_in_progress() {
        stop_now();
        // Start it again as soon as the swap is over, not after the backoff its stop began.
        let mut guard = supervisor();
        guard.retry_at = None;
        guard.retry_wait = None;
        if !guard.held_for_swap {
            guard.held_for_swap = true;
            eprintln!(
                "[tray] the app folder is being replaced; the tray helper waits until that is done"
            );
        }
        return;
    }
    {
        let mut guard = supervisor();
        if guard.held_for_swap {
            guard.held_for_swap = false;
            eprintln!("[tray] the app folder is in place again; starting the tray helper");
        }
    }
    let start = {
        let mut guard = supervisor();
        if let Some(running) = guard.running.as_mut() {
            if let Ok(Some(exit)) = running.child.try_wait() {
                eprintln!("[tray] the tray helper stopped ({exit}); starting it again");
                guard.running = None;
                let wait = guard.retry_wait.unwrap_or(FIRST_RETRY);
                guard.retry_at = Some(Instant::now() + wait);
                guard.retry_wait = Some((wait * 2).min(LAST_RETRY));
            }
        }
        guard.running.is_none() && guard.retry_at.is_none_or(|at| Instant::now() >= at)
    };
    if !start || SHUTTING_DOWN.load(Ordering::SeqCst) {
        return;
    }
    let Some(binary) = helper_binary() else {
        // Not in this build (a dev build without the helper): look again much later.
        supervisor().retry_at = Some(Instant::now() + LAST_RETRY);
        return;
    };
    let Some(desktop) = desktop_session() else {
        supervisor().retry_at = Some(Instant::now() + DESKTOP_RETRY);
        return;
    };
    match spawn(state, &binary, desktop) {
        Ok(running) => {
            let mut guard = supervisor();
            guard.running = Some(running);
            guard.retry_at = None;
        }
        Err(error) => {
            eprintln!("[tray] the tray helper couldn't start: {error}");
            let mut guard = supervisor();
            let wait = guard.retry_wait.unwrap_or(FIRST_RETRY);
            guard.retry_at = Some(Instant::now() + wait);
            guard.retry_wait = Some((wait * 2).min(LAST_RETRY));
        }
    }
}

fn spawn(
    state: &AppState,
    binary: &PathBuf,
    desktop: Vec<(String, String)>,
) -> std::io::Result<Running> {
    let exe = std::env::current_exe().unwrap_or_default();
    let ghostex = crate::ghostex_cli::launchers::package_bin_dir(
        &std::fs::canonicalize(&exe).unwrap_or(exe.clone()),
    )
    .map(|dir| dir.join(format!("ghostex{}", std::env::consts::EXE_SUFFIX)))
    .unwrap_or_default();
    let hello = json!({
        "protocol": TRAY_PROTOCOL,
        "baseUrl": format!("http://127.0.0.1:{}", state.config.listeners.local.port),
        "authToken": state.auth_token,
        "gxserver": exe,
        "ghostex": ghostex,
        "version": crate::constants::GXSERVER_VERSION,
        "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
        "stateDir": state.paths.app_state_dir,
    });
    let _ = std::fs::create_dir_all(&state.paths.logs_dir);
    let log_path = state.paths.logs_dir.join("tray-helper.log");
    rotate_tray_log_if_needed(&log_path, 0);
    let mut command = Command::new(binary);
    command
        .arg("run")
        .envs(desktop)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn()?;
    if let Some(stderr) = child.stderr.take() {
        spawn_tray_log_writer(stderr, log_path);
    }
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::other("the helper has no stdin"))?;
    let line = format!("{hello}\n");
    if let Err(error) = stdin
        .write_all(line.as_bytes())
        .and_then(|()| stdin.flush())
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(Running {
        child,
        _stdin: stdin,
    })
}

/// Stops the helper now: closing its stdin asks it to quit, then it is killed if it lingers.
fn stop_now() {
    let Some(running) = supervisor().running.take() else {
        return;
    };
    let Running {
        mut child,
        _stdin: stdin,
    } = running;
    drop(stdin);
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn rotate_tray_log_if_needed(path: &Path, incoming_bytes: u64) {
    let size = std::fs::metadata(path).map_or(0, |meta| meta.len());
    if size.saturating_add(incoming_bytes) < TRAY_LOG_MAX_BYTES {
        return;
    }
    let backup = path.with_file_name("tray-helper.log.1");
    let _ = std::fs::remove_file(&backup);
    let _ = std::fs::rename(path, &backup);
}

/// Copies the helper's stderr into `tray-helper.log`, rotating to `.1` at [`TRAY_LOG_MAX_BYTES`]
/// so long-running daemons never let the file grow without bound.
fn spawn_tray_log_writer(mut stderr: std::process::ChildStderr, log_path: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("tray-log".to_string())
        .spawn(move || {
            let mut buffer = [0u8; 8192];
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)
                .ok();
            let mut written = std::fs::metadata(&log_path).map_or(0, |meta| meta.len());
            while let Ok(read) = stderr.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                if written.saturating_add(read as u64) >= TRAY_LOG_MAX_BYTES {
                    drop(file.take());
                    rotate_tray_log_if_needed(&log_path, read as u64);
                    file = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&log_path)
                        .ok();
                    written = std::fs::metadata(&log_path).map_or(0, |meta| meta.len());
                }
                if let Some(handle) = file.as_mut() {
                    if handle.write_all(&buffer[..read]).is_ok() {
                        written = written.saturating_add(read as u64);
                    }
                }
            }
        });
}
