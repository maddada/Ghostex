/*
CDXC:CefRuntime 2026-12-09 WHY:
Linux (X11) platform adapter for the shared CEF backend (cef/shell.rs). Every page is windowless
(cef/shell/offscreen/), so this module no longer places child X11 windows: it owns turning
CEF's on_schedule_message_pump_work callbacks into main-thread cef::do_message_loop_work()
steps via gpui's foreground executor, the helper-exe subprocess path, the parent handle CEF's
own menus and dialogs take, and the `--ozone-platform=x11` Chromium switch. Supersedes the
2026-07-04 note about child X11 windows and the 2026-07-05 embed-host window.

The shell still forces gpui's X11 backend (main.rs) and Chromium's Ozone X11 layer: CEF's
own context menus, the DevTools fallback window and the sign-in popup are real X11 windows,
and the GPU frame path (offscreen/gpu_frames/linux.rs) was proven under X11/XWayland only.
Moving the shell to native Wayland is its own piece of work.

x11rb is the X library because gpui's X11 backend already pulls it in and it speaks the
protocol over its own connection. The external message pump must dispatch the default
GMainContext because Chromium's UI-thread X11 event source is glib-hosted (see
dispatch_pending_glib_main_context_sources).
*/

use anyhow::{Context as _, Result};
use futures::{FutureExt as _, StreamExt as _, channel::mpsc};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ConnectionExt as _, InputFocus, Window as X11Window};
use x11rb::rust_connection::RustConnection;

/// Matches GhostexGpuiCEFMessagePumpPlaceholderDelayMs in the macOS shim.
const PUMP_PLACEHOLDER_DELAY_MS: i64 = i32::MAX as i64;
/// Matches GhostexGpuiCEFMessagePumpImmediateTimerDelayMs in the macOS shim.
const PUMP_IMMEDIATE_TIMER_DELAY_MS: i64 = 1000 / 120;
/// Matches GhostexGpuiCEFMessagePumpMaxTimerDelayMs in the macOS shim.
const PUMP_MAX_TIMER_DELAY_MS: i64 = 1000 / 30;

/// Requested pump delays, sent from any thread by CEF's
/// on_schedule_message_pump_work and consumed by the main-thread driver
/// task. The sender is the only cross-thread pump entry point.
static PUMP_SENDER: OnceLock<mpsc::UnboundedSender<()>> = OnceLock::new();
static PUMP_DISPATCH_PENDING: AtomicBool = AtomicBool::new(false);
static PUMP_DISPATCH_DELAY_MS: Mutex<i64> = Mutex::new(PUMP_PLACEHOLDER_DELAY_MS);
static PUMP_INSTALLED: AtomicBool = AtomicBool::new(false);
static PUMP_WORK_PENDING: AtomicBool = AtomicBool::new(false);
static PUMP_WORK_ACTIVE: AtomicBool = AtomicBool::new(false);
static PUMP_REENTRANCY_DETECTED: AtomicBool = AtomicBool::new(false);

/// The libcef.so this process loaded from the runtime folder (cef/linux_libcef_loader.rs).
pub(super) struct PlatformCefRuntime;

impl PlatformCefRuntime {
    /// The file the libcef loader opened.
    pub(super) fn library_path(&self) -> Option<std::path::PathBuf> {
        super::linux_libcef_loader::loaded_libcef()
    }
}

pub(super) fn load_cef_runtime() -> Result<PlatformCefRuntime> {
    let runtime_dir = crate::cef_component_window::cef_runtime_dir()
        .context("verified CEF runtime directory is not configured")?;
    let library = runtime_dir.join("libcef.so");
    if !library.is_file() {
        anyhow::bail!("verified CEF runtime is missing {}", library.display());
    }
    super::linux_libcef_loader::load_libcef(&library).map_err(anyhow::Error::msg)?;
    if crate::shared_settings::shared_sidebar_settings_snapshot().debugging_mode()
        && crate::support_logs::scenario_id_enabled("native.host.lifecycle")
    {
        eprintln!(
            "Ghostex CEF runtime: verified Linux component {}",
            runtime_dir.display()
        );
    }
    Ok(PlatformCefRuntime)
}

pub(super) fn prepare_application() {
    // macOS disables AppKit crash-state restoration here. The Linux
    // process-level preparation — forcing gpui's X11 backend before the
    // Application exists — lives in main.rs next to the
    // gpui_platform::application() call it steers, so nothing remains to do
    // at the CEF layer.
}

pub(super) fn activate_running_app() {}

pub(super) fn install_application_hooks() {
    // The macOS CefAppProtocol/sendEvent swizzle and Edit-menu install have
    // no Linux counterpart: Chromium integrates with X11 directly (it opens
    // its own display connection and installs its own X error handlers), and
    // edit-command dispatch reaches the focused Chromium child window
    // through normal X11 key routing.
}

pub(super) fn install_message_pump(cx: &gpui::App) {
    if PUMP_INSTALLED.load(Ordering::SeqCst) {
        return;
    }

    /*
    Unlike macOS (GCD main queue) and Windows (message-only HWND), Linux has
    no OS-level "run this on the main thread" primitive: the main thread sits
    inside gpui's calloop event loop. The only sanctioned way in is gpui's
    own foreground executor, so the pump is a detached foreground task that
    owns the whole pump-state machine on the main thread and receives
    requested delays over a channel. It is spawned once per process; a
    reinstall after invalidate just re-arms the flags.
    */
    if PUMP_SENDER.get().is_none() {
        let (sender, receiver) = mpsc::unbounded();
        let _ = PUMP_SENDER.set(sender);
        let background_executor = cx.background_executor().clone();
        cx.foreground_executor()
            .spawn(drive_message_pump(receiver, background_executor))
            .detach();
    }

    PUMP_WORK_PENDING.store(false, Ordering::SeqCst);
    PUMP_WORK_ACTIVE.store(false, Ordering::SeqCst);
    PUMP_REENTRANCY_DETECTED.store(false, Ordering::SeqCst);
    PUMP_DISPATCH_PENDING.store(false, Ordering::SeqCst);
    PUMP_INSTALLED.store(true, Ordering::SeqCst);
}

/// Runs CEF's start now: the external pump installed before it drives CEF here. Only macOS defers
/// it into Chromium's own message loop.
pub(super) fn start_cef(start: Box<dyn FnOnce() -> anyhow::Result<()>>) -> anyhow::Result<()> {
    if super::shell::init_permanently_failed() {
        anyhow::bail!("CEF initialization already failed in this process");
    }
    start()
}

pub(super) fn invalidate_message_pump() {
    PUMP_INSTALLED.store(false, Ordering::SeqCst);
    PUMP_WORK_PENDING.store(false, Ordering::SeqCst);
    PUMP_DISPATCH_PENDING.store(false, Ordering::SeqCst);
}

pub(super) fn schedule_message_pump_work(delay_ms: i64) {
    let Ok(mut pending_delay_ms) = PUMP_DISPATCH_DELAY_MS.lock() else {
        return;
    };
    if !PUMP_DISPATCH_PENDING.load(Ordering::SeqCst) {
        *pending_delay_ms = delay_ms;
        PUMP_DISPATCH_PENDING.store(true, Ordering::SeqCst);
        drop(pending_delay_ms);
        if let Some(sender) = PUMP_SENDER.get() {
            let _ = sender.unbounded_send(());
        }
    } else if delay_ms != PUMP_PLACEHOLDER_DELAY_MS {
        // New real CEF work replaces the pending deadline. The host-owned
        // placeholder never overwrites work already queued by Chromium.
        *pending_delay_ms = delay_ms;
    }
}

enum PumpEvent {
    Scheduled(Option<()>),
    DeadlineReached,
}

async fn drive_message_pump(
    mut scheduled_delays: mpsc::UnboundedReceiver<()>,
    background_executor: gpui::BackgroundExecutor,
) {
    // `deadline` is this platform's SetTimer/KillTimer: a pending one-shot
    // that any newly scheduled delay replaces (making the macOS shim's
    // generation counter unnecessary, same as Windows).
    let mut deadline: Option<Instant> = None;
    loop {
        let event = match deadline {
            Some(at) => {
                let timer = background_executor
                    .timer(at.saturating_duration_since(Instant::now()))
                    .fuse();
                futures::pin_mut!(timer);
                futures::select_biased! {
                    scheduled = scheduled_delays.next() => PumpEvent::Scheduled(scheduled),
                    _ = timer => PumpEvent::DeadlineReached,
                }
            }
            None => PumpEvent::Scheduled(scheduled_delays.next().await),
        };

        match event {
            // The process-wide sender lives in a static and is never
            // dropped; a closed channel means process teardown.
            PumpEvent::Scheduled(None) => return,
            PumpEvent::Scheduled(Some(())) => {
                let delay_ms = if let Ok(delay_ms) = PUMP_DISPATCH_DELAY_MS.lock() {
                    let delay_ms = *delay_ms;
                    PUMP_DISPATCH_PENDING.store(false, Ordering::SeqCst);
                    delay_ms
                } else {
                    PUMP_DISPATCH_PENDING.store(false, Ordering::SeqCst);
                    PUMP_PLACEHOLDER_DELAY_MS
                };
                on_schedule_message_pump_work(&mut deadline, delay_ms);
            }
            PumpEvent::DeadlineReached => {
                deadline = None;
                if PUMP_INSTALLED.load(Ordering::SeqCst) && PUMP_WORK_PENDING.load(Ordering::SeqCst)
                {
                    PUMP_WORK_PENDING.store(false, Ordering::SeqCst);
                    run_scheduled_message_pump_work();
                }
            }
        }
    }
}

fn on_schedule_message_pump_work(deadline: &mut Option<Instant>, delay_ms: i64) {
    if !PUMP_INSTALLED.load(Ordering::SeqCst) {
        return;
    }

    if delay_ms == PUMP_PLACEHOLDER_DELAY_MS && PUMP_WORK_PENDING.load(Ordering::SeqCst) {
        return;
    }

    PUMP_WORK_PENDING.store(false, Ordering::SeqCst);
    *deadline = None;

    let clamped_delay_ms = if delay_ms <= 0 {
        PUMP_IMMEDIATE_TIMER_DELAY_MS
    } else {
        delay_ms.min(PUMP_MAX_TIMER_DELAY_MS)
    };
    PUMP_WORK_PENDING.store(true, Ordering::SeqCst);
    *deadline = Some(Instant::now() + Duration::from_millis(clamped_delay_ms as u64));
}

fn run_scheduled_message_pump_work() {
    if !PUMP_INSTALLED.load(Ordering::SeqCst) {
        return;
    }

    let was_reentrant = perform_message_loop_work();
    if was_reentrant {
        schedule_message_pump_work(0);
    } else if !PUMP_WORK_PENDING.load(Ordering::SeqCst) {
        schedule_message_pump_work(PUMP_PLACEHOLDER_DELAY_MS);
    }
}

fn perform_message_loop_work() -> bool {
    if super::shell::init_permanently_failed() {
        return false;
    }
    if PUMP_WORK_ACTIVE.load(Ordering::SeqCst) {
        PUMP_REENTRANCY_DETECTED.store(true, Ordering::SeqCst);
        return false;
    }

    PUMP_REENTRANCY_DETECTED.store(false, Ordering::SeqCst);
    PUMP_WORK_ACTIVE.store(true, Ordering::SeqCst);
    dispatch_pending_glib_main_context_sources();
    cef::do_message_loop_work();
    dispatch_pending_glib_main_context_sources();
    PUMP_WORK_ACTIVE.store(false, Ordering::SeqCst);

    PUMP_REENTRANCY_DETECTED.load(Ordering::SeqCst)
}

/*
CDXC:PlatformSupport 2026-07-05 (device-verified root cause):
CEF's external message pump (MessagePumpExternal, libcef browser_message_loop)
only drains Chromium task queues; on Linux Chromium's UI-thread event
machinery — the X11 event source, fd watchers, and everything else registered
on the thread-default GMainContext — is dispatched by the embedder's glib
main loop. cefclient gets this for free from its GTK loop; GPUI runs calloop,
so nothing dispatched glib sources and Chromium never read its X connection:
CreateWindow errors went unseen, MapNotify/ConfigureNotify never arrived,
browser widgets never became visible, and compositor frames were never
produced (windows stayed black while the DOM ran fine). Draining the default
context around each pump step is the same integration contract cefclient's
external pump documents, expressed without GTK.

glib symbols are resolved from the already-loaded libglib-2.0 (libcef.so, loaded
before CEF initializes, hard-depends on it), so this adds no link-time or
packaging dependency.
*/
fn dispatch_pending_glib_main_context_sources() {
    struct GlibMainContext {
        context: *mut std::ffi::c_void,
        pending: unsafe extern "C" fn(*mut std::ffi::c_void) -> std::ffi::c_int,
        iteration: unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int) -> std::ffi::c_int,
    }
    // The pump driver task and CEF callbacks all run on the GPUI main
    // thread, which owns the default GMainContext; the value never crosses
    // threads.
    unsafe impl Send for GlibMainContext {}
    unsafe impl Sync for GlibMainContext {}

    static GLIB: OnceLock<GlibMainContext> = OnceLock::new();
    let glib = GLIB.get_or_init(|| {
        unsafe extern "C" {
            fn dlopen(
                filename: *const std::ffi::c_char,
                flag: std::ffi::c_int,
            ) -> *mut std::ffi::c_void;
            fn dlsym(
                handle: *mut std::ffi::c_void,
                symbol: *const std::ffi::c_char,
            ) -> *mut std::ffi::c_void;
        }
        const RTLD_NOW: std::ffi::c_int = 2;
        unsafe {
            let handle = dlopen(c"libglib-2.0.so.0".as_ptr(), RTLD_NOW);
            assert!(
                !handle.is_null(),
                "libglib-2.0.so.0 must be loadable: libcef.so links it and CEF is initialized before the pump runs"
            );
            let default_context = dlsym(handle, c"g_main_context_default".as_ptr());
            let pending = dlsym(handle, c"g_main_context_pending".as_ptr());
            let iteration = dlsym(handle, c"g_main_context_iteration".as_ptr());
            assert!(
                !default_context.is_null() && !pending.is_null() && !iteration.is_null(),
                "glib main-context symbols must resolve from libglib-2.0.so.0"
            );
            let default_context: unsafe extern "C" fn() -> *mut std::ffi::c_void =
                std::mem::transmute(default_context);
            GlibMainContext {
                context: default_context(),
                pending: std::mem::transmute(pending),
                iteration: std::mem::transmute(iteration),
            }
        }
    });

    // Bounded drain: dispatch what is ready without blocking, and stop after
    // a fixed number of iterations so a misbehaving source cannot wedge the
    // GPUI frame loop.
    for _ in 0..64 {
        if unsafe { (glib.pending)(glib.context) } == 0 {
            break;
        }
        unsafe { (glib.iteration)(glib.context, 0) };
    }
}

pub(super) fn apply_platform_settings(settings: &mut cef::Settings) {
    /*
    On macOS the bundle layout discovers the helper apps; on Linux CEF
    re-launches the main executable for subprocesses unless
    browser_subprocess_path points at the dedicated helper, so the packaged
    layout must place ghostex-gpui-cef-helper beside the main executable.
    */
    let executable =
        std::env::current_exe().expect("failed to resolve GPUI executable path for CEF helper");
    let helper = executable
        .parent()
        .expect("GPUI executable path has no parent directory")
        .join("ghostex-gpui-cef-helper");
    settings.browser_subprocess_path = cef::CefString::from(helper.to_string_lossy().as_ref());
    let runtime_dir = crate::cef_component_window::cef_runtime_dir()
        .expect("verified CEF runtime directory must be configured before CEF initialization");
    settings.resources_dir_path = cef::CefString::from(runtime_dir.to_string_lossy().as_ref());
    settings.locales_dir_path =
        cef::CefString::from(runtime_dir.join("locales").to_string_lossy().as_ref());
}

pub(super) fn append_platform_command_line_switches(command_line: &mut cef::CommandLine) {
    use cef::ImplCommandLine as _;
    // The whole app runs X11 (see the module header), so Chromium's Ozone
    // backend must be pinned to X11 as well; letting Ozone auto-pick Wayland
    // would make windowed child-browser creation impossible. Chromium
    // propagates the switch to its subprocesses itself.
    command_line.append_switch_with_value(
        Some(&cef::CefString::from("ozone-platform")),
        Some(&cef::CefString::from("x11")),
    );
    // Web pages draw at the scale the native UI picked under XWayland, so a page and the chat
    // beside it show text at the same size (CDXC:PlatformSupport 2026-09-30 in linux_x11_scale.rs).
    if let Some(scale) = crate::linux_x11_scale::pinned_scale_factor() {
        command_line.append_switch_with_value(
            Some(&cef::CefString::from("force-device-scale-factor")),
            Some(&cef::CefString::from(scale.to_string().as_str())),
        );
    }
    // Thin overlay scrollbars instead of tracked ones with a white track on dark pages
    // (CDXC:CefRuntime 2026-10-07 in cef/windows.rs).
    super::shell::append_chromium_feature(command_line, "enable-features", "OverlayScrollbar");
    // CDXC:Browser 2026-10-28 WHY: on Linux Chromium shows a page's notification itself over
    // D-Bus, beside the one Ghostex relays (browser_page_notifications.rs), so every page
    // notification appeared twice and clicking Chromium's copy did nothing. Without its native
    // bridge Chromium draws none, as on macOS and Windows; the page's Notification API and
    // permission are unchanged.
    super::shell::append_chromium_feature(command_line, "disable-features", "NativeNotifications");
}

/// CDXC:FocusRouting 2026-09-18 WHY:
/// GPUI owns and reads this keyboard-only child because X11 key events stop propagating at the focus window; an adapter-owned child drops input instead of forwarding it to GPUI.
/// SEE-ALSO: .dependencies/zed/crates/gpui_linux/src/linux/x11/window.rs publishes the child, and client.rs dispatches its events to the owning window.
fn gpui_keyboard_focus_window(parent: X11Window) -> X11Window {
    let (connection, _) = x11_connection();
    static PROPERTY: OnceLock<u32> = OnceLock::new();
    let property = *PROPERTY.get_or_init(|| {
        connection
            .intern_atom(false, b"_GPUI_KEYBOARD_FOCUS_WINDOW")
            .expect("failed to request the GPUI keyboard-focus atom")
            .reply()
            .expect("failed to resolve the GPUI keyboard-focus atom")
            .atom
    });
    connection
        .get_property(
            false,
            parent,
            property,
            x11rb::protocol::xproto::AtomEnum::WINDOW,
            0,
            1,
        )
        .expect("failed to request the GPUI keyboard-focus window")
        .reply()
        .expect("failed to read the GPUI keyboard-focus window")
        .value32()
        .and_then(|mut values| values.next())
        .expect("GPUI must publish its keyboard-focus window before embedding CEF")
}

/// The handle a windowless page names as its parent (CEF's own menus and dialogs): the GPUI
/// window's X11 id, which `cef_parent_native_view` carries.
pub(super) fn parent_window_handle(
    parent_native_view: *mut c_void,
) -> cef::sys::cef_window_handle_t {
    parent_native_view as usize as cef::sys::cef_window_handle_t
}

pub(super) fn native_view_ptr(handle: cef::sys::cef_window_handle_t) -> *mut c_void {
    handle as usize as *mut c_void
}

/// Only DevTools' own window (a top-level X11 window) still has a native view: keyboard focus
/// follows SetInputFocus or a click on it, so it needs no setup.
pub(super) fn prepare_native_view_for_focus(_native_view: *mut c_void) {}

/// Adapter-owned X connection for child-window placement. CEF and gpui each
/// hold their own display connections; requests on separate connections are
/// serialized by the X server, so this needs no coordination with them.
fn try_x11_connection() -> Option<&'static (RustConnection, usize)> {
    static X11_CONNECTION: OnceLock<Option<(RustConnection, usize)>> = OnceLock::new();
    X11_CONNECTION
        .get_or_init(|| x11rb::connect(None).ok())
        .as_ref()
}

fn x11_connection() -> &'static (RustConnection, usize) {
    try_x11_connection()
        .expect("failed to connect to the X11 display for CEF child-window placement")
}

fn x11_window(native_view: *mut c_void) -> Option<X11Window> {
    let id = native_view as usize;
    if id == 0 {
        return None;
    }
    // X11 window ids are 32-bit resource ids even though the C handle type
    // is c_ulong.
    Some(id as X11Window)
}

fn x11_window_net_wm_pid(connection: &RustConnection, window: X11Window) -> Option<u32> {
    static NET_WM_PID_ATOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut atom = NET_WM_PID_ATOM.load(Ordering::Relaxed);
    if atom == 0 {
        let interned = connection
            .intern_atom(false, b"_NET_WM_PID")
            .ok()?
            .reply()
            .ok()?
            .atom;
        if interned == 0 {
            return None;
        }
        NET_WM_PID_ATOM.store(interned, Ordering::Relaxed);
        atom = interned;
    }
    let reply = connection
        .get_property(
            false,
            window,
            atom,
            x11rb::protocol::xproto::AtomEnum::CARDINAL,
            0,
            1,
        )
        .ok()?
        .reply()
        .ok()?;
    reply.value32()?.next()
}

/// Whether X11 input focus currently sits inside any window belonging to this Ghostex process
/// (including CEF child windows and GPUI windows wrapped by a reparenting window manager).
pub(crate) fn x11_input_focus_belongs_to_ghostex() -> bool {
    let Some((connection, _)) = try_x11_connection() else {
        return false;
    };
    let Some(mut current) = connection
        .get_input_focus()
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.focus)
    else {
        return false;
    };
    if current <= u32::from(InputFocus::POINTER_ROOT) {
        return false;
    }
    let pid = std::process::id();
    for _ in 0..32 {
        if x11_window_net_wm_pid(connection, current) == Some(pid) {
            return true;
        }
        let Some(tree) = connection
            .query_tree(current)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return false;
        };
        if tree.parent == tree.root || tree.parent == 0 {
            return false;
        }
        current = tree.parent;
    }
    false
}

fn may_move_x11_input_focus() -> bool {
    crate::app::window_activation::user_asked_recently() || x11_input_focus_belongs_to_ghostex()
}

pub(super) fn focus_native_view(native_view: *mut c_void) -> bool {
    let Some(window) = x11_window(native_view) else {
        return false;
    };
    // CDXC:FocusRouting 2026-09-18 WHY:
    // Moving X input focus from Chromium's focused widget to its browser parent emits a window blur, dismissing every sidebar menu after the first open. Preserve descendant focus during repeated grants.
    if native_view_owns_first_responder(native_view) {
        super::shell::mark_native_view_focused(native_view);
        return true;
    }
    // CDXC:FocusRouting 2026-12-01 (issue #792, PR #937): XSetInputFocus steals keyboard focus
    // from other applications if called while another app holds focus; only move focus when
    // Ghostex already owns X11 input focus (including across Ghostex windows) or the user just
    // asked Ghostex forward.
    if !may_move_x11_input_focus() {
        return false;
    }
    super::shell::mark_native_view_focused(native_view);
    let (connection, _) = x11_connection();
    let _ = connection.set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME);
    let _ = connection.flush();
    true
}

pub(super) fn focus_gpui_root_view(native_view: *mut c_void) {
    let Some(window) = x11_window(native_view) else {
        return;
    };
    let window = gpui_keyboard_focus_window(window);
    if !may_move_x11_input_focus() {
        return;
    }
    super::shell::clear_active_native_view();
    let (connection, _) = x11_connection();
    let _ = connection.set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME);
    let _ = connection.flush();
}

pub(super) fn native_view_owns_first_responder(native_view: *mut c_void) -> bool {
    let Some(window) = x11_window(native_view) else {
        return false;
    };
    let (connection, _) = x11_connection();
    let Some(mut focused) = focused_x11_window() else {
        return false;
    };
    while focused > u32::from(InputFocus::POINTER_ROOT) {
        if focused == window {
            return true;
        }
        let Some(tree) = connection
            .query_tree(focused)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return false;
        };
        focused = tree.parent;
    }
    false
}

pub(super) fn native_view_has_direct_focus(native_view: *mut c_void) -> bool {
    x11_window(native_view)
        .is_some_and(|window| focused_x11_window() == Some(gpui_keyboard_focus_window(window)))
}

fn focused_x11_window() -> Option<X11Window> {
    x11_connection()
        .0
        .get_input_focus()
        .ok()?
        .reply()
        .ok()
        .map(|reply| reply.focus)
}
