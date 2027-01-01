// C4 light split: CEF runtime lifecycle -- init/shutdown, the
// App/BrowserProcessHandler/FocusHandler/KeyboardHandler registrations
// (including the OnSetFocus native-focus-arbitration contract described in
// the moved comments; do not reorder those blocks), and the origin-matching
// helpers `shutdown` and the permission handler depend on. Pure move out of
// `cef/shell.rs`. See docs/2026-08-22/repo-restructure/SPLITS.md C4.
use super::*;

/// When something first asked for the runtime (a web view about to be shown) and when
/// `initialize` began, for the `gpui.cefRuntime.ready` line.
static CEF_FIRST_REQUESTED_AT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
static CEF_INITIALIZE_STARTED_AT: std::sync::OnceLock<std::time::Instant> =
    std::sync::OnceLock::new();

/// CDXC:CefRuntime 2026-11-11 WHY:
/// A page that took more than ten seconds to open on an overloaded Mac left no trace of whether
/// Chromium's start was the slow step. One always-kept line in the host lifecycle log says how long
/// the runtime took to be ready, from the first request for it and from the start of `initialize`
/// (the page open's own steps are `gpui.visualPage.openTiming`, open_timing.rs).
fn log_runtime_ready() {
    let since = |at: &std::sync::OnceLock<std::time::Instant>| {
        at.get().map(|at| at.elapsed().as_millis() as u64)
    };
    crate::support_logs::append_always(
        crate::support_logs::GpuiSupportLog::HostLifecycle,
        "gpui.cefRuntime.ready",
        serde_json::json!({
            "sinceFirstRequestMs": since(&CEF_FIRST_REQUESTED_AT),
            "sinceInitializeMs": since(&CEF_INITIALIZE_STARTED_AT),
        }),
    );
}

pub fn initialize(cx: &gpui::App) -> Result<()> {
    let state = CEF_RUNTIME.get_or_init(|| Mutex::new(CefRuntimeState::NotStarted));
    let mut state = state
        .lock()
        .expect("CEF runtime mutex should not be poisoned");
    match &*state {
        CefRuntimeState::Active { .. } => return Ok(()),
        CefRuntimeState::InitFailed { error, .. } => anyhow::bail!("{error}"),
        CefRuntimeState::NotStarted => {}
    }
    CEF_INITIALIZE_STARTED_AT.get_or_init(std::time::Instant::now);
    CEF_SHUTDOWN_IN_PROGRESS.store(false, Ordering::Release);

    crate::crash_report::note_cef_version(env!("GHOSTEX_CEF_VERSION"));
    crate::crash_report::note_cef_phase("loadLibraryStart");
    let args = cef::args::Args::new();
    let platform_runtime = platform::load_cef_runtime()?;
    crate::crash_report::note_cef_phase("loadLibraryDone");
    let loaded_library = platform_runtime.library_path();
    *CEF_LOADED_LIBRARY
        .lock()
        .expect("CEF loaded library mutex should not be poisoned") = loaded_library.clone();

    if cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0).is_null() {
        let message = unsupported_cef_api_message(loaded_library.as_deref());
        // The refused library stays loaded (Windows cannot swap a loaded DLL, and Linux cannot
        // unload libcef), and nothing may call into it with this build's API, so this is the end of the
        // web runtime for this process, like a failed `cef::initialize` (GitHub #724).
        CEF_INIT_FAILED.store(true, Ordering::Release);
        *CEF_LIBRARY_REFUSED
            .lock()
            .expect("CEF refused library mutex should not be poisoned") = Some(message.clone());
        *CEF_START_ERROR
            .lock()
            .expect("CEF start error mutex should not be poisoned") = Some(message.clone());
        *state = CefRuntimeState::InitFailed {
            _platform: Some(platform_runtime),
            _app: None,
            error: message.clone(),
        };
        anyhow::bail!(message);
    }
    platform::install_application_hooks();

    let mut app = GhostexGpuiCefApp::new();
    let process_exit_code = cef::execute_process(
        Some(args.as_main_args()),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    if process_exit_code >= 0 {
        std::process::exit(process_exit_code);
    }
    crate::crash_report::note_cef_phase("executeProcessDone");

    let root_cache_path = cef_root_cache_path()?;
    drain_pending_workspace_profile_clears(&root_cache_path);
    #[cfg(unix)]
    cleanup_stale_singleton_socket_dir(&root_cache_path);
    super::remote_browser::drain_pending_remote_profile_clears(&root_cache_path);
    /*
    CDXC:Telemetry 2026-06-23-13:18:
    The built-in Default Browser profile and first-party app UI use the app-owned persistent global CEF store, while generated Browser profiles remain memory-backed. Keep CEF file logging disabled and Chromium runtime data out of support-bundle logs.
    */
    let mut settings = cef::Settings {
        no_sandbox: 1,
        external_message_pump: 1,
        cache_path: cef::CefString::from(root_cache_path.to_string_lossy().as_ref()),
        root_cache_path: cef::CefString::from(root_cache_path.to_string_lossy().as_ref()),
        persist_session_cookies: 1,
        log_severity: cef::LogSeverity::DISABLE,
        remote_debugging_port: remote_debugging_port(),
        // Chat extension slots are windowless browsers, and with Windowless web views on every
        // page is (CDXC:CefRuntime 2026-12-09 DECISION in shell/offscreen/mod.rs).
        windowless_rendering_enabled: 1,
        ..Default::default()
    };
    platform::apply_platform_settings(&mut settings);
    let pump_mode = if settings.external_message_pump != 0 {
        "externalPump"
    } else {
        "cefMessageLoop"
    };
    crate::crash_report::note_cef_pump(pump_mode);

    /*
    CDXC:CefRuntime 2026-06-14-15:25:
    The GPUI shell must use Tauri's cef-rs binding path instead of the earlier GhostexCEFBridge.mm browser wrapper. Initialize CEF through cef-rs, keep GPUI as the AppKit loop owner, and scope profile data to the GPUI app so the React sidebar and main browser share a stable Chromium runtime without production-host coupling.

    CDXC:CefRuntime 2026-10-17 WHY:
    GPUI owns the main event loop, so Windows and Linux use CEF's external_message_pump together with BrowserProcessHandler::on_schedule_message_pump_work, and each platform runs the scheduled steps on its main thread. macOS turns the external pump off and runs Chromium's own message loop inside GPUI's NSApplication loop, so Chrome's autofill suggestions can be accepted (GitHub #240; see start_message_loop in cef/macos.rs). Supersedes the 2026-06-14 rule that every platform, macOS included, uses the external pump.

    CDXC:CefRuntime 2026-06-14-16:54:
    CEF can call on_schedule_message_pump_work during cef::initialize before the first browser is created. Install the GPUI pump gate before initialization so those startup callbacks reach the main queue instead of leaving Chromium partially initialized with only helper processes alive.
    */
    platform::install_message_pump(cx);
    let runtime_app = app.clone();
    let start_result = platform::start_cef(Box::new(move || {
        if CEF_INIT_ATTEMPTED.swap(true, Ordering::AcqRel) {
            CEF_INIT_FAILED.store(true, Ordering::Release);
            anyhow::bail!("CEF initialization was already attempted in this process");
        }
        crate::crash_report::note_cef_phase("initializeStart");
        let initialized = cef::initialize(
            Some(args.as_main_args()),
            Some(&settings),
            Some(&mut app),
            std::ptr::null_mut(),
        );
        if initialized != 1 {
            let exit_code = cef::get_exit_code();
            CEF_INIT_FAILED.store(true, Ordering::Release);
            if i64::from(exit_code)
                == i64::from(cef::Resultcode::NORMAL_EXIT_PROCESS_NOTIFIED.get_raw())
            {
                CEF_INIT_FAILED_PROCESS_NOTIFIED.store(true, Ordering::Release);
            }
            crate::crash_report::note_cef_phase("initializeFailed");
            crate::crash_report::note_event(&format!("gpui.cef.exitCode.{exit_code}"));
            platform::invalidate_message_pump();
            #[cfg(target_os = "windows")]
            if exit_code == cef::Resultcode::NORMAL_EXIT_AUTO_DE_ELEVATED.get_raw() {
                std::process::exit(0);
            }
            anyhow::bail!("CEF initialization returned false (exit code {exit_code})");
        }
        // Chromium's `InstallShutdownSignalHandlers()` overwrites Linux's `SIGTERM` handler during
        // `cef::initialize()`, so restore Ghostex's self-pipe handler right after init succeeds.
        #[cfg(target_os = "linux")]
        crate::reinstall_linux_sigterm_handler();
        CEF_INITIALIZED.store(true, Ordering::Release);
        crate::crash_report::note_cef_phase("initializeDone");
        start_cef_devtools_relay();
        Ok(())
    }));

    match start_result {
        Ok(()) => {
            cx.on_app_quit(|_| {
                // GPUI runs this part before dropping windows and polling quit futures
                // (including Windows CEF shutdown). Never block the CEF UI thread here.
                CEF_GLOBAL_REQUEST_CONTEXT.with(|cached| {
                    if let Some(context) = cached.borrow().as_ref() {
                        flush_persistent_cookies(context);
                    }
                });
                flush_workspace_cookies();
                super::remote_browser::flush_remote_browser_cookies();
                async {}
            })
            .detach();
            *state = CefRuntimeState::Active {
                _platform: platform_runtime,
                _app: runtime_app,
            };
            Ok(())
        }
        Err(error) => {
            if CEF_INIT_FAILED.load(Ordering::Acquire) {
                let message = format!("{error:#}");
                *CEF_START_ERROR
                    .lock()
                    .expect("CEF start error mutex should not be poisoned") = Some(message.clone());
                *state = CefRuntimeState::InitFailed {
                    _platform: Some(platform_runtime),
                    _app: Some(runtime_app),
                    error: message,
                };
            }
            Err(error)
        }
    }
}

/// Why CEF cannot start when the loaded libcef refuses this build's API version.
///
/// CDXC:CefRuntime 2026-10-27 WHY:
/// A libcef from an older CEF answers `cef_api_hash(CEF_API_VERSION_LAST)` with NULL ("Request for unsupported CEF API version"), and the `cef_execute_process` call after it then aborts the whole app with SIGTRAP (GitHub #339). Checking the answer turns that into the web runtime's start error. On Linux the library is the one the runtime chose and loaded by path (cef/linux_libcef_loader.rs), which can be a stray libcef.so in a folder `GHOSTEX_CEF_DIR` names, so the message names it.
///
/// CDXC:CefRuntime 2026-11-30 WHY:
/// GitHub #889: on Windows the message named no file ("The loaded Chromium runtime does not support CEF …"), so nobody could tell that the library came from the previous version's folder. Every platform now knows the file it loaded (`PlatformCefRuntime::library_path`, logged with every failed start), and the message says what to do by where that file is: the component Ghostex downloaded is reinstalled from Settings > Browser, and any other copy is a stray one, named so it can be removed. Either way it takes a restart, so the web views show it without Retry (`refused_library_notice`).
fn unsupported_cef_api_message(library: Option<&std::path::Path>) -> String {
    let expected = env!("GHOSTEX_CEF_VERSION");
    #[cfg(target_os = "linux")]
    let found = library.and_then(|library| {
        crate::cef_library_version::libcef_build_version(library)
            .ok()
            .flatten()
    });
    #[cfg(not(target_os = "linux"))]
    let found: Option<String> = None;
    let mismatch = match found {
        Some(found) => format!("is CEF {found}, but this version of Ghostex needs CEF {expected}."),
        None => format!("is not CEF {expected}, the one this version of Ghostex needs."),
    };
    let stray = library.filter(|library| {
        !(crate::cef_component_window::path_is_in_cef_runtime_folder(library)
            && crate::cef_component_window::cef_runtime_is_downloaded_component())
    });
    match stray {
        Some(library) => format!(
            "Ghostex loaded the Chromium runtime at {}, which {mismatch} Remove that old copy, then restart Ghostex.",
            library.display()
        ),
        None => format!(
            "The Chromium runtime Ghostex downloaded {mismatch} Reinstall it in Settings > Browser, then restart Ghostex."
        ),
    }
}

/// The libcef file this process loaded, once `platform::load_cef_runtime` succeeded.
static CEF_LOADED_LIBRARY: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);
/// The notice of a library that refused this build's API version (`unsupported_cef_api_message`).
static CEF_LIBRARY_REFUSED: Mutex<Option<String>> = Mutex::new(None);

/// The libcef file this process loaded, for the start-failure log line. `None` until a start got
/// as far as loading it.
pub fn loaded_library_path() -> Option<std::path::PathBuf> {
    CEF_LOADED_LIBRARY
        .lock()
        .expect("CEF loaded library mutex should not be poisoned")
        .clone()
}

/// Whether this process has loaded libcef. Its files cannot be replaced under it (Windows keeps a
/// loaded DLL locked), and a start that got this far did not fail on a missing or damaged file.
pub fn library_held_by_process() -> bool {
    loaded_library_path().is_some()
}

/// What the web views say when the loaded libcef is not this build's CEF: which file it is and
/// what to do about it. Set together with `init_permanently_failed`.
pub fn refused_library_notice() -> Option<String> {
    CEF_LIBRARY_REFUSED
        .lock()
        .expect("CEF refused library mutex should not be poisoned")
        .clone()
}

static CEF_START_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// A start that `platform::start_cef` ran after `initialize` returned (macOS) failed: keep the
/// loaded framework handles intact (never unload or re-enter `cef::initialize` in this process,
/// GitHub #724) and hand the error to every window waiting for the context.
pub(crate) fn record_deferred_start_failure(error: &anyhow::Error) {
    let message = format!("{error:#}");
    CEF_INIT_FAILED.store(true, Ordering::Release);
    if let Some(state) = CEF_RUNTIME.get() {
        let mut guard = state
            .lock()
            .expect("CEF runtime mutex should not be poisoned");
        let previous = std::mem::replace(&mut *guard, CefRuntimeState::NotStarted);
        *guard = match previous {
            CefRuntimeState::Active { _platform, _app } => CefRuntimeState::InitFailed {
                _platform: Some(_platform),
                _app: Some(_app),
                error: message.clone(),
            },
            CefRuntimeState::InitFailed {
                _platform,
                _app,
                error: existing,
            } => CefRuntimeState::InitFailed {
                _platform,
                _app,
                error: existing,
            },
            CefRuntimeState::NotStarted => CefRuntimeState::InitFailed {
                _platform: None,
                _app: None,
                error: message.clone(),
            },
        };
    }
    *CEF_START_ERROR
        .lock()
        .expect("CEF start error mutex should not be poisoned") = Some(message);
}

/// The error of a CEF start that failed, if any. Non-consuming so every workspace window waiting
/// for startup observes it and stops polling.
pub fn runtime_start_error() -> Option<String> {
    CEF_START_ERROR
        .lock()
        .expect("CEF start error mutex should not be poisoned")
        .clone()
}

/// True once `cef::initialize` has failed in this process: CEF cannot be initialized a second time
/// in the same process, so browser features stay off until Ghostex restarts.
pub fn init_permanently_failed() -> bool {
    CEF_INIT_FAILED.load(Ordering::Acquire)
}

/// True when `cef::initialize` failed with `NORMAL_EXIT_PROCESS_NOTIFIED` (another Ghostex
/// instance already holds the browser profile lock).
pub fn init_failed_process_notified() -> bool {
    CEF_INIT_FAILED_PROCESS_NOTIFIED.load(Ordering::Acquire)
}

pub fn context_initialized() -> bool {
    CEF_CONTEXT_INITIALIZED.load(Ordering::Acquire)
}

/// `max_time_slice_` of CEF's external pump is 10 ms; a step at least this long may have been cut off.
#[cfg(any(target_os = "windows", target_os = "linux"))]
const PUMP_FULL_STEP: std::time::Duration = std::time::Duration::from_millis(9);

#[cfg(any(target_os = "windows", target_os = "linux"))]
thread_local! {
    static PUMP_STEP_WAS_FULL: Cell<bool> = const { Cell::new(false) };
}

/// Runs one step of Chromium's work and notes whether it may have been cut off.
///
/// CDXC:CefRuntime 2026-12-25 WHY:
/// `do_message_loop_work` stops after 10 ms with tasks still waiting (`MessagePumpExternal::Run` in CEF's browser_message_loop.cc) and does not ask for another call. Until that call comes, Chromium counts it as promised and asks for nothing more, whatever arrives. The relaxed idle caps (1 s with a page visible, 30 s without) then left the whole browser asleep: the first page took up to 34 seconds, and with no page visible an agent waited 25 to 35 seconds for an answer. A step shorter than the slice ended because nothing was left, so only then may the pump sleep long. A window of time after the last request is not enough: one long task or a long run of full steps outlasts it.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) fn run_pump_step() {
    let started = std::time::Instant::now();
    cef::do_message_loop_work();
    PUMP_STEP_WAS_FULL.set(started.elapsed() >= PUMP_FULL_STEP);
}

/// Whether the last step may have left work behind (`run_pump_step`).
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) fn pump_may_have_leftover_work() -> bool {
    PUMP_STEP_WAS_FULL.get() || has_pending_download_closes()
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CefPumpPageCounts {
    pub(crate) visible: usize,
    #[cfg(target_os = "linux")]
    pub(crate) visible_windowed: usize,
}

/// Counts visible browser pages (and visible windowed native-view pages) on the main thread so the
/// Windows and Linux external CEF message pumps can relax their fallback safety cap when idle or
/// dormant without starving Chromium's Linux X11 glib event source.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) fn pump_page_counts() -> CefPumpPageCounts {
    CEF_BROWSERS_BY_NATIVE_VIEW.with(|browsers| {
        let Ok(browsers) = browsers.try_borrow() else {
            return CefPumpPageCounts {
                visible: 1,
                #[cfg(target_os = "linux")]
                visible_windowed: 1,
            };
        };
        HIDDEN_CEF_NATIVE_VIEWS.with(|hidden| {
            let Ok(hidden) = hidden.try_borrow() else {
                return CefPumpPageCounts {
                    visible: browsers.len().max(1),
                    #[cfg(target_os = "linux")]
                    visible_windowed: browsers.len().max(1),
                };
            };
            let mut counts = CefPumpPageCounts::default();
            for &view_key in browsers.keys() {
                if !hidden.contains(&view_key) {
                    counts.visible += 1;
                    #[cfg(target_os = "linux")]
                    if !is_windowless_view_key(view_key as *mut c_void) {
                        counts.visible_windowed += 1;
                    }
                }
            }
            #[cfg(target_os = "linux")]
            if has_pending_linux_deferred_closes() {
                counts.visible += 1;
                counts.visible_windowed += 1;
            }
            counts
        })
    })
}

/// True for an isolated `GHOSTEX_HOME` / test-server run (or an explicit CEF cache override),
/// excluding normal Ghostex installs and Windows portable copies so Widevine and Component Updater
/// stay enabled for normal users.
fn is_isolated_test_cef_profile() -> bool {
    let has_explicit_home = std::env::var_os("GHOSTEX_HOME")
        .is_some_and(|value| !value.is_empty() && std::path::Path::new(&value).is_absolute());
    let has_custom_cef_cache =
        std::env::var_os("GHOSTEX_GPUI_CEF_CACHE_DIR").is_some_and(|value| !value.is_empty());
    has_explicit_home || has_custom_cef_cache
}

/// CDXC:CefRuntime 2026-12-25 WHY:
/// When Ghostex is killed without running `cef::shutdown()`, Chromium leaves its per-instance
/// `<temp_dir>/org.chromium.Chromium.XXXXXX` socket directory behind; on the next launch Chromium
/// unlinks the stale `SingletonSocket` symlink without removing that target directory, leaking one
/// directory per abnormal exit. Before `cef::initialize()`, safely remove the previous target
/// directory if `SingletonLock` points to a dead PID (or the socket has no live listener and is
/// not a brand-new concurrent startup).
#[cfg(unix)]
fn cleanup_stale_singleton_socket_dir(root_cache_path: &std::path::Path) {
    use std::os::unix::fs::MetadataExt as _;

    let Ok(target) = std::fs::read_link(root_cache_path.join("SingletonSocket")) else {
        return;
    };
    if !target.is_absolute() {
        return;
    }
    let Some(socket_dir) = target.parent() else {
        return;
    };
    let Ok(temp_canon) = std::fs::canonicalize(std::env::temp_dir()) else {
        return;
    };
    let Some(socket_dir_parent) = socket_dir.parent() else {
        return;
    };
    let Ok(parent_canon) = std::fs::canonicalize(socket_dir_parent) else {
        return;
    };
    if parent_canon != temp_canon {
        return;
    }
    let Some(name) = socket_dir.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    if !name.starts_with("org.chromium.") {
        return;
    }
    let Ok(dir_meta) = std::fs::symlink_metadata(socket_dir) else {
        return;
    };
    // SAFETY: `getuid` has no preconditions.
    let current_uid = unsafe { libc::getuid() };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() || dir_meta.uid() != current_uid {
        return;
    }

    let lock_pid_alive = singleton_lock_pid(root_cache_path).is_some_and(is_pid_alive);
    if lock_pid_alive {
        // Avoid racing a concurrent Ghostex instance that just created SingletonLock and has not
        // yet finished binding SingletonSocket.
        let recently_modified = dir_meta
            .modified()
            .ok()
            .and_then(|mtime| std::time::SystemTime::now().duration_since(mtime).ok())
            .is_none_or(|age| age < std::time::Duration::from_secs(10));
        if recently_modified {
            return;
        }
    }

    #[cfg(target_os = "linux")]
    if unix_socket_listed_in_proc(&target, socket_dir) {
        return;
    }

    match std::os::unix::net::UnixStream::connect(&target) {
        Ok(_) => return,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) => {}
        Err(_) => return,
    }

    let _ = std::fs::remove_dir_all(socket_dir);
}

#[cfg(unix)]
fn singleton_lock_pid(root_cache_path: &std::path::Path) -> Option<u32> {
    let target = std::fs::read_link(root_cache_path.join("SingletonLock")).ok()?;
    let target = target.to_str()?;
    let (_, pid_str) = target.rsplit_once('-')?;
    pid_str.parse::<u32>().ok()
}

#[cfg(unix)]
fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    // SAFETY: `kill(pid, 0)` only probes process existence without delivering a signal.
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if rc == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(target_os = "linux")]
fn proc_net_unix_path(line: &str) -> Option<&str> {
    let mut rest = line.trim_start();
    for _ in 0..7 {
        let ws = rest.find(char::is_whitespace)?;
        rest = rest[ws..].trim_start();
    }
    let path = rest.trim_end();
    (!path.is_empty()).then_some(path)
}

#[cfg(target_os = "linux")]
fn unix_socket_listed_in_proc(target: &std::path::Path, socket_dir: &std::path::Path) -> bool {
    let Ok(contents) = std::fs::read_to_string("/proc/net/unix") else {
        return false;
    };
    let target_str = target.to_string_lossy();
    let canonical_target = std::fs::canonicalize(socket_dir)
        .ok()
        .and_then(|dir| target.file_name().map(|name| dir.join(name)));
    let canonical_str = canonical_target.as_ref().map(|path| path.to_string_lossy());
    contents.lines().skip(1).any(|line| {
        let Some(path) = proc_net_unix_path(line) else {
            return false;
        };
        path == target_str.as_ref() || canonical_str.as_deref().is_some_and(|canon| path == canon)
    })
}

struct CefRuntimeDemand {
    sender: futures::channel::mpsc::UnboundedSender<()>,
    receiver: Mutex<Option<futures::channel::mpsc::UnboundedReceiver<()>>>,
}

static CEF_RUNTIME_DEMAND: OnceLock<CefRuntimeDemand> = OnceLock::new();

fn runtime_demand() -> &'static CefRuntimeDemand {
    CEF_RUNTIME_DEMAND.get_or_init(|| {
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        CefRuntimeDemand {
            sender,
            receiver: Mutex::new(Some(receiver)),
        }
    })
}

/// CDXC:CefRuntime 2026-09-19 DECISION:
/// User: defer CEF at launch so startup is as fast as possible, and start it when it is actually needed.
/// Browser creation is the one place that knows a web view is wanted right now, and it runs inside app updates, so it only signals here; the app's listener starts the runtime on its next turn and the existing "not yet" retry paths create the view once the context is ready.
pub fn request_runtime() {
    if init_permanently_failed() {
        return;
    }
    CEF_FIRST_REQUESTED_AT.get_or_init(std::time::Instant::now);
    let _ = runtime_demand().sender.unbounded_send(());
}

/// The app takes this once at launch and starts CEF on the first signal.
pub fn take_runtime_demand_receiver() -> Option<futures::channel::mpsc::UnboundedReceiver<()>> {
    runtime_demand()
        .receiver
        .lock()
        .expect("CEF runtime demand mutex should not be poisoned")
        .take()
}

/// Adds `feature` to a comma-separated Chromium feature switch
/// (`enable-features` / `disable-features`), keeping any features CEF or the
/// caller already put there.
pub(crate) fn append_chromium_feature(
    command_line: &mut CommandLine,
    switch_name: &str,
    feature: &str,
) {
    let switch_name = CefString::from(switch_name);
    let existing = CefString::from(&command_line.switch_value(Some(&switch_name))).to_string();
    let existing = existing.trim().trim_end_matches(',');
    if existing
        .split(',')
        .map(str::trim)
        .any(|item| item == feature)
    {
        return;
    }
    let features = if existing.is_empty() {
        feature.to_string()
    } else {
        format!("{existing},{feature}")
    };
    command_line.append_switch_with_value(
        Some(&switch_name),
        Some(&CefString::from(features.as_str())),
    );
}

wrap_app! {
    pub(crate) struct GhostexGpuiCefApp;

    impl App {
        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(GhostexGpuiBrowserProcessHandler::new())
        }

        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(GhostexGpuiRenderProcessHandler::new())
        }

        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            /*
            CDXC:CefRuntime 2026-06-14-17:00:
            The GPUI shell is a local app and must not block CEF startup on macOS Keychain prompts or locks. Match production Ghostex's CEF switch set by using Chromium's mock keychain and keeping browser subprocesses foreground-capable for embedded child views.
            */
            if let Some(command_line) = command_line {
                command_line.append_switch(Some(&CefString::from("use-mock-keychain")));
                command_line.append_switch(Some(&CefString::from("enable-fullscreen")));
                command_line.append_switch(Some(&CefString::from("allow-insecure-localhost")));
                // Cap Chromium's HTTP disk cache to 128 MiB per profile so multi-account/workspace
                // profiles (`Default`, `workspace-claude-*`, `workspace-grok-*`, `workspace-ws-*`)
                // do not accumulate multiple GB of HTTP cache. Sign-in cookies and storage stay intact.
                command_line.append_switch_with_value(
                    Some(&CefString::from("disk-cache-size")),
                    Some(&CefString::from("134217728")),
                );
                // Per-OS Chromium switches (e.g. Linux forcing Ozone onto
                // X11 to match the app-wide X11 embedding constraint) stay
                // behind the platform seam like every other OS-specific
                // decision.
                platform::append_platform_command_line_switches(command_line);
                // Linux: ANGLE on Vulkan, only when windowless pages can take GPU frames
                // (offscreen/gpu_frames/).
                offscreen::gpu_frames::append_command_line_switches(command_line);
                /*
                CDXC:CefRuntime 2026-10-23 DECISION:
                User: turn off Chromium's spare page process to save memory; a new site's first page may open slightly slower. Chromium otherwise keeps one idle renderer process (about 105 MB) started ahead of the next page that needs a new process. Added after the platform switches on every OS, so the features they disable (MacAppCodeSignClone on macOS) are kept. A page put to sleep by Auto Sleep (CDXC:SessionSleep in app/web_page_sleep.rs) also starts its process when it is selected again rather than taking the spare one.
                */
                append_chromium_feature(
                    command_line,
                    "disable-features",
                    "SpareRendererForSitePerProcess",
                );
                /*
                CDXC:Browser 2026-11-30 WHY:
                Chromium draws a page's one-tap sign-in (the Federated Credential Management API, which sign-in pages such as Trello's use for Google One Tap) on a Chrome browser window. Every Ghostex page is an embedded (Alloy-style) view with no such window, so CEF 158 has nowhere to put the account chooser (GitHub issues 870 and 871). With the feature off on every OS a page is not offered the API at all and uses its ordinary sign-in button, whose window opens as a sign-in popup (sign_in_popup.rs). Keep it off until embedded pages can show that chooser.
                */
                append_chromium_feature(command_line, "disable-features", "FedCm");
                /*
                CDXC:Browser 2026-12-30 WHY:
                Chromium's `FileChooserMinWindowSize` rejects Save As dialogs and `<input type="file">`
                choosers when `WebContentsBasedCanceller::GetTopLevelWindowSize` is smaller than
                400x300 DIPs. Every Ghostex page is an embedded Alloy view with no Chrome browser
                window, so Chromium reads the child view's own size instead of Ghostex's window. That
                silently cancelled downloads in new tabs (created at 1x1 until GPUI lays them out and
                X11 delivers `ConfigureNotify`) and in any narrow split Browser or Files pane (< 400 px
                wide). Ghostex never lets a page open tiny popup windows (`on_before_popup` opens tabs
                or fixed-size sign-in windows) and guards hidden/unasked pages itself
                (`GhostexHiddenPageDialogHandler`, `hold_hidden_page_download`, `press_allows_download`,
                `tab_downloads`). Disabling this feature sets only the minimum size to 0x0; visibility,
                active-frame and destruction checks in `WebContentsBasedCanceller` remain on.
                */
                append_chromium_feature(
                    command_line,
                    "disable-features",
                    "FileChooserMinWindowSize",
                );
                /*
                CDXC:CefRuntime 2026-12-25 DECISION:
                User (Q6/Q7): keep Widevine and Chromium's Component Updater enabled in normal
                Ghostex installs, and disable Component Updater only in isolated `GHOSTEX_HOME` /
                test-server runs so throwaway test copies do not perform background component
                downloads or leave extra runtime state behind.
                */
                if is_isolated_test_cef_profile() {
                    command_line.append_switch(Some(&CefString::from("disable-component-update")));
                }
            }
        }
    }
}

wrap_browser_process_handler! {
    pub(crate) struct GhostexGpuiBrowserProcessHandler;

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            /*
            CEF's global request context and synchronous browser creation are
            valid only after this callback. cef::initialize returning does not
            imply that Chromium has reached that point, especially with a new
            profile on first launch.
            */
            if !CEF_CONTEXT_INITIALIZED.swap(true, Ordering::AcqRel) {
                crate::crash_report::note_cef_phase("contextInitialized");
                log_runtime_ready();
            }
            if let Some(context) = cef::request_context_get_global_context() {
                turn_off_browser_password_manager(&context);
            }
            browser_context_ready("default");
        }

        fn on_before_child_process_launch(&self, command_line: Option<&mut CommandLine>) {
            if let Some(command_line) = command_line {
                offscreen::note_child_process_launch(command_line);
                command_line.append_switch(Some(&CefString::from("disable-background-mode")));
                command_line.append_switch(Some(&CefString::from(
                    "disable-backgrounding-occluded-windows",
                )));
                // The helper loads libcef.so from this folder (src/bin/ghostex_gpui_cef_helper.rs;
                // CDXC:CefRuntime 2026-12-03 in cef_component_window.rs, `LINUX_CEF_RUNTIME_DIR`).
                #[cfg(target_os = "linux")]
                if let Some(runtime_dir) = crate::cef_component_window::cef_runtime_dir() {
                    command_line.append_switch_with_value(
                        Some(&CefString::from("ghostex-cef-dir")),
                        Some(&CefString::from(runtime_dir.to_string_lossy().as_ref())),
                    );
                }
            }
        }

        fn on_schedule_message_pump_work(&self, delay_ms: i64) {
            platform::schedule_message_pump_work(delay_ms);
        }

        /// CDXC:PlatformSupport 2026-09-28 WHY:
        /// Opening Ghostex while it already ran (the desktop icon, Start menu or taskbar again) started a second process on the same CEF profile; Chromium handed its command line to this instance, and returning 0 here let Chromium open its own "New Tab - Chromium" window with a "Restore pages?" bubble. Ghostex has no Chromium window of its own, so the relaunch is handled here: bring the Ghostex window forward and open nothing.
        fn on_already_running_app_relaunch(
            &self,
            _command_line: Option<&mut CommandLine>,
            _current_directory: Option<&CefString>,
        ) -> c_int {
            platform::activate_running_app();
            1
        }
    }
}

/*
CDXC:FocusRouting 2026-07-09:
Renderer-initiated focus requests (page JS focus()/re-render focus recovery)
must never move AppKit first-responder to a CEF child view: the shared
sidebar re-renders on every gxserver presentation delta, and without this
handler each render pulled key focus away from the active terminal for a few
milliseconds (dropped keystrokes; occasionally permanently until a click).
Native focus for CEF surfaces is exclusively app-owned: user mouse-down via
the AppKit focus subclass, or explicit Rust `focus_native_view` +
`host.set_focus` calls, both of which arrive here as FOCUS_SOURCE_SYSTEM and
stay allowed. Canceling NAVIGATION-source requests does not affect the
page's internal DOM focus, only the native first-responder transfer.
*/
wrap_focus_handler! {
    pub(crate) struct GhostexGpuiCefFocusHandler;

    impl FocusHandler {
        fn on_got_focus(&self, browser: Option<&mut cef::Browser>) {
            // A windowless page takes focus only from the element GPUI focused.
            let native_view = browser
                .and_then(|browser| browser.host())
                .map(|host| host_view_key(&host))
                .filter(|view| !is_windowless_view_key(*view));
            if let Some(native_view) = native_view {
                receive_native_page_focus(native_view);
            }
        }

        fn on_set_focus(
            &self,
            browser: Option<&mut cef::Browser>,
            source: FocusSource,
        ) -> c_int {
            /*
            CDXC:FocusRouting 2026-07-10:
            NAVIGATION-source cancellation alone proved insufficient: a hidden
            titlebar-host page (Tips stays alive after close) requested native
            focus every ~30s through its keep-awake poll, and Chromium
            delivered that renderer-driven request as FOCUS_SOURCE_SYSTEM —
            stranding keyboard focus on an invisible surface until the next
            terminal click. A surface the app has hidden has no focus claim
            from any source, so cancel those requests outright.

            CDXC:FocusRouting 2026-07-10-14:30:
            The hidden-only SYSTEM guard was still insufficient: visible
            background surfaces (a non-active project-workarea page plus the
            sidebar, each running the shared app's blur-recovery focus())
            stole first responder from each other as allowed SYSTEM requests,
            producing a millisecond-cadence focus war that saturated the main
            thread (2026-07-10 beach ball). Every app-owned grant — user
            mouse-down via the focus subclass, Rust `focus_native_view` +
            `host.set_focus`, and the edit-command responder shim — makes the
            CEF view first responder *before* Chromium raises OnSetFocus, so
            the app-owned arbitration rule is: a CEF surface may complete a
            native focus transfer only if it already contains the window's
            first responder. Requests from any surface that does not own the
            responder are renderer-initiated steals and are canceled
            regardless of source or visibility.
            */
            let (native_view, browser_id) = browser
                .map(|browser| {
                    (
                        browser.host().map(|host| host_view_key(&host)),
                        Some(browser.identifier()),
                    )
                })
                .unwrap_or((None, None));
            let hidden = native_view.is_some_and(cef_native_view_is_hidden);
            /*
            CDXC:FocusRouting 2026-12-09 WHY:
            A windowless page owns no native view, so the rules below cannot apply to it. Its element knows: a page takes Chromium's focus only while the element drawing it has GPUI's keyboard focus (`note_windowless_page_focus`, set by a click in the page or an explicit `CefBrowser::focus`), so a hidden or background page's own `focus()` calls never pull the keyboard away from a terminal or the chat.
            */
            if let (Some(view), Some(browser_id)) = (native_view, browser_id)
                && is_windowless_view_key(view)
            {
                // A navigation's focus is taken only by the page the user has in front (the
                // registry), so a page loaded by its URL keeps the keyboard it had.
                let cancel = hidden || !windowless_page_has_focus(browser_id);
                return cancel as c_int;
            }
            let responder_outside = native_view
                .is_some_and(|native_view| !platform::native_view_owns_first_responder(native_view));
            /*
            CDXC:FocusRouting 2026-07-15:
            `native_view_owns_first_responder` cannot prove a SYSTEM request is
            app-owned: Chromium moves its NSView into first-responder position
            before invoking OnSetFocus, so a renderer `focus()` call satisfies
            that check while stealing input from a GPUI terminal. The existing
            active-native-view registry is the non-circular authority. AppKit
            CEF mouseDown and explicit Rust `focus_native_view` calls mark the
            exact browser root before requesting focus; returning focus to the
            GPUI root clears the registry. Reject every request that lacks that
            explicit current ownership, even if Chromium already changed the
            responder underneath us.
            */
            let explicitly_active = native_view
                .is_some_and(|native_view| {
                    active_cef_native_view() == Some(native_view as usize)
                        || (cfg!(any(target_os = "windows", target_os = "linux"))
                            && platform::native_view_owns_first_responder(native_view))
                });
            // CDXC:FocusRouting 2026-09-18 WHY:
            // Linux has no AppKit mouse hook to mark a clicked CEF view active, and `focus_gpui_root_view` clears the registry on every terminal, chat-composer and chrome-input handoff. Like Windows, a SYSTEM request from the view that already holds native focus (checked against the real X11 focus tree above) establishes ownership; requiring the previous registry owner stranded chat input after any sidebar interaction.
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let cancel = hidden || source == FocusSource::NAVIGATION;
            #[cfg(not(any(target_os = "windows", target_os = "linux")))]
            let cancel = hidden
                || responder_outside
                || !explicitly_active
                || source == FocusSource::NAVIGATION;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            if !cancel {
                if let Some(native_view) = native_view {
                    set_active_cef_native_view(native_view as usize);
                }
            }
            crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::TerminalFocus,
                "gpui.terminalFocus.cefNativeFocusRequest",
                serde_json::json!({
                    "browserId": browser_id,
                    "source": format!("{source:?}"),
                    "surfaceHidden": hidden,
                    "responderOutside": responder_outside,
                    "explicitlyActive": explicitly_active,
                    "canceled": cancel,
                }),
            );
            cancel as c_int
        }
    }
}

#[cfg(target_os = "macos")]
type SurfaceKeyOsEvent<'a> = *mut u8;
#[cfg(target_os = "windows")]
type SurfaceKeyOsEvent<'a> = Option<&'a mut cef::sys::MSG>;
#[cfg(target_os = "linux")]
type SurfaceKeyOsEvent<'a> = Option<&'a mut cef::sys::XEvent>;

/// The Cmd+X/C/V presses (their `NSEvent`s) the AppKit clipboard mirror left to a page that owns its
/// clipboard keys, so its OnKeyEvent runs the edit command only for a press nothing else acted on
/// (CDXC:Clipboard 2026-12-21 in GpuiCefAppKitHooks.m).
#[derive(Clone, Default)]
pub(crate) struct ClipboardKeysLeftToPage(StdRc<RefCell<std::collections::VecDeque<usize>>>);

impl ClipboardKeysLeftToPage {
    fn note(&self, key: usize) {
        let mut keys = self.0.borrow_mut();
        // A press the page takes never comes back, so only the latest are kept: enough that a held
        // Cmd+V repeating while the page is busy never pushes out a press still waiting for its answer.
        if keys.len() >= 64 {
            keys.pop_front();
        }
        keys.push_back(key);
    }

    fn take(&self, key: usize) -> bool {
        let mut keys = self.0.borrow_mut();
        let Some(index) = keys.iter().position(|left| *left == key) else {
            return false;
        };
        keys.remove(index);
        true
    }
}

/// macOS: a Cmd+X/C/V press Chromium is handing the page, once the AppKit clipboard mirror has
/// agreed to stay out of it. Windows and Linux pages run Ctrl+X/C/V themselves and have no mirror.
#[cfg(target_os = "macos")]
fn leave_clipboard_key_to_page(os_event: SurfaceKeyOsEvent<'_>) -> Option<usize> {
    (platform::clipboard_edit_command_for_native_event(os_event).is_some()
        && platform::note_clipboard_key_delivered_to_page())
    .then_some(os_event as usize)
}

#[cfg(not(target_os = "macos"))]
fn leave_clipboard_key_to_page(_os_event: SurfaceKeyOsEvent<'_>) -> Option<usize> {
    None
}

/// macOS: the press a key event comes from and the Cmd+X/C/V edit command it stands for.
#[cfg(target_os = "macos")]
fn clipboard_key_press(os_event: &SurfaceKeyOsEvent<'_>) -> Option<(usize, CefEditCommand)> {
    let command = platform::clipboard_edit_command_for_native_event(*os_event)?;
    Some((*os_event as usize, command))
}

#[cfg(target_os = "macos")]
fn main_menu_takes(os_event: SurfaceKeyOsEvent<'_>) -> bool {
    platform::main_menu_takes_key_event(os_event)
}

/// Only macOS has a menu that keys go to.
#[cfg(not(target_os = "macos"))]
fn main_menu_takes(_os_event: SurfaceKeyOsEvent<'_>) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
fn clipboard_key_press(_os_event: &SurfaceKeyOsEvent<'_>) -> Option<(usize, CefEditCommand)> {
    None
}

/*
CDXC:Browser 2026-09-09 SEE-ALSO:
Browser CEF child views own page keystrokes, so history, reload (F5 and primary+R) and non-macOS find must be handled here as well as the GPUI Browser key context in main.rs.
Other pages keep their page-owned shortcuts; Windows and Linux keep the surface zoom commands (Ctrl+= / Ctrl+- / Ctrl+0).
*/
wrap_keyboard_handler! {
    pub(crate) struct GhostexGpuiSurfaceKeyboardHandler {
        zoom_enabled: bool,
        page_metadata_handler: Option<BrowserPageMetadataHandler>,
        // A windowless page: GPUI forwards its keys, and the ones it does not take go back to
        // GPUI's key bindings (offscreen/key_routing.rs).
        windowless: bool,
        // Find for a page without a page metadata handler (`BrowserFindCallbacks`).
        find_sink: Option<BrowserFindSink>,
        // macOS, a windowed page that reads the clipboard itself (the Code view): it gets Cmd+X/C/V
        // first, and the edit command runs only for a press it leaves alone.
        page_clipboard_keys: Option<ClipboardKeysLeftToPage>,
    }

    impl KeyboardHandler {
        fn on_key_event(
            &self,
            browser: Option<&mut cef::Browser>,
            event: Option<&KeyEvent>,
            os_event: SurfaceKeyOsEvent<'_>,
        ) -> c_int {
            if let Some(clipboard_keys) = &self.page_clipboard_keys
                && let (Some(browser), Some(event)) = (browser.as_deref(), event)
                && event.type_ == KeyEventType::RAWKEYDOWN
                && let Some((key, command)) = clipboard_key_press(&os_event)
                && clipboard_keys.take(key)
            {
                // Answered here, so CEF does not offer the chord to the main menu as well.
                edit_command_in_browser(browser, command);
                return 1;
            }
            // CDXC:FocusRouting 2026-12-28 WHY:
            // A windowed page that was clicked holds the keyboard natively, so GPUI never hears a key it leaves alone: Escape did nothing in Catch up until the reader clicked beside its Live page. Taken here and not in `on_pre_key_event`, so the page's own use of Escape comes first. A windowless page's Escape goes back to GPUI below, which can't tell that it came from a text field and closed the whole Catch up or page window from one, so that one is taken here too.
            if let Some(event) = event
                && (!self.windowless || event.focus_on_editable_field != 0)
                && event.type_ == KeyEventType::RAWKEYDOWN
                && event.windows_key_code == 0x1B
                && event.modifiers & key_modifiers() == 0
            {
                let callbacks = self
                    .find_sink
                    .as_ref()
                    .and_then(|sink| sink.borrow().clone());
                if let Some(callbacks) = callbacks {
                    // A video (or another part of the page) that fills the page gives it back first.
                    if let Some(host) = browser.as_deref().and_then(|browser| browser.host())
                        && host.is_fullscreen() != 0
                    {
                        host.exit_fullscreen(0);
                        return 1;
                    }
                    (callbacks.escaped)(event.focus_on_editable_field != 0);
                    return 1;
                }
            }
            // CDXC:Hotkeys 2026-12-12 WHY: User, on a Live page: "when i hit the d key i get
            // 'start dictation' toggling on and off". A 0 here lets CEF hand the key it rebuilt to
            // `[NSApp mainMenu] performKeyEquivalent:`, and CEF has no Fn flag, so a plain "d"
            // matched Edit > Start Dictation (Fn+D), through the key down and through the CHAR
            // that types the letter. Plain typing the page left alone, and every CHAR and key up,
            // is answered here and never reaches a menu; key downs a shortcut could be (Command,
            // Control, Alt, Fn, the F keys, Escape, noted in page_keys.rs) still go on to the
            // menu, so Fn+D still dictates, or else to GPUI. Not to both: a 0 here offered the
            // menu each of them after GPUI had been given it as well, and one Cmd+W closed two tabs.
            if self.windowless
                && let (Some(browser), Some(event)) = (browser, event)
            {
                if event.type_ != KeyEventType::RAWKEYDOWN {
                    return 1;
                }
                page_key_unhandled(browser.identifier(), event.windows_key_code, || {
                    main_menu_takes(os_event)
                });
                return 1;
            }
            0
        }

        fn on_pre_key_event(
            &self,
            browser: Option<&mut cef::Browser>,
            event: Option<&KeyEvent>,
            os_event: SurfaceKeyOsEvent<'_>,
            _is_keyboard_shortcut: Option<&mut c_int>,
        ) -> c_int {
            let Some(event) = event else {
                return 0;
            };
            // Chromium is handing this page the key right now, inside AppKit's dispatch.
            if let Some(clipboard_keys) = &self.page_clipboard_keys
                && event.type_ == KeyEventType::RAWKEYDOWN
                && let Some(key) = leave_clipboard_key_to_page(os_event)
            {
                clipboard_keys.note(key);
            }
            if event.type_ != KeyEventType::RAWKEYDOWN && event.type_ != KeyEventType::KEYDOWN {
                return 0;
            }
            crate::app::gx_store::client_presence::note_key();
            if let Some(browser) = &browser {
                note_typed_in_frame(browser, event);
            }
            let control = cef::sys::cef_event_flags_t::EVENTFLAG_CONTROL_DOWN.0 as u32;
            let command = cef::sys::cef_event_flags_t::EVENTFLAG_COMMAND_DOWN.0 as u32;
            let alt = cef::sys::cef_event_flags_t::EVENTFLAG_ALT_DOWN.0 as u32;
            let shift = cef::sys::cef_event_flags_t::EVENTFLAG_SHIFT_DOWN.0 as u32;
            let modifiers = event.modifiers & key_modifiers();
            crate::app::voice_agent::typing::note_typed_in_page(
                event.windows_key_code,
                modifiers & command != 0,
            );
            let (history_key, history_modifier) = if cfg!(target_os = "macos") {
                (0x59, command)
            } else {
                (0x48, control)
            };
            if event.windows_key_code == history_key && modifiers == history_modifier
                && let Some(handler) = &self.page_metadata_handler {
                    handler(BrowserPageMetadataEvent::HistoryRequested);
                    return 1;
                }
            let primary = if cfg!(target_os = "macos") {
                command
            } else {
                control
            };
            // CDXC:Browser 2026-09-21 WHY:
            // Windows and Linux deliver keys straight to the focused Chromium child window, so the GPUI Find binding never sees Ctrl+F while the page owns the keyboard. macOS reaches that binding through AppKit key equivalents, so raising it here too would be a second path for the same chord.
            if cfg!(not(target_os = "macos"))
                && event.windows_key_code == 0x46
                && modifiers == primary
            {
                if let Some(handler) = &self.page_metadata_handler {
                    handler(BrowserPageMetadataEvent::FindRequested);
                    return 1;
                }
                let callbacks = self
                    .find_sink
                    .as_ref()
                    .and_then(|sink| sink.borrow().clone());
                if let Some(callbacks) = callbacks {
                    (callbacks.requested)();
                    return 1;
                }
            }
            // The Annotate hotkey in a Browser page (CDXC:Docs 2026-11-14 DECISION in
            // packages/settings-catalog/src/hotkey_definitions.rs) and the Settings hotkey in any
            // page: a focused page owns its keys on Windows and Linux, and on macOS when no GPUI
            // binding took the chord first.
            if let Some(handler) = &self.page_metadata_handler {
                use crate::app::shell_hotkeys::{
                    ANNOTATE_PAGE_CHORD, PAGE_CHORD_ALT, PAGE_CHORD_COMMAND, PAGE_CHORD_CONTROL,
                    PAGE_CHORD_SHIFT, SETTINGS_PAGE_CHORD,
                };
                let pressed = |chord: &std::sync::Mutex<Option<(i32, u32)>>| {
                    let Some((code, chord)) = chord.lock().ok().and_then(|chord| *chord) else {
                        return false;
                    };
                    let flag = |bit: u32, flag: u32| if chord & bit != 0 { flag } else { 0 };
                    let wanted = flag(PAGE_CHORD_CONTROL, control)
                        | flag(PAGE_CHORD_ALT, alt)
                        | flag(PAGE_CHORD_SHIFT, shift)
                        | flag(PAGE_CHORD_COMMAND, command);
                    event.windows_key_code == code && modifiers == wanted
                };
                if pressed(&ANNOTATE_PAGE_CHORD) {
                    handler(BrowserPageMetadataEvent::AnnotateRequested);
                    return 1;
                }
                if pressed(&SETTINGS_PAGE_CHORD) {
                    handler(BrowserPageMetadataEvent::SettingsRequested);
                    return 1;
                }
                // The question keys (CDXC:Hotkeys 2026-12-03 DECISION in
                // packages/settings-catalog/src/hotkey_definitions.rs): caught before the page,
                // so a Live page's window steps its questions with them while its page has the
                // keyboard, on every platform.
                let bit = |flag: u32, bit: u32| if modifiers & flag != 0 { bit } else { 0 };
                let chord_modifiers = bit(control, PAGE_CHORD_CONTROL)
                    | bit(alt, PAGE_CHORD_ALT)
                    | bit(shift, PAGE_CHORD_SHIFT)
                    | bit(command, PAGE_CHORD_COMMAND);
                if let Some(action_id) = crate::app::shell_hotkeys::question_step_page_chord(
                    event.windows_key_code,
                    chord_modifiers,
                ) {
                    handler(BrowserPageMetadataEvent::QuestionStepRequested(action_id));
                    return 1;
                }
            }
            /*
            CDXC:ContextMenus 2026-12-15 WHY:
            Ghostex's right-click menu for a page never takes the keyboard (a non-activating popup on macOS and Windows; on Linux X focus stays on the page or its window), so an Escape typed while it was open reached only the page and the menu stayed. The page's owner closes its menu here; the page still gets the key, since only the owner knows whether a menu is open.
            */
            if event.windows_key_code == 0x1B
                && modifiers == 0
                && let Some(handler) = &self.page_metadata_handler
            {
                handler(BrowserPageMetadataEvent::EscapePressed);
            }
            let reload_chord = (event.windows_key_code == 0x74 && modifiers == 0)
                || (event.windows_key_code == 0x52 && modifiers == primary);
            if reload_chord && self.page_metadata_handler.is_some()
                && let Some(browser) = browser.as_deref() {
                    browser.reload();
                    return 1;
                }
            // CDXC:Hotkeys 2026-12-10 WHY: Linux, like Windows, gives the page's keys to its
            // Chromium child window before any GPUI binding, so Ctrl+= / Ctrl+- / Ctrl+0 zoom the
            // page here on both (a Live page's zoom, asked for on macOS "like i can on windows").
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            if event.type_ == KeyEventType::RAWKEYDOWN
                && self.zoom_enabled
                && modifiers & control != 0
                && modifiers & (alt | command) == 0
            {
                let zoom = match event.windows_key_code {
                    0xBB => ZoomCommand::IN,
                    0xBD => ZoomCommand::OUT,
                    0x30 => ZoomCommand::RESET,
                    _ => return 0,
                };
                if let Some(host) = browser.and_then(|browser| browser.host()) {
                    host.zoom(zoom);
                    return 1;
                }
            }
            // A windowless page on macOS has no AppKit responder to zoom it (CDXC:Hotkeys
            // 2026-07-14 in native_view.rs), so Cmd+= / Cmd+- / Cmd+0 zoom it here.
            #[cfg(target_os = "macos")]
            if self.windowless
                && event.type_ == KeyEventType::RAWKEYDOWN
                && self.zoom_enabled
                && modifiers & command != 0
                && modifiers & (alt | control) == 0
            {
                let zoom = match event.windows_key_code {
                    0xBB => ZoomCommand::IN,
                    0xBD => ZoomCommand::OUT,
                    0x30 => ZoomCommand::RESET,
                    _ => return 0,
                };
                if let Some(host) = browser.and_then(|browser| browser.host()) {
                    host.zoom(zoom);
                    return 1;
                }
            }
            0
        }
    }
}

/// The modifier keys of a page's key event.
fn key_modifiers() -> u32 {
    use cef::sys::cef_event_flags_t as flag;
    (flag::EVENTFLAG_CONTROL_DOWN.0
        | flag::EVENTFLAG_COMMAND_DOWN.0
        | flag::EVENTFLAG_ALT_DOWN.0
        | flag::EVENTFLAG_SHIFT_DOWN.0) as u32
}

/// `find_sink` gives every windowed page a handler, so Ctrl+F (Windows and Linux) and an Escape the
/// page left alone reach its owner even without a page metadata handler; every other key it leaves
/// to the page.
/// `page_owns_clipboard_keys` matters only on macOS for a windowed page.
pub(crate) fn surface_keyboard_handler(
    zoom_enabled: bool,
    page_metadata_handler: Option<BrowserPageMetadataHandler>,
    windowless: bool,
    find_sink: Option<BrowserFindSink>,
    page_owns_clipboard_keys: bool,
) -> Option<KeyboardHandler> {
    let page_clipboard_keys =
        (cfg!(target_os = "macos") && !windowless && page_owns_clipboard_keys)
            .then(ClipboardKeysLeftToPage::default);
    (windowless
        || page_metadata_handler.is_some()
        || page_clipboard_keys.is_some()
        || find_sink.is_some()
        || (cfg!(not(target_os = "macos")) && zoom_enabled))
        .then(|| {
            GhostexGpuiSurfaceKeyboardHandler::new(
                zoom_enabled,
                page_metadata_handler,
                windowless,
                find_sink,
                page_clipboard_keys,
            )
        })
}
pub(crate) fn cef_normalized_origin(value: &str) -> Option<String> {
    // Mirrors macOS `GhostexCEFNormalizedOrigin`: lowercased scheme://host with
    // the explicit port, defaulting http/https ports so "http://127.0.0.1:80"
    // and "http://127.0.0.1" compare equal; hostless/invalid values are None.
    let (scheme, rest) = value.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let mut authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if let Some((_, host)) = authority.rsplit_once('@') {
        authority = host;
    }
    let (host, explicit_port) = if let Some(bracket_end) = authority.rfind(']') {
        let (host, remainder) = authority.split_at(bracket_end + 1);
        (host, remainder.strip_prefix(':'))
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (host, Some(port))
    } else {
        (authority, None)
    };
    if scheme.is_empty() || host.is_empty() {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let port = match explicit_port {
        Some(port) => port.parse::<u32>().ok()?,
        None => match scheme.as_str() {
            "http" => 80,
            "https" => 443,
            _ => return Some(format!("{scheme}://{host}")),
        },
    };
    Some(format!("{scheme}://{host}:{port}"))
}

pub(crate) fn cef_origins_match(lhs: &str, rhs: &str) -> bool {
    match (cef_normalized_origin(lhs), cef_normalized_origin(rhs)) {
        (Some(lhs), Some(rhs)) => lhs == rhs,
        _ => false,
    }
}

/// CDXC:CefRuntime 2026-09-23 WHY:
/// GPUI's Windows event loop calls ExitProcess after its quit callback, so shutdown after Application::run is unreachable. The app-level observer survives closing the main view; its future runs after GPUI removes the windows and flushes their drops, before Windows tears down CEF's DLL and worker threads.
#[cfg(target_os = "windows")]
pub(crate) fn register_windows_shutdown(cx: &gpui::App) {
    cx.on_app_quit(|_| async { shutdown() }).detach();
}

/// CDXC:Browser 2026-12-13 WHY:
/// CEF 158 lost even persistent cookies written ten seconds before an interrupted exit.
/// AppKit can also terminate inside Chromium's nested loop, before the normal shutdown.
/// Ask CEF to commit after Browser main-frame loads and sign-in popups on every desktop,
/// then again at quit for updates without a navigation.
/// Use the originating context. An empty cache path is an intentionally temporary profile.
pub(super) fn flush_persistent_cookies(context: &cef::RequestContext) {
    use cef::ImplCookieManager as _;

    if CefString::from(&context.cache_path()).as_slice().is_some()
        && let Some(cookies) = context.cookie_manager(None)
    {
        cookies.flush_store(None);
    }
}

#[allow(dead_code)]
pub fn shutdown() {
    let Some(state) = CEF_RUNTIME.get() else {
        return;
    };
    let mut state = state
        .lock()
        .expect("CEF runtime mutex should not be poisoned");
    platform::invalidate_message_pump();
    CEF_REQUEST_CONTEXTS_BY_PROFILE.with(|contexts| {
        contexts.borrow_mut().clear();
    });
    CEF_GLOBAL_REQUEST_CONTEXT.with(|context| {
        context.borrow_mut().take();
    });
    clear_remote_browser_contexts();
    clear_workspace_browser_contexts();

    if !CEF_INITIALIZED.swap(false, Ordering::AcqRel) {
        // `cef::initialize` either never ran (macOS deferred start cancelled before firing) or
        // failed. Never call `cef::shutdown` without a matching successful `cef::initialize`, and
        // keep `InitFailed` handles alive until process exit rather than unloading a partially
        // initialized framework.
        if matches!(*state, CefRuntimeState::Active { .. }) {
            *state = CefRuntimeState::NotStarted;
        }
        CEF_CONTEXT_INITIALIZED.store(false, Ordering::Release);
        return;
    }

    CEF_SHUTDOWN_IN_PROGRESS.store(true, Ordering::Release);
    flush_pending_download_closes();
    flush_macos_deferred_closes();
    flush_linux_deferred_closes();
    cef::shutdown();
    offscreen::gpu_frames::shutdown();
    CEF_CONTEXT_INITIALIZED.store(false, Ordering::Release);
    // Drop `PlatformCefRuntime` only after `cef::shutdown()` finishes.
    *state = CefRuntimeState::NotStarted;
}
