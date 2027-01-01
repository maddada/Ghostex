use std::{
    fs::OpenOptions,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    },
    time::{Duration, Instant},
};

use ghostex_first_use::{NotReady, Phase};
use ghostex_gx_protocol::remote_screen::RemoteScreenHelperDownload;
use rand::TryRng;

use super::session::{Capture, HelperTarget, LaunchSpec, StartError};
use crate::first_use;
use crate::paths::GxserverPaths;

/// The helper's file name.
#[cfg(not(windows))]
const HELPER_FILE: &str = "ghostex-screen";
#[cfg(windows)]
const HELPER_FILE: &str = "ghostex-screen.exe";
/// The bundle it is in on macOS, and where it is inside.
#[cfg(target_os = "macos")]
const HELPER_APP: &str = "GhostexScreen.app";
#[cfg(target_os = "macos")]
const HELPER_IN_APP: &str = "Contents/MacOS/ghostex-screen";
/// Overrides where the helper is, for a test build.
pub(super) const HELPER_PATH_VARIABLE: &str = "GHOSTEX_SCREEN_HELPER";
/// The helper's log in gxserver's logs folder (`ghostex logs --file <it>`): what the helper writes,
/// and gxserver's own [`trail`] lines.
const HELPER_LOG_FILE: &str = "remote-screen-helper.log";
/// How long a starting helper has to answer its health check.
const READY_TIMEOUT: Duration = Duration::from_secs(15);
/// How much longer it has while the desktop's screen sharing dialog (GNOME, KDE) waits for someone
/// at this computer. The viewers wait 80 seconds for a start
/// (apps/desktop/src/app/window/remote_screen/window.rs, the phone's src/remoteScreen/api.ts).
const DIALOG_TIMEOUT: Duration = Duration::from_secs(55);

/// Where the last started helper's lines begin in its log.
static LOG_START: AtomicU64 = AtomicU64::new(0);

/// gxserver's logs folder, for [`trail`] (set as gxserver starts, watch.rs).
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Where [`trail`] writes: gxserver's logs folder.
pub(crate) fn use_logs_dir(paths: &GxserverPaths) {
    let _ = LOG_DIR.set(paths.logs_dir.clone());
}

/// Adds one line of gxserver's own to the helper's log: each start, each permission check that
/// changed its answer and each time macOS was asked.
///
/// CDXC:RemoteScreen 2026-12-18 WHY: on a Mac that refused Screen Recording (#1840) the helper's
/// log held only the first start's lines, and the permission checks and prompts, which run the
/// helper without a log, left nothing at all, so neither the user's agent nor a bug report could
/// tell whether Ghostex tried again after a grant. These lines say when Ghostex started the helper
/// or asked macOS and what it answered. They never hold the words diagnose.rs looks for.
pub(crate) fn trail(line: &str) {
    let Some(dir) = LOG_DIR.get() else {
        return;
    };
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(HELPER_LOG_FILE))
    {
        let _ = writeln!(
            file,
            "[{} INFO  ghostex] {line}",
            chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ")
        );
    }
}

/// The helper gxserver starts: `GHOSTEX_SCREEN_HELPER`, else the one inside the package (a local
/// build carries it: `GhostexScreen.app` on macOS, `ghostex-screen` in `bin` elsewhere), else the
/// one gxserver downloaded ([`fetch_helper`]).
///
/// CDXC:RemoteScreen 2026-12-16 WHY: on macOS gxserver runs as `GhostexServer.app/Contents/MacOS/gxserver`,
/// so a lookup beside its own executable searched inside that bundle and never found the helper
/// (#1702). The helper is `GhostexScreen.app`, a bundle of its own so macOS keeps its Screen
/// Recording and Accessibility grants across updates (package-macos-gxserver-bundles.sh), and the
/// package's one is found from its `bin` folder the way the tray helper is
/// (server/src/tray/supervisor.rs).
pub(crate) fn helper_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(HELPER_PATH_VARIABLE) {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    if let Some(helper) = bundled_helper() {
        return Some(helper);
    }
    let part = first_use::parts().installed(first_use::SCREEN_HELPER);
    #[cfg(target_os = "macos")]
    {
        match part {
            Some(part) => standalone_screen_bundle(&part.path.join(HELPER_APP))
                .inspect_err(|error| trail(&format!("could not prepare GhostexScreen: {error}")))
                .ok(),
            None => earlier_screen_bundle(),
        }
        .map(|app| app.join(HELPER_IN_APP))
    }
    #[cfg(not(target_os = "macos"))]
    part.map(|part| part.path.join(HELPER_FILE))
}

/// The helper inside gxserver's own package, which only a local build carries.
fn bundled_helper() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let bin_dir = crate::ghostex_cli::launchers::package_bin_dir(&exe)?;
    #[cfg(target_os = "macos")]
    {
        let package = bin_dir.parent()?;
        let bundle = package.join(HELPER_APP);
        if bundle.join(HELPER_IN_APP).is_file() {
            if !package
                .ancestors()
                .any(|p| p.extension().is_some_and(|e| e == "app"))
            {
                return Some(bundle.join(HELPER_IN_APP));
            }
            return standalone_screen_bundle(&bundle)
                .inspect_err(|error| trail(&format!("could not prepare GhostexScreen: {error}")))
                .ok()
                .map(|app| app.join(HELPER_IN_APP));
        }
    }
    let beside = bin_dir.join(HELPER_FILE);
    beside.is_file().then_some(beside)
}

/// How long a call that needs the helper waits for its download. The viewers wait 80 seconds for
/// a start, and the helper itself then takes a few.
const DOWNLOAD_PATIENCE: Duration = Duration::from_secs(60);

/// Whether this computer can share its screen: the helper is here, or gxserver knows where to get
/// it. Clients read it as `helperInstalled`; one that predates the download would otherwise tell
/// its user to update Ghostex.
pub(crate) fn helper_available() -> bool {
    helper_binary().is_some() || first_use::parts().status(first_use::SCREEN_HELPER).offered
}

/// Remote screen is on: the helper downloads now, not when the first viewer connects.
pub(crate) fn want_helper() {
    if std::env::var_os(HELPER_PATH_VARIABLE).is_none() && bundled_helper().is_none() {
        first_use::parts().want(first_use::SCREEN_HELPER);
    }
}

/// Someone pressed Try again on a download that failed.
pub(crate) fn download_helper_again() {
    first_use::parts().again(first_use::SCREEN_HELPER);
}

/// The helper's download, while there is no helper to use yet: `None` once there is.
pub(crate) fn helper_download() -> Option<RemoteScreenHelperDownload> {
    if helper_binary().is_some() {
        return None;
    }
    let status = first_use::parts().status(first_use::SCREEN_HELPER);
    if !status.offered {
        return None;
    }
    let (phase, reason) = match &status.phase {
        Phase::Idle => ("waiting", None),
        Phase::Downloading { .. } => ("downloading", None),
        Phase::Installing => ("installing", None),
        Phase::Failed { failure, .. } => ("failed", Some(failure.reason.code())),
    };
    Some(RemoteScreenHelperDownload {
        phase: phase.to_string(),
        percent: status.percent(),
        size_bytes: status.size_bytes,
        reason: reason.map(str::to_string),
    })
}

/// Waits for the helper (blocking: run off the async threads). `false` when it did not come.
pub(crate) fn wait_for_helper(patience: Duration) -> bool {
    helper_binary().is_some()
        || first_use::parts()
            .wait(first_use::SCREEN_HELPER, patience)
            .is_ok()
}

/// Makes sure the helper is here before a call needs it, downloading it when it is not.
pub(crate) async fn fetch_helper() -> Result<(), StartError> {
    let found = tokio::task::spawn_blocking(|| {
        if helper_binary().is_some() {
            return Ok(());
        }
        first_use::parts()
            .wait(first_use::SCREEN_HELPER, DOWNLOAD_PATIENCE)
            .map(|_| ())
    })
    .await
    .map_err(|error| StartError::Failed(error.to_string()))?;
    found.map_err(|not_ready| match not_ready {
        NotReady::NotOffered => StartError::HelperMissing,
        NotReady::StillDownloading => {
            StartError::Diagnosed(vec![crate::remote_screen::diagnose::helper_downloading()])
        }
        NotReady::Failed(failure) => {
            StartError::Diagnosed(vec![crate::remote_screen::diagnose::helper_not_downloaded(
                &failure,
            )])
        }
    })
}

/// CDXC:RemoteScreen 2026-12-20 WHY: even with ghostex-screen as the responsible process,
/// tccd attributes ScreenCapture to the outermost Ghostex.app and Accessibility to the inner
/// GhostexScreen.app (#1840). Run both permission probes and streams from the same standalone
/// signed bundle. Refresh it once per server and when a download replaces the source, atomically so
/// a restart never sees a partial app. The downloaded helper is copied here too, although it is a
/// bundle of its own already: its folder's name changes with every version, and the permission
/// guide, the report and System Settings' own list all know this path.
#[cfg(target_os = "macos")]
fn standalone_screen_bundle(source: &std::path::Path) -> std::io::Result<PathBuf> {
    use std::{ffi::CString, io, os::unix::ffi::OsStrExt};
    static COPIED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
    let mut copied = COPIED.lock().unwrap_or_else(|e| e.into_inner());
    let root = standalone_root();
    let app = root.join(HELPER_APP);
    if copied.as_deref() == Some(source) && app.join(HELPER_IN_APP).is_file() {
        return Ok(app);
    }
    std::fs::create_dir_all(&root)?;
    let staging = tempfile::tempdir_in(&root)?;
    let copy = staging.path().join(HELPER_APP);
    let status = crate::platform::process::background_command("/usr/bin/ditto")
        .arg(source)
        .arg(&copy)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!("ditto exited with {status}")));
    }
    if app.try_exists()? {
        crate::remote_screen::permissions::remember_previous(&app);
        let from = CString::new(copy.as_os_str().as_bytes())?;
        let to = CString::new(app.as_os_str().as_bytes())?;
        // SAFETY: both paths are live NUL-terminated strings. The old copy goes into staging.
        if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
            return Err(io::Error::last_os_error());
        }
    } else {
        std::fs::rename(copy, &app)?;
    }
    std::fs::write(
        root.join(CONTRACT_FILE),
        &ghostex_first_use::find(first_use::SCREEN_HELPER).contract,
    )?;
    *copied = Some(source.to_path_buf());
    Ok(app)
}

#[cfg(target_os = "macos")]
fn standalone_root() -> PathBuf {
    crate::ghostex_cli::rpc::ghostex_data_home().join("remote-screen.noindex")
}

/// Beside the standalone copy: the contract it was made for (packages/first-use/parts.json).
#[cfg(target_os = "macos")]
const CONTRACT_FILE: &str = "contract";
/// The contract of a copy made before the helper left the app, which wrote no file.
#[cfg(target_os = "macos")]
const FIRST_CONTRACT: &str = "1";

/// The standalone copy an earlier start made, used until the download is here: right after the
/// update that took the helper out of the app, and on a Mac that is offline then.
#[cfg(target_os = "macos")]
fn earlier_screen_bundle() -> Option<PathBuf> {
    let root = standalone_root();
    let contract = std::fs::read_to_string(root.join(CONTRACT_FILE));
    let contract = contract.as_deref().unwrap_or(FIRST_CONTRACT);
    let app = root.join(HELPER_APP);
    (contract == ghostex_first_use::find(first_use::SCREEN_HELPER).contract
        && app.join(HELPER_IN_APP).is_file())
    .then_some(app)
}

/// Computes `--file-transfers` and `--ghostex-sound` launch values. A read-only helper (an
/// agent's screenshots) never exposes file browsing/downloads or host system audio.
pub(super) fn helper_file_transfers_and_sound(
    spec: &LaunchSpec,
    read_only: bool,
) -> (&'static str, bool) {
    if read_only {
        return ("none", false);
    }
    let file_transfers = if spec.file_transfers {
        "upload,download"
    } else {
        "none"
    };
    let locked_window = spec.scope.window_id.is_some() && spec.scope.lock_window_scope;
    let sound = spec.sound && !locked_window;
    (file_transfers, sound)
}

/// Asks the helper to turn a sleeping display on, for a person only (an agent never wakes it).
/// SEE-ALSO: apps/screen-helper/src/main.rs (`--ghostex-wake-display`).
pub(super) fn wake_display_flag(spec: &LaunchSpec) -> Option<&'static str> {
    spec.for_person.then_some("--ghostex-wake-display=true")
}

/// Whether the screen helper on this system (`std::env::consts::OS`) reads `--display=id:<n>` as
/// a display id. Only the macOS helper does (`requested_display` in
/// apps/screen-helper/vendor/voxl-server-0.4.0/src/mac/mod.rs); the wlroots helper reads a number
/// as an output name and then an index, the portal backend ignores it, and Windows lists no
/// displays. So `display_flag` sends ids, and `remoteScreenDisplayIds` is announced (server/src/
/// cli.rs), only where this is true; phones elsewhere go on opening the first display.
pub(crate) fn helper_opens_displays_by_id(os: &str) -> bool {
    os == "macos"
}

/// Whether the screen helper on this system (`std::env::consts::OS`) forwards the macOS `fn` /
/// Globe key (`XF86XK_Fn` `0x1008_11d0` -> `kVK_Function` + `kCGEventFlagMaskSecondaryFn`).
/// Announced as `remoteScreenFnKey` (server/src/cli.rs) so phones never show a dead `fn` key on
/// older computers or non-macOS hosts.
pub(crate) fn helper_supports_fn_key(os: &str) -> bool {
    os == "macos"
}

/// `--display` for the helper. Viewers and `set_active_display` name a display by its id, but the
/// macOS helper reads a bare number as an index into the displays first, so with ids 1, 5, 6 and
/// 302 a viewer asking for display 1 got display 5. On macOS a numeric id is sent as `id:<n>`.
/// SEE-ALSO: apps/screen-helper/vendor/voxl-server-0.4.0/src/mac/mod.rs (`requested_display`).
pub(super) fn display_flag(display: &str) -> String {
    if helper_opens_displays_by_id(std::env::consts::OS)
        && !display.is_empty()
        && display.bytes().all(|b| b.is_ascii_digit())
    {
        format!("--display=id:{display}")
    } else {
        format!("--display={display}")
    }
}

pub(super) async fn launch(
    paths: &GxserverPaths,
    spec: &LaunchSpec,
    read_only: bool,
) -> Result<(Capture, Vec<crate::remote_screen::diagnose::Problem>), StartError> {
    use_logs_dir(paths);
    let Some(binary) = helper_binary() else {
        trail("start refused: this Ghostex has no screen helper");
        return Err(StartError::HelperMissing);
    };
    trail(&format!(
        "starting the screen helper for {} ({}{})",
        spec.viewer_name.as_deref().unwrap_or("a viewer"),
        binary.display(),
        if read_only { ", read-only" } else { "" }
    ));
    let port = free_loopback_port().map_err(|error| StartError::Failed(error.to_string()))?;
    let password = random_hex(32);
    let log_path = paths.logs_dir.join(HELPER_LOG_FILE);
    let _ = std::fs::create_dir_all(&paths.logs_dir);
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| StartError::Failed(format!("Could not open the helper log: {error}")))?;
    // Where this start's lines begin, so only they are read for problems.
    let log_start = log.metadata().map(|meta| meta.len()).unwrap_or(0);
    // The last stop is read while the offset is still its own.
    let _ = super::state::stop_problem(paths);
    LOG_START.store(log_start, Ordering::Relaxed);
    let (file_transfers_arg, effective_sound) = helper_file_transfers_and_sound(spec, read_only);
    let quality = crate::remote_screen::gate::remote_screen_quality(paths);
    let mut command = crate::platform::process::background_command(&binary);
    command
        .arg(format!("--port={port}"))
        .arg("--framerate=60")
        // CDXC:RemoteScreen 2026-12-22 in gate.rs (`Quality`): sharper motion than `ultrafast`.
        .arg("--preset=screen")
        .arg(format!("--motion-framerate={}", quality.motion_framerate()))
        .arg(format!(
            "--roomy-motion-framerate={}",
            quality.roomy_motion_framerate()
        ))
        .arg("--enable-resize=false")
        .arg(format!("--file-transfers={file_transfers_arg}"))
        .arg(format!("--read-only={read_only}"))
        .arg(format!("--ghostex-sound={effective_sound}"))
        .args(crate::remote_screen::mic::helper_start_args(paths))
        .env("VOXL_PASSWORD", &password)
        .env("GHOSTEX_SCREEN_EXIT_ON_STDIN_EOF", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log));
    if let Some(window_id) = spec.scope.window_id {
        command.arg(format!("--window={window_id}"));
        if spec.scope.lock_window_scope {
            command.arg("--allow-display-switch=false");
        }
    } else if let Some(display) = spec.scope.display.as_deref() {
        command.arg(display_flag(display));
    }
    if let Some(flag) = wake_display_flag(spec) {
        command.arg(flag);
    }
    if let Some(max_pixels) = spec.scope.max_pixels {
        command.arg(format!("--max-capture-pixels={max_pixels}"));
    }
    // CDXC:RemoteScreen 2026-12-22 WHY: a second way for the picture to viewers 15 ms away or more,
    // straight over UDP, which keeps 50 to 60 pictures a second where lost packets leave the tunnel
    // 8 to 15 (voxl's src/direct/mod.rs). Only Linux: it was built and measured there, and a
    // program opening a UDP port can make Windows and macOS ask the person at that computer. It
    // reaches viewers on a VPN or Tailscale and computers with a public address. Through home
    // routers both sides must learn their outside address, `--direct-stun=<host:port>`; the relays
    // Easy Connect uses answer that only for tailcat, not for a web page.
    #[cfg(target_os = "linux")]
    command.arg("--direct=true");
    #[cfg(target_os = "linux")]
    {
        command.envs(crate::platform::linux_desktop_env::desktop_display_overrides());
        let token_path = crate::remote_screen::gate::portal_token_path(paths);
        command.arg(format!("--portal-token-file={}", token_path.display()));
    }
    #[cfg(target_os = "macos")]
    command.env("GHOSTEX_SCREEN_GUIDED", "1");
    let mut child = command.spawn().map_err(|error| {
        StartError::Failed(format!("Could not start {}: {error}", binary.display()))
    })?;
    crate::platform::process::end_with_server(child.id());
    let ready_log = log_path.clone();
    let ready = tokio::task::spawn_blocking(move || {
        let mut deadline = Instant::now() + READY_TIMEOUT;
        let mut asked_dialog = false;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Err((child, format!("The screen helper stopped ({status}).")));
            }
            if health_ok(port) {
                return Ok(child);
            }
            if Instant::now() >= deadline {
                if !asked_dialog
                    && crate::remote_screen::diagnose::sharing_dialog_shown(&log_since(
                        &ready_log, log_start,
                    ))
                {
                    asked_dialog = true;
                    deadline += DIALOG_TIMEOUT;
                    continue;
                }
                return Err((
                    child,
                    "The screen helper did not answer in time.".to_string(),
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    })
    .await
    .map_err(|error| StartError::Failed(error.to_string()))?;
    let child = match ready {
        Ok(child) => child,
        Err((mut child, message)) => {
            let _ = child.kill();
            let _ = child.wait();
            trail(&format!("start failed: {message}"));
            let log = log_since(&log_path, log_start);
            let problems = crate::remote_screen::diagnose::from_helper_log(
                &log,
                crate::remote_screen::diagnose::MacContext::of_this_computer(paths),
            );
            if problems.iter().any(|problem| problem.blocking) {
                return Err(StartError::Diagnosed(problems));
            }
            return Err(StartError::Failed(format!(
                "{message} {}",
                crate::remote_screen::diagnose::last_lines(&log)
            )));
        }
    };
    trail("the screen helper is ready");
    let problems: Vec<_> = crate::remote_screen::diagnose::from_helper_log(
        &log_since(&log_path, log_start),
        crate::remote_screen::diagnose::MacContext::of_this_computer(paths),
    )
    .into_iter()
    .filter(|problem| !problem.blocking)
    .collect();
    Ok((
        Capture::new(child, HelperTarget { port, password }),
        problems,
    ))
}

fn free_loopback_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// `/healthz` answers without the password.
fn health_ok(port: u16) -> bool {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    if stream
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut answer = [0u8; 16];
    matches!(stream.read(&mut answer), Ok(count) if count >= 12 && &answer[9..12] == b"200")
}

/// The helper log from byte `start` on (this start's lines).
fn log_since(path: &std::path::Path, start: u64) -> String {
    let bytes = std::fs::read(path).unwrap_or_default();
    let start = usize::try_from(start).unwrap_or(0).min(bytes.len());
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

/// Why the last started helper ended while someone watched, from its lines in the log.
pub(super) fn read_stopped_problem(
    paths: &GxserverPaths,
) -> crate::remote_screen::diagnose::Problem {
    crate::remote_screen::diagnose::stopped(
        &log_since(
            &paths.logs_dir.join(HELPER_LOG_FILE),
            LOG_START.load(Ordering::Relaxed),
        ),
        crate::remote_screen::diagnose::MacContext::of_this_computer(paths),
    )
}

pub(super) fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::rngs::SysRng
        .try_fill_bytes(&mut buffer)
        .expect("OS RNG failed");
    hex::encode(buffer)
}
