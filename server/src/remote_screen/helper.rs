//! The one running `ghostex-screen` helper: where it is, starting it on a loopback port with a
//! password only gxserver knows, and stopping it.

use std::{
    fs::OpenOptions,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rand::TryRng;
use subtle::ConstantTimeEq;

use crate::paths::GxserverPaths;

/// The helper's file name beside gxserver.
const HELPER_STEM: &str = "ghostex-screen";
/// Overrides where the helper is, for a test build.
const HELPER_PATH_VARIABLE: &str = "GHOSTEX_SCREEN_HELPER";
/// The helper's log in gxserver's logs folder (`ghostex logs --file <it>`): what the helper writes,
/// and gxserver's own [`trail`] lines.
pub(crate) const HELPER_LOG_FILE: &str = "remote-screen-helper.log";
/// How long a starting helper has to answer its health check.
const READY_TIMEOUT: Duration = Duration::from_secs(15);
/// How much longer it has while the desktop's screen sharing dialog (GNOME, KDE) waits for someone
/// at this computer. The viewers wait 80 seconds for a start
/// (apps/desktop/src/app/window/remote_screen/window.rs, the phone's src/remoteScreen/api.ts).
const DIALOG_TIMEOUT: Duration = Duration::from_secs(55);
const STATS_TIMEOUT: Duration = Duration::from_secs(2);

/// What a viewer needs to reach the running helper through gxserver.
#[derive(Clone, Debug)]
pub(crate) struct ScreenSessionInfo {
    pub(crate) ticket: String,
    pub(crate) view_only: bool,
    pub(crate) started_at_ms: u64,
    pub(crate) display: Option<String>,
    pub(crate) max_pixels: Option<u64>,
    pub(crate) viewer_device_id: Option<String>,
    pub(crate) viewer_name: Option<String>,
    /// What works only in part on this stream (watch without control), for every viewer joining it.
    pub(crate) problems: Vec<super::diagnose::Problem>,
}

/// Where the proxy sends a request that carried the right ticket.
#[derive(Clone, Debug)]
pub(crate) struct HelperTarget {
    pub(crate) port: u16,
    pub(crate) password: String,
}

struct Capture {
    child: Child,
    target: HelperTarget,
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct RunningHelper {
    capture: Option<Capture>,
    last_viewer: Instant,
    viewer_waiting: bool,
    info: ScreenSessionInfo,
}

static RUNNING: Mutex<Option<RunningHelper>> = Mutex::new(None);
/// gxserver's logs folder, for [`trail`] (set as gxserver starts, watch.rs).
static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
/// One start at a time, so two viewers asking together share one helper.
static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug)]
pub(crate) enum StartError {
    HelperMissing,
    Failed(String),
    /// The helper stopped, and its log says why.
    Diagnosed(Vec<super::diagnose::Problem>),
}

pub(crate) struct StartOptions {
    pub(crate) view_only: bool,
    pub(crate) file_transfers: bool,
    /// Viewers may hear this computer; changed while the helper runs with [`sync_sound`].
    pub(crate) sound: bool,
    pub(crate) display: Option<String>,
    /// Stream a smaller copy of a display with more pixels than this (a phone asks for about
    /// 1080p); `None` streams the display's own size.
    pub(crate) max_pixels: Option<u64>,
    pub(crate) viewer_device_id: Option<String>,
    pub(crate) viewer_name: Option<String>,
}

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

fn running() -> std::sync::MutexGuard<'static, Option<RunningHelper>> {
    RUNNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The helper gxserver starts: `GHOSTEX_SCREEN_HELPER`, else on macOS the package's
/// `GhostexScreen.app`, else `ghostex-screen` in the package's `bin` folder.
///
/// CDXC:RemoteScreen 2026-12-16 WHY: on macOS gxserver runs as `GhostexServer.app/Contents/MacOS/gxserver`,
/// so a lookup beside its own executable searched inside that bundle and never found the helper
/// (#1702). The helper ships as `GhostexScreen.app` in the gxserver package, a bundle of its own so
/// macOS keeps its Screen Recording and Accessibility grants across updates
/// (package-macos-gxserver-bundles.sh), and is found from the package's `bin` folder the way the
/// tray helper is (server/src/tray/supervisor.rs).
pub(crate) fn helper_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(HELPER_PATH_VARIABLE) {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let bin_dir = crate::ghostex_cli::launchers::package_bin_dir(&exe)?;
    #[cfg(target_os = "macos")]
    {
        let package = bin_dir.parent()?;
        let bundle = package.join("GhostexScreen.app");
        let executable = format!("Contents/MacOS/{HELPER_STEM}");
        if bundle.join(&executable).is_file() {
            if !package
                .ancestors()
                .any(|p| p.extension().is_some_and(|e| e == "app"))
            {
                return Some(bundle.join(executable));
            }
            return standalone_screen_bundle(&bundle)
                .inspect_err(|error| trail(&format!("could not prepare GhostexScreen: {error}")))
                .ok()
                .map(|app| app.join(executable));
        }
    }
    let beside = bin_dir.join(format!("{HELPER_STEM}{}", std::env::consts::EXE_SUFFIX));
    beside.is_file().then_some(beside)
}

/// CDXC:RemoteScreen 2026-12-20 WHY: even with ghostex-screen as the responsible process,
/// tccd attributes ScreenCapture to the outermost Ghostex.app and Accessibility to the inner
/// GhostexScreen.app (#1840). Run both permission probes and streams from the same standalone
/// signed bundle. Refresh it once per server, atomically so a restart never sees a partial app.
#[cfg(target_os = "macos")]
fn standalone_screen_bundle(source: &std::path::Path) -> std::io::Result<PathBuf> {
    use std::{ffi::CString, io, os::unix::ffi::OsStrExt};
    static READY: Mutex<bool> = Mutex::new(false);
    let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
    let root = crate::ghostex_cli::rpc::ghostex_data_home().join("remote-screen.noindex");
    let app = root.join("GhostexScreen.app");
    if *ready && app.join("Contents/MacOS/ghostex-screen").is_file() {
        return Ok(app);
    }
    std::fs::create_dir_all(&root)?;
    let staging = tempfile::tempdir_in(&root)?;
    let copy = staging.path().join("GhostexScreen.app");
    let status = crate::platform::process::background_command("/usr/bin/ditto")
        .arg(source)
        .arg(&copy)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!("ditto exited with {status}")));
    }
    if app.try_exists()? {
        super::permissions::remember_previous(&app);
        let from = CString::new(copy.as_os_str().as_bytes())?;
        let to = CString::new(app.as_os_str().as_bytes())?;
        // SAFETY: both paths are live NUL-terminated strings. The old copy goes into staging.
        if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
            return Err(io::Error::last_os_error());
        }
    } else {
        std::fs::rename(copy, &app)?;
    }
    *ready = true;
    Ok(app)
}

mod recovery;
pub(super) use recovery::{refresh, waiting};

pub(crate) fn current() -> Option<ScreenSessionInfo> {
    let mut guard = running();
    let session = guard.as_mut()?;
    if session
        .capture
        .as_mut()
        .is_some_and(|c| !matches!(c.child.try_wait(), Ok(None)))
    {
        // macOS can terminate the process as the grant changes. Keep the ticket until
        // the next fresh check can distinguish a revocation from a crash.
        if !cfg!(target_os = "macos") {
            *guard = None;
            return None;
        }
    }
    Some(session.info.clone())
}

impl RunningHelper {
    fn matches(&self, ticket: &str) -> bool {
        let expected = self.info.ticket.as_bytes();
        ticket.len() == expected.len() && bool::from(ticket.as_bytes().ct_eq(expected))
    }
}

fn live_target(ticket: Option<&str>) -> Option<HelperTarget> {
    let mut guard = running();
    let session = guard.as_mut()?;
    if ticket.is_some_and(|ticket| !session.matches(ticket)) {
        return None;
    }
    let capture = session.capture.as_mut()?;
    if !matches!(capture.child.try_wait(), Ok(None)) {
        if !cfg!(target_os = "macos") {
            *guard = None;
        }
        return None;
    }
    Some(capture.target.clone())
}

pub(crate) fn target_for_ticket(ticket: &str) -> Option<HelperTarget> {
    live_target(Some(ticket))
}

pub(crate) fn active_target() -> Option<HelperTarget> {
    live_target(None)
}

/// Lets the running helper's viewers hear this computer, or stops their sound at once.
///
/// CDXC:RemoteScreen 2026-12-17 WHY: a line on the helper's stdin, not one of its HTTP routes: the
/// viewer reaches those through the ticket proxy (proxy.rs), and whoever is watching must not be
/// able to turn the sound back on.
/// SEE-ALSO: apps/screen-helper/src/main.rs (`SOUND_FLAG`).
pub(crate) fn sync_sound(paths: &GxserverPaths) {
    if let Some(stdin) = running()
        .as_mut()
        .and_then(|helper| helper.capture.as_mut()?.child.stdin.as_mut())
    {
        // Read under the same lock as the write: two callers at once must not leave the helper with
        // the older choice.
        let on = super::gate::remote_screen_sound_enabled(paths);
        let line: &[u8] = if on { b"sound on\n" } else { b"sound off\n" };
        let _ = stdin.write_all(line).and_then(|()| stdin.flush());
    }
}

/// Gives the running helper this computer's Remote screen quality (`remoteScreenQuality`), which
/// it applies to the next frame (apps/screen-helper/src/main.rs `MOTION_FRAMERATE_LINE`).
pub(crate) fn sync_quality(paths: &GxserverPaths) {
    if let Some(stdin) = running()
        .as_mut()
        .and_then(|helper| helper.capture.as_mut()?.child.stdin.as_mut())
    {
        let quality = super::gate::remote_screen_quality(paths);
        let line = format!(
            "motion-framerate {} {}\n",
            quality.motion_framerate(),
            quality.roomy_motion_framerate()
        );
        let _ = stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush());
    }
}

/// Whether a viewer of the running helper has its sound on now; `None` when the helper does not
/// answer within `STATS_TIMEOUT`.
pub(crate) async fn viewer_listening() -> Option<bool> {
    let target = active_target()?;
    let stats = request_helper(&target, axum::http::Method::GET, "/stats", None);
    let Ok(Ok((200, _, body))) = tokio::time::timeout(STATS_TIMEOUT, stats).await else {
        return None;
    };
    let stats: serde_json::Value = serde_json::from_slice(&body).ok()?;
    Some(stats.get("clients")?.as_array()?.iter().any(|client| {
        client
            .get("audio")
            .and_then(serde_json::Value::as_u64)
            .is_some_and(|mode| mode != 0)
    }))
}

/// Sends an authenticated HTTP request to the running loopback helper.
pub(crate) async fn request_helper(
    target: &HelperTarget,
    method: axum::http::Method,
    path_and_query: &str,
    json_body: Option<&serde_json::Value>,
) -> Result<(u16, Vec<(String, String)>, Vec<u8>), String> {
    use axum::body::{to_bytes, Body};
    use base64::Engine as _;
    use hyper_util::rt::TokioIo;

    let stream = tokio::net::TcpStream::connect(("127.0.0.1", target.port))
        .await
        .map_err(|e| format!("connect helper: {e}"))?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| format!("helper handshake: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!(":{}", target.password))
    );
    let body_bytes = match json_body {
        Some(v) => serde_json::to_vec(v).map_err(|e| format!("encode helper body: {e}"))?,
        None => Vec::new(),
    };
    let mut builder = axum::http::Request::builder()
        .method(method)
        .uri(path_and_query)
        .header("host", format!("127.0.0.1:{}", target.port))
        .header("authorization", auth);
    if json_body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Body::from(body_bytes))
        .map_err(|e| format!("build helper request: {e}"))?;
    let resp = sender
        .send_request(req)
        .await
        .map_err(|e| format!("helper request failed: {e}"))?;
    let status = resp.status().as_u16();
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| {
            Some((
                k.as_str().to_ascii_lowercase(),
                v.to_str().ok()?.to_string(),
            ))
        })
        .collect();
    let bytes = to_bytes(Body::new(resp.into_body()), 64 << 20)
        .await
        .map_err(|e| format!("read helper body: {e}"))?
        .to_vec();
    Ok((status, headers, bytes))
}

/// Starts the helper, or returns the session already running.
pub(crate) async fn start(
    paths: &GxserverPaths,
    options: StartOptions,
) -> Result<ScreenSessionInfo, StartError> {
    start_viewer(paths, options, None).await
}

pub(super) async fn start_viewer(
    paths: &GxserverPaths,
    options: StartOptions,
    grants: Option<super::permissions::Permissions>,
) -> Result<ScreenSessionInfo, StartError> {
    let _starting = STARTING.lock().await;
    if grants.is_some() && !super::gate::remote_screen_enabled(paths) {
        return Err(StartError::Failed("Remote screen is off.".into()));
    }
    if let Some(info) = current() {
        // CDXC:RemoteScreen 2026-11-26 WHY: one helper streams one size, so a viewer asking for
        // another (the phone's ~1080p after the desktop's full size, or view-only) restarts it with
        // a new ticket and the earlier viewer's stream ends. Two viewers at once at different sizes
        // is later work (a second helper, or voxl streaming two sizes).
        if info.view_only == options.view_only
            && info.display == options.display
            && info.max_pixels == options.max_pixels
        {
            if let Some(now) = grants {
                if let Some(s) = running().as_mut() {
                    s.update_notice(now);
                    if !now.screen_recording {
                        s.viewer_waiting = false;
                        s.capture.take();
                        s.last_viewer = Instant::now();
                    }
                    return Ok(s.info.clone());
                }
            }
            return Ok(info);
        }
        stop();
    }
    let (capture, problems) = if grants.is_some_and(|p| !p.screen_recording) {
        (None, Vec::new())
    } else {
        let (capture, problems) = launch(paths, &options).await?;
        (Some(capture), problems)
    };
    let ticket = random_hex(32);
    let info = ScreenSessionInfo {
        ticket,
        view_only: options.view_only,
        started_at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0),
        display: options.display,
        max_pixels: options.max_pixels,
        viewer_device_id: options.viewer_device_id,
        viewer_name: options.viewer_name,
        problems,
    };
    if grants.is_some() && !super::gate::remote_screen_enabled(paths) {
        return Err(StartError::Failed("Remote screen is off.".into()));
    }
    let mut session = RunningHelper {
        capture,
        last_viewer: Instant::now(),
        viewer_waiting: false,
        info,
    };
    if let Some(now) = grants {
        session.update_notice(now);
    }
    let info = session.info.clone();
    *running() = Some(session);
    sync_sound(paths);
    Ok(info)
}

async fn launch(
    paths: &GxserverPaths,
    options: &StartOptions,
) -> Result<(Capture, Vec<super::diagnose::Problem>), StartError> {
    use_logs_dir(paths);
    let Some(binary) = helper_binary() else {
        trail("start refused: this Ghostex has no screen helper");
        return Err(StartError::HelperMissing);
    };
    trail(&format!(
        "starting the screen helper for {} ({}{})",
        options.viewer_name.as_deref().unwrap_or("a viewer"),
        binary.display(),
        if options.view_only { ", view only" } else { "" }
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
    let file_transfers_arg = if !options.file_transfers {
        "none"
    } else if options.view_only {
        "download"
    } else {
        "upload,download"
    };
    let quality = super::gate::remote_screen_quality(paths);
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
        .arg(format!("--read-only={}", options.view_only))
        .arg(format!("--ghostex-sound={}", options.sound))
        .env("VOXL_PASSWORD", &password)
        .env("GHOSTEX_SCREEN_EXIT_ON_STDIN_EOF", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log));
    if let Some(display) = options.display.as_deref() {
        command.arg(format!("--display={display}"));
    }
    if let Some(max_pixels) = options.max_pixels {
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
        let token_path = super::gate::portal_token_path(paths);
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
                    && super::diagnose::sharing_dialog_shown(&log_since(&ready_log, log_start))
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
            let problems = super::diagnose::from_helper_log(&log);
            if problems.iter().any(|problem| problem.blocking) {
                return Err(StartError::Diagnosed(problems));
            }
            return Err(StartError::Failed(format!("{message} {}", log_tail(&log))));
        }
    };
    trail("the screen helper is ready");
    let problems: Vec<_> = super::diagnose::from_helper_log(&log_since(&log_path, log_start))
        .into_iter()
        .filter(|problem| !problem.blocking)
        .collect();
    Ok((
        Capture {
            child,
            target: HelperTarget { port, password },
        },
        problems,
    ))
}

pub(crate) fn stop() -> bool {
    running().take().is_some()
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

fn log_tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().rev().take(5).collect();
    lines.into_iter().rev().collect::<Vec<_>>().join(" | ")
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::rngs::SysRng
        .try_fill_bytes(&mut buffer)
        .expect("OS RNG failed");
    hex::encode(buffer)
}
