/*
CDXC:CefRuntime 2026-07-04:
Linux (X11) platform adapter for the shared windowed-CEF backend
(cef/shell.rs). This module owns only the truly per-OS pieces: turning CEF's
on_schedule_message_pump_work callbacks into main-thread
cef::do_message_loop_work() steps via gpui's foreground executor, child
X11-window frame/visibility/focus operations through x11rb, the helper-exe
subprocess path, and the `--ozone-platform=x11` Chromium switch. All
browser/bridge/runtime logic stays OS-agnostic in cef/shell.rs. Handles
cross this seam as opaque `*mut c_void`; only this file treats them as X11
window ids.

X11 is an app-wide constraint on Linux, not a per-pane choice: CEF child
windows can only be reparented into an X11 window, so the GPUI shell itself
must run gpui's X11 backend (forced in main.rs before Application creation)
and Chromium's Ozone layer must match. Under Wayland desktops everything
runs through XWayland, which trades away fractional-scaling sharpness and
some IME fidelity — accepted v1 trade-offs until browser OSR unlocks a
native-Wayland shell (plan Phase 4).

x11rb is the deliberate X library choice: gpui's own X11 backend already
pulls it into the Linux dependency tree (same 0.13 major), it speaks the X
protocol directly over its own connection (no libX11/libxcb link-time
dependency), and its window placement and focus requests are core protocol.

Written without Linux hardware (P3 best-effort bring-up): the pump-state
machine mirrors apps/desktop/native/macos/GpuiCefAppKitHooks.m semantics 1:1 except
that a gpui foreground task with a cancellable deadline replaces the
uncancellable dispatch_after generation counter.

CDXC:PlatformSupport 2026-07-05: device-verified on Ubuntu 26.04
(XWayland/KDE). Two Linux-only requirements surfaced and live in this file:
CEF child browsers need a depth-matched intermediate embed-host window under
gpui's 32-bit ARGB window (see child_window_info), and the external message
pump must dispatch the default GMainContext because Chromium's UI-thread X11
event source is glib-hosted (see dispatch_pending_glib_main_context_sources).
*/

use anyhow::{Context as _, Result};
use futures::{FutureExt as _, StreamExt as _, channel::mpsc};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering, ColormapAlloc,
    ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask, InputFocus, PropMode,
    Rectangle, StackMode, Window as X11Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

#[path = "linux_x11_pointer_focus.rs"]
mod pointer_focus;

/// Matches GhostexGpuiCEFMessagePumpPlaceholderDelayMs in the macOS shim.
const PUMP_PLACEHOLDER_DELAY_MS: i64 = i32::MAX as i64;
/// Short backoff when Chromium schedules consecutive immediate (`delay_ms <= 0`) pumps within 1ms,
/// preventing tight spin loops from starving GPUI's X11 event loop while keeping BeginFrame ->
/// OnPaint round-trips sub-millisecond.
const PUMP_IMMEDIATE_BACKOFF_DELAY_MS: i64 = 1;
/// Safety cap while CEF is bootstrapping (`!context_initialized()`) or while at least one windowed
/// X11 page is visible: Chromium's UI-thread X11 event source is glib-hosted and drained by
/// `dispatch_pending_glib_main_context_sources()` (GPUI owns calloop privately without polling
/// glib's X11 fd), so keep the historical 30 Hz cap to avoid added input lag on clicks, keys, and
/// scrolls.
const PUMP_ACTIVE_MAX_TIMER_DELAY_MS: i64 = 1000 / 30;
/// Steady fallback safety cap while visible pages are all windowless (GPUI forwards all input and
/// BeginFrames directly into Chromium, so no glib X11 polling is required; 1 Hz matching upstream
/// OpenCode `AWAKE_IDLE_PUMP_DELAY` 866cfb0858).
const PUMP_IDLE_MAX_TIMER_DELAY_MS: i64 = 1_000;
/// Finite fallback safety cap when zero browser pages are visible (~0.03 Hz, matching upstream
/// OpenCode `DORMANT_IDLE_PUMP_DELAY` 866cfb0858 and honoring CEF 158's periodic
/// `do_message_loop_work` contract).
const PUMP_DORMANT_MAX_TIMER_DELAY_MS: i64 = 30_000;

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
        pointer_focus::install(cx);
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
    } else if delay_ms < PUMP_PLACEHOLDER_DELAY_MS {
        // Keep the earliest real deadline while a dispatch wake is already queued so an immediate
        // (`0`) wake from an IO/renderer thread is never overwritten by a later delayed timer.
        if *pending_delay_ms >= PUMP_PLACEHOLDER_DELAY_MS {
            *pending_delay_ms = delay_ms;
        } else {
            *pending_delay_ms = (*pending_delay_ms).min(delay_ms);
        }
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
    let mut immediate_window_start = Instant::now();
    let mut immediate_burst: u8 = 0;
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
                on_schedule_message_pump_work(
                    &mut deadline,
                    delay_ms,
                    &mut immediate_window_start,
                    &mut immediate_burst,
                );
            }
            PumpEvent::DeadlineReached => {
                deadline = None;
                immediate_burst = 0;
                if PUMP_INSTALLED.load(Ordering::SeqCst) && PUMP_WORK_PENDING.load(Ordering::SeqCst)
                {
                    PUMP_WORK_PENDING.store(false, Ordering::SeqCst);
                    run_scheduled_message_pump_work();
                }
            }
        }
    }
}

/// CDXC:CefRuntime 2026-12-25 WHY:
/// Clamping `PUMP_PLACEHOLDER_DELAY_MS` to 33 ms kept Linux CEF waking GPUI's main loop at 30 Hz
/// forever once CEF initialized, even when all browser pages were hidden or idle (adapted from
/// OpenCode commit 866cfb0858). When zero pages are visible the cap relaxes to 30 s; when only
/// windowless pages are visible (GPUI forwards all input and BeginFrames directly into Chromium)
/// it relaxes to 1 s. Visible windowed X11 pages still depend on
/// `dispatch_pending_glib_main_context_sources()` to read Chromium's X11 connection because GPUI
/// owns calloop privately without exposing glib fd integration, so they keep the 33 ms cap while
/// pointer focus and scroll handoffs in `linux_x11_pointer_focus.rs` nudge the pump immediately.
fn pump_max_timer_delay_ms() -> i64 {
    if !super::shell::context_initialized() || super::shell::pump_may_have_leftover_work() {
        return PUMP_ACTIVE_MAX_TIMER_DELAY_MS;
    }
    let counts = super::shell::pump_page_counts();
    if counts.visible == 0 {
        PUMP_DORMANT_MAX_TIMER_DELAY_MS
    } else if counts.visible_windowed > 0 {
        PUMP_ACTIVE_MAX_TIMER_DELAY_MS
    } else {
        PUMP_IDLE_MAX_TIMER_DELAY_MS
    }
}

/// CDXC:CefRuntime 2026-12-25 WHY:
/// A new delay never moves pending work later. Immediate work waits out a 1 ms backoff after a burst, and Chromium's own next timer used to replace it. Chromium asks for immediate work only once until it has run, so nothing asked again: with the old 33 ms cap that cost a frame, and with the relaxed caps it could cost 30 seconds.
fn on_schedule_message_pump_work(
    deadline: &mut Option<Instant>,
    delay_ms: i64,
    immediate_window_start: &mut Instant,
    immediate_burst: &mut u8,
) {
    if !PUMP_INSTALLED.load(Ordering::SeqCst) {
        return;
    }

    if delay_ms >= PUMP_PLACEHOLDER_DELAY_MS && PUMP_WORK_PENDING.load(Ordering::SeqCst) {
        return;
    }

    let now = Instant::now();
    let pending = deadline.take();
    PUMP_WORK_PENDING.store(false, Ordering::SeqCst);

    if delay_ms <= 0 {
        if now.saturating_duration_since(*immediate_window_start) >= Duration::from_millis(1) {
            *immediate_window_start = now;
            *immediate_burst = 0;
        }
        if *immediate_burst < 2 {
            *immediate_burst += 1;
            run_scheduled_message_pump_work();
            return;
        }
        PUMP_WORK_PENDING.store(true, Ordering::SeqCst);
        *deadline = Some(now + Duration::from_millis(PUMP_IMMEDIATE_BACKOFF_DELAY_MS as u64));
        return;
    }

    *immediate_burst = 0;
    let clamped_delay_ms = delay_ms.min(pump_max_timer_delay_ms());
    PUMP_WORK_PENDING.store(true, Ordering::SeqCst);
    let asked = now + Duration::from_millis(clamped_delay_ms as u64);
    *deadline = Some(pending.map_or(asked, |pending| pending.min(asked)));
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
    super::shell::run_pump_step();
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
    // CDXC:Browser 2026-12-17 WHY: CEF on Linux turns on V8's WebAssembly trap-based bounds checks but installs no SIGSEGV handler for them, so a page's out-of-bounds Wasm access kills its renderer instead of throwing a catchable error. Software bounds checks instead (OpenCode Rune 91dcc5c2e); macOS and Windows keep V8's own handler.
    super::shell::append_chromium_feature(
        command_line,
        "disable-features",
        "WebAssemblyTrapHandler",
    );
}

/*
CDXC:PlatformSupport 2026-07-05 (device-verified root cause):
gpui's X11 windows use a 32-bit ARGB visual, but CEF's CefWindowX11 creates
its child at the server default depth (24) with the default visual and no
colormap. X11 requires an explicit colormap (and border pixel) whenever a
child's depth differs from its parent's, so CEF's CreateWindow fails with
BadMatch — silently, because with the external message pump Chromium's UI
thread never dispatches its X error queue. Verified on device: an identical
CreateWindow without a colormap under the GPUI window fails with error code
8 (BadMatch); with an explicit colormap it succeeds.

The adapter therefore owns one real intermediate "embed host" X11 window per
CEF surface: default visual, default depth, explicit colormap, created as a
child of the GPUI window. CEF parents into that depth-matched host, so its
own default-visual CreateWindow is valid again. The host is normal layout
ownership (the actual container for the browser region), not an overlay or
hit-test shim: frame operations move/size the host and keep the CEF window
at the host's full size; visibility maps/unmaps the host; focus still goes
to the CEF window itself.

The host id is recorded against the CEF window right after synchronous
browser creation (prepare_native_view_for_focus, which runs on the single
creating thread) and destroyed after CEF finishes closing the browser.
*/
static PENDING_EMBED_HOST: Mutex<Option<X11Window>> = Mutex::new(None);
static EMBED_HOST_BY_CEF_WINDOW: Mutex<Option<HashMap<X11Window, X11Window>>> = Mutex::new(None);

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

fn embed_host_colormap(
    connection: &RustConnection,
    screen: &x11rb::protocol::xproto::Screen,
) -> u32 {
    static COLORMAP: OnceLock<u32> = OnceLock::new();
    *COLORMAP.get_or_init(|| {
        let colormap = connection
            .generate_id()
            .expect("failed to allocate an X11 colormap id for CEF embed hosts");
        let _ = connection.create_colormap(
            ColormapAlloc::NONE,
            colormap,
            screen.root,
            screen.root_visual,
        );
        colormap
    })
}

fn create_embed_host_window(parent: X11Window, bounds: &cef::Rect) -> X11Window {
    let (connection, screen_index) = x11_connection();
    let screen = &connection.setup().roots[*screen_index];
    let host = connection
        .generate_id()
        .expect("failed to allocate an X11 window id for the CEF embed host");
    let values = CreateWindowAux::new()
        .background_pixel(0)
        .border_pixel(0)
        .colormap(embed_host_colormap(connection, screen));
    let _ = connection.create_window(
        screen.root_depth,
        host,
        parent,
        bounds.x as i16,
        bounds.y as i16,
        (bounds.width.max(1)) as u16,
        (bounds.height.max(1)) as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &values,
    );
    // CDXC:CefRuntime 2026-12-28 WHY:
    // Not mapped here: whoever makes a browser says right after whether its view shows (`set_native_view_visible`). It used to be mapped at once, and on a busy computer Chromium filled it with GTK's light window colour for up to seconds before the shell got to hide it, a white box over a window that had not drawn itself yet.
    // CEF creates its browser window on a separate X connection with this
    // host as the parent. A flush only hands the requests to the socket, so
    // the server can still process CEF's CreateWindow first and fail it with
    // BadWindow (observed under XWayland: the browser then has no X window at
    // all and stays at a 1x1 viewport). A round-trip guarantees the host
    // exists before CEF's request is issued.
    if let Ok(cookie) = connection.get_input_focus() {
        let _ = cookie.reply();
    }
    host
}

fn embed_host_for_cef_window(cef_window: X11Window) -> Option<X11Window> {
    let registry = EMBED_HOST_BY_CEF_WINDOW
        .lock()
        .expect("CEF embed-host registry mutex should not be poisoned");
    registry
        .as_ref()
        .and_then(|hosts| hosts.get(&cef_window).copied())
}

pub(super) fn child_window_info(
    parent_native_view: *mut c_void,
    bounds: &cef::Rect,
) -> cef::WindowInfo {
    // cef_window_handle_t is the X11 window id (c_ulong) on Linux; the
    // opaque pointer from cef_parent_native_view carries that id.
    let Some(parent) = x11_window(parent_native_view) else {
        return cef::WindowInfo::default().set_as_child(
            parent_native_view as usize as cef::sys::cef_window_handle_t,
            bounds,
        );
    };
    let host = create_embed_host_window(parent, bounds);
    let previous = PENDING_EMBED_HOST
        .lock()
        .expect("pending CEF embed-host mutex should not be poisoned")
        .replace(host);
    if let Some(previous) = previous {
        destroy_embed_host_window(previous);
    }
    // The CEF window fills the embed host; the host carries the surface
    // position within the GPUI window.
    /*
    CDXC:PlatformSupport 2026-11-14 WHY:
    `bounds` is in physical pixels (the embed host's), but CEF on Linux reads a child's bounds as DIPs and makes Chromium's own window that size times its device scale. A Ghostex page, the one surface created at its real frame (cef/shell/browser.rs `initial_frame`), got a Chromium window 1.6x (or GDK_SCALE 2x) its host on Omarchy, laid out for that width and ran off the window's right edge; the host's later resize to the same pixels gave CEF no size change to correct it. CEF gets the frame in DIPs at the scale Chromium draws at (the one passed as --force-device-scale-factor).
    */
    let chromium_scale = crate::linux_x11_scale::pinned_scale_factor()
        .or_else(|| {
            crate::linux_x11_scale::detected_scale().and_then(|detected| detected.automatic)
        })
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(1.0) as f64;
    let cef_bounds = cef::Rect {
        x: 0,
        y: 0,
        width: ((bounds.width as f64 / chromium_scale).round() as i32).max(1),
        height: ((bounds.height as f64 / chromium_scale).round() as i32).max(1),
    };
    /*
    CEF's default runtime style is platform-dependent and can select Chrome
    style, which owns a separate top-level Chromium window instead of the
    client-provided X11 child. Ghostex surfaces are embedded Alloy browsers,
    so make that ownership contract explicit just as the Windows adapter does.
    */
    let mut window_info =
        cef::WindowInfo::default().set_as_child(host as cef::sys::cef_window_handle_t, &cef_bounds);
    window_info.runtime_style = cef::RuntimeStyle::ALLOY;
    window_info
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

fn destroy_embed_host_window(host: X11Window) {
    let (connection, _) = x11_connection();
    let _ = connection.destroy_window(host);
    let _ = connection.flush();
}

/// Destroys an un-adopted embed host created by `child_window_info` if browser creation returns
/// early before `prepare_native_view_for_focus` adopts it, preventing an orphaned X11 child window
/// from lingering or being adopted by a later popup/browser.
pub(super) fn discard_pending_embed_host() {
    let pending = PENDING_EMBED_HOST
        .lock()
        .expect("pending CEF embed-host mutex should not be poisoned")
        .take();
    if let Some(host) = pending {
        destroy_embed_host_window(host);
    }
}

pub(super) fn prepare_native_view_for_focus(native_view: *mut c_void) {
    // The macOS focus subclass exists to route AppKit first-responder and
    // command-key dispatch into the exact CEF NSView. On X11 keyboard focus
    // follows SetInputFocus/click on the Chromium child window, and
    // select-all runs inside Chromium's own accelerator handling. The only
    // per-view setup is adopting the embed host created for this browser:
    // creation is synchronous on this thread, so the pending host is the one
    // this CEF window was just parented into.
    let pending = PENDING_EMBED_HOST
        .lock()
        .expect("pending CEF embed-host mutex should not be poisoned")
        .take();
    let Some(host) = pending else {
        return;
    };
    let Some(cef_window) = x11_window(native_view) else {
        destroy_embed_host_window(host);
        return;
    };
    EMBED_HOST_BY_CEF_WINDOW
        .lock()
        .expect("CEF embed-host registry mutex should not be poisoned")
        .get_or_insert_with(HashMap::new)
        .insert(cef_window, host);
    pointer_focus::observe(cef_window);
}

/// CDXC:CefRuntime 2026-09-27 WHY:
/// Destroying the embed host before CloseBrowser races Chromium's GPU surface creation: the Linux
/// crash dump shows ANGLE's WindowSurfaceGLX dereferencing a null visual after XGetWindowAttributes
/// fails, and three GPU crashes disable WebGL for every tab.
///
/// CDXC:CefRuntime 2026-12-25 WHY:
/// Unmap the embed host but keep it parented in its live GPUI window while `linux_deferred_close`
/// closes Aura's child window and `CefWindowX11` before `on_before_close` destroys `host`. Avoid
/// reparenting `host` to X11 root on a normal tab close so the backing XWayland/GLX hierarchy is
/// not disturbed while the GPU process finishes its last frame; if the owning GPUI window closes
/// or quits before `on_before_close`, `detach_native_views_from_parent` still detaches `host` to
/// root before GPUI destroys that window.
pub(super) fn release_native_view(native_view: *mut c_void) {
    let Some(cef_window) = x11_window(native_view) else {
        return;
    };
    pointer_focus::forget(cef_window);
    let Some(host) = embed_host_for_cef_window(cef_window) else {
        return;
    };
    let (connection, _) = x11_connection();
    let _ = connection.unmap_window(host);
    let _ = connection.flush();
}

fn wm_protocols_atoms(connection: &RustConnection) -> Option<(u32, u32)> {
    static ATOMS: OnceLock<Option<(u32, u32)>> = OnceLock::new();
    *ATOMS.get_or_init(|| {
        let wm_protocols = connection
            .intern_atom(false, b"WM_PROTOCOLS")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let wm_delete_window = connection
            .intern_atom(false, b"WM_DELETE_WINDOW")
            .ok()?
            .reply()
            .ok()?
            .atom;
        (wm_protocols != 0 && wm_delete_window != 0).then_some((wm_protocols, wm_delete_window))
    })
}

/// Phase 1 of Linux windowed browser teardown (`linux_deferred_close.rs`): registers `cef_window`
/// for `DestroyNotify` delivery on `cef-x11-focus` before selecting `SUBSTRUCTURE_NOTIFY` and
/// querying its children (eliminating any lost-wakeup window), then sends `WM_DELETE_WINDOW`
/// directly to each Aura child so `DesktopWindowTreeHostPlatform::CloseNow` completes its
/// synchronous `DestroyCompositorFrameSink` before destroying the X11 window.
pub(super) fn request_aura_child_close(browser_id: i32, native_view: *mut c_void) -> Vec<u32> {
    let Some(cef_window) = x11_window(native_view) else {
        return Vec::new();
    };
    let Some((connection, _)) = try_x11_connection() else {
        return Vec::new();
    };
    let Some((wm_protocols, wm_delete_window)) = wm_protocols_atoms(connection) else {
        return Vec::new();
    };
    pointer_focus::watch_closing_parent(cef_window, browser_id);
    let _ = connection.change_window_attributes(
        cef_window,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
    );
    let children = connection
        .query_tree(cef_window)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|tree| tree.children)
        .unwrap_or_default();
    if children.is_empty() {
        pointer_focus::forget_closing_parent(browser_id);
        return Vec::new();
    }
    for &child in &children {
        let event = ClientMessageEvent::new(
            32,
            child,
            wm_protocols,
            [wm_delete_window, x11rb::CURRENT_TIME, 0, 0, 0],
        );
        let _ = connection.send_event(false, child, EventMask::NO_EVENT, event);
    }
    let _ = connection.flush();
    children
}

/// Whether `cef_window` still has any live Aura child X11 window (polled during app shutdown once
/// GPUI's foreground executor has stopped reading `cef-x11-focus`).
pub(super) fn has_live_aura_children(native_view: *mut c_void) -> bool {
    let Some(cef_window) = x11_window(native_view) else {
        return false;
    };
    let Some((connection, _)) = try_x11_connection() else {
        return false;
    };
    connection
        .query_tree(cef_window)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .is_some_and(|tree| !tree.children.is_empty())
}

pub(super) fn forget_watched_closing_children(browser_id: i32) {
    pointer_focus::forget_closing_parent(browser_id);
}

/// Runs one CEF + glib pump step during shutdown after `invalidate_message_pump()` has stopped the
/// GPUI foreground pump task, so pending Linux deferred closes can finish tearing down their Aura
/// compositor and `CefWindowX11` cleanly before `cef::shutdown()`.
pub(super) fn pump_once_for_shutdown() {
    let _ = perform_message_loop_work();
}

/// Detaches every embed host still inside the GPUI window `parent`, the same way
/// `release_native_view` detaches one, before GPUI destroys that window.
pub(super) fn detach_native_views_from_parent(parent: *mut c_void) {
    let Some(parent) = x11_window(parent) else {
        return;
    };
    let hosts: Vec<X11Window> = EMBED_HOST_BY_CEF_WINDOW
        .lock()
        .expect("CEF embed-host registry mutex should not be poisoned")
        .as_ref()
        .map(|hosts| hosts.values().copied().collect())
        .unwrap_or_default();
    if hosts.is_empty() {
        return;
    }
    let (connection, screen_index) = x11_connection();
    let root = connection.setup().roots[*screen_index].root;
    let mut detached = false;
    for host in hosts {
        let host_parent = connection
            .query_tree(host)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|tree| tree.parent);
        if host_parent != Some(parent) {
            continue;
        }
        let _ = connection.unmap_window(host);
        let _ = connection.reparent_window(host, root, 0, 0);
        detached = true;
    }
    // GPUI destroys the parent on its own connection as soon as the observers return.
    if detached && let Ok(cookie) = connection.get_input_focus() {
        let _ = cookie.reply();
    }
}

/// Moves the page's embed host into `parent` (another Ghostex window's X11 window), keeping the
/// page running: the side panel's own window (app/side_panel_window/). With `from`, only a page
/// whose host is in `from` moves. The host keeps its mapped state; the next frame places it.
pub(super) fn reparent_pane_native_view(
    view: *mut c_void,
    parent: *mut c_void,
    from: *mut c_void,
) -> bool {
    let (Some(cef_window), Some(parent)) = (x11_window(view), x11_window(parent)) else {
        return false;
    };
    let Some(host) = embed_host_for_cef_window(cef_window) else {
        return false;
    };
    let (connection, _) = x11_connection();
    let current = connection
        .query_tree(host)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|tree| tree.parent);
    if current == Some(parent) {
        return false;
    }
    if let Some(from) = x11_window(from)
        && current != Some(from)
    {
        return false;
    }
    let _ = connection.reparent_window(host, parent, 0, 0);
    let _ = connection.flush();
    true
}

pub(super) fn browser_native_close_finished(native_view: *mut c_void) {
    let Some(cef_window) = x11_window(native_view) else {
        return;
    };
    pointer_focus::forget(cef_window);
    forget_corner_shape(cef_window);
    if let Some(views) = PAINT_HELD
        .lock()
        .expect("CEF paint-hold mutex should not be poisoned")
        .as_mut()
    {
        views.remove(&cef_window);
    }
    let host = EMBED_HOST_BY_CEF_WINDOW
        .lock()
        .expect("CEF embed-host registry mutex should not be poisoned")
        .as_mut()
        .and_then(|hosts| hosts.remove(&cef_window));
    let Some(host) = host else {
        return;
    };
    let (connection, _) = x11_connection();
    let _ = connection.destroy_window(host);
    let _ = connection.flush();
}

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

pub(super) fn set_native_view_frame(
    native_view: *mut c_void,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale_factor: f32,
) {
    let Some(window) = x11_window(native_view) else {
        return;
    };
    /*
    The shared shell passes gpui logical pixels with a top-left origin. X11
    child-window placement is physical pixels relative to the parent's
    top-left, and X11 has no per-window scale query, so the conversion uses
    the scale factor GPUI computed for the parent window. Zero extents are
    clamped to 1: a zero-size X window is a BadValue protocol error, and the
    shared shell hides collapsed surfaces via set_native_view_visible rather
    than zero-sizing them.
    */
    let scale = if scale_factor > 0.0 {
        scale_factor as f64
    } else {
        1.0
    };
    // Chromium's own scale: the page does not grow with the app's zoom.
    pointer_focus::note_scale(window, scale / f64::from(crate::app::app_zoom::app_zoom()));
    let scaled_x = (x * scale).round() as i32;
    let scaled_y = (y * scale).round() as i32;
    let scaled_width = (width * scale).round().max(1.0) as u32;
    let scaled_height = (height * scale).round().max(1.0) as u32;
    let (connection, _) = x11_connection();
    // The embed host carries the position inside the GPUI window; the CEF
    // window stays pinned at the host's origin with the host's full size so
    // CefWindowX11's ConfigureNotify handling resizes the browser widget.
    if let Some(host) = embed_host_for_cef_window(window) {
        let host_values = ConfigureWindowAux::new()
            .x(scaled_x)
            .y(scaled_y)
            .width(scaled_width)
            .height(scaled_height);
        let _ = connection.configure_window(host, &host_values);
        let cef_values = ConfigureWindowAux::new()
            .x(0)
            .y(0)
            .width(scaled_width)
            .height(scaled_height);
        let _ = connection.configure_window(window, &cef_values);
    } else {
        let values = ConfigureWindowAux::new()
            .x(scaled_x)
            .y(scaled_y)
            .width(scaled_width)
            .height(scaled_height);
        let _ = connection.configure_window(window, &values);
    }
    reshape_corners_for_frame(window, scaled_width, scaled_height);
    let _ = connection.flush();
}

/// A CEF window's rounded corners: physical radii (top-left, top-right, bottom-right, bottom-left)
/// and the frame size they were last cut for.
#[derive(Clone, Copy, Default, PartialEq)]
struct CornerShape {
    radii: [u32; 4],
    width: u32,
    height: u32,
}

/// Each CEF window's frame size and corner radii, by CEF window id, from its first frame until it
/// closes.
static CORNER_SHAPES: Mutex<Option<HashMap<X11Window, CornerShape>>> = Mutex::new(None);

/// CDXC:Workarea 2026-11-15 WHY:
/// A page is an X11 child window over the GPUI window, so nothing GPUI paints can round it; with the work area frame on, its square corners sat over the card's rounded ones. The page's embed host takes an XShape bounding and input shape cut to the card's inner corners (the CEF window inside it is clipped by its parent), so the card's corner and border show through and clicks there reach the card. The shape is recut whenever the page's frame changes size. XShape has no partial coverage, so the arc is whole pixels.
/// SEE-ALSO: app/element/work_area_frame.rs (`clip_native_view_to_work_area_frame`), cef/windows.rs (`set_native_view_corner_radii`), native/macos/GpuiWindowCorners.h (the macOS clip).
pub(super) fn set_native_view_corner_radii(
    native_view: *mut c_void,
    radii: [f32; 4],
    scale_factor: f32,
) {
    let Some(window) = x11_window(native_view) else {
        return;
    };
    let scale = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let radii = radii.map(|radius| (radius.max(0.0) * scale).round() as u32);
    let shape = {
        let mut shapes = CORNER_SHAPES
            .lock()
            .expect("CEF corner-shape mutex should not be poisoned");
        let shape = shapes
            .get_or_insert_with(HashMap::new)
            .entry(window)
            .or_default();
        if shape.radii == radii {
            return;
        }
        shape.radii = radii;
        *shape
    };
    if shape.width > 0 && shape.height > 0 {
        apply_corner_shape(window, shape);
        let _ = x11_connection().0.flush();
    }
}

/// Records a CEF window's new frame size and recuts its shape when it has rounded corners.
fn reshape_corners_for_frame(window: X11Window, width: u32, height: u32) {
    let shape = {
        let mut shapes = CORNER_SHAPES
            .lock()
            .expect("CEF corner-shape mutex should not be poisoned");
        let shape = shapes
            .get_or_insert_with(HashMap::new)
            .entry(window)
            .or_default();
        if shape.width == width && shape.height == height {
            return;
        }
        shape.width = width;
        shape.height = height;
        *shape
    };
    if shape.radii != [0; 4] {
        apply_corner_shape(window, shape);
    }
}

fn forget_corner_shape(window: X11Window) {
    if let Some(shapes) = CORNER_SHAPES
        .lock()
        .expect("CEF corner-shape mutex should not be poisoned")
        .as_mut()
    {
        shapes.remove(&window);
    }
}

/// Sets the embed host's bounding and input shapes to `shape`, or removes them when every corner
/// is square.
fn apply_corner_shape(window: X11Window, shape: CornerShape) {
    let (connection, _) = x11_connection();
    let target = embed_host_for_cef_window(window).unwrap_or(window);
    if shape.radii == [0; 4] {
        for kind in [SK::BOUNDING, SK::INPUT] {
            let _ = connection.shape_mask(SO::SET, kind, target, 0, 0, x11rb::NONE);
        }
        return;
    }
    let rectangles = rounded_rectangle_bands(shape);
    for kind in [SK::BOUNDING, SK::INPUT] {
        let _ = connection.shape_rectangles(
            SO::SET,
            kind,
            ClipOrdering::UNSORTED,
            target,
            0,
            0,
            &rectangles,
        );
    }
}

/// How far a corner of radius `radius` cuts into pixel row `row`, counted from that corner's edge.
fn corner_inset(radius: u32, row: u32) -> u32 {
    if row >= radius {
        return 0;
    }
    let radius = f64::from(radius);
    let from_centre = radius - (f64::from(row) + 0.5);
    let reach = (radius * radius - from_centre * from_centre)
        .max(0.0)
        .sqrt();
    (radius - reach).round() as u32
}

/// `shape`'s rounded rectangle as horizontal bands, one rectangle per run of rows with the same
/// insets.
fn rounded_rectangle_bands(shape: CornerShape) -> Vec<Rectangle> {
    let CornerShape {
        radii,
        width,
        height,
    } = shape;
    let limit = width.min(height) / 2;
    let [top_left, top_right, bottom_right, bottom_left] = radii.map(|radius| radius.min(limit));
    let insets = |row: u32| {
        let from_bottom = height - 1 - row;
        let left = corner_inset(top_left, row).max(corner_inset(bottom_left, from_bottom));
        let right = corner_inset(top_right, row).max(corner_inset(bottom_right, from_bottom));
        (left, right)
    };
    let mut bands: Vec<Rectangle> = Vec::new();
    let mut start = 0;
    while start < height {
        let current = insets(start);
        let mut end = start + 1;
        while end < height && insets(end) == current {
            end += 1;
        }
        let (left, right) = current;
        let band_width = width.saturating_sub(left + right);
        if band_width > 0 {
            bands.push(Rectangle {
                x: left.min(i16::MAX as u32) as i16,
                y: start.min(i16::MAX as u32) as i16,
                width: band_width.min(u16::MAX as u32) as u16,
                height: (end - start).min(u16::MAX as u32) as u16,
            });
        }
        start = end;
    }
    bands
}

pub(super) fn log_resize_diagnostic(
    _browser_id: i32,
    _width: i32,
    _height: i32,
    _frame_us: u64,
    _was_resized_us: u64,
    _total_us: u64,
) {
}

/// A panel slide only needs the page out of sight for its few frames; it comes back without a fade.
pub(super) fn set_native_view_motion_hidden(
    native_view: *mut c_void,
    hidden: bool,
    _fade_in_seconds: f64,
) {
    set_native_view_visible(native_view, !hidden);
}

/// The CEF windows held out of sight until their page paints, each with whether it is to be shown
/// (`set_native_view_visible`) once it did.
static PAINT_HELD: Mutex<Option<HashMap<X11Window, bool>>> = Mutex::new(None);

/// Keeps a page's embed host unmapped until the page painted its first frame.
///
/// CDXC:CefRuntime 2026-12-28 WHY:
/// A child X window cannot be made see-through as on macOS and Windows, so a Live page went on screen as soon as its HTML was in, and Chromium filled it with GTK's light window colour until the first frame: a white flash in the dark theme. An unmapped host hides that, and Chromium does not notice it and draws on (CDXC:CefRuntime 2026-12-26 on `set_native_view_asleep`).
pub(super) fn set_native_view_paint_held(native_view: *mut c_void, held: bool) -> bool {
    let Some(window) = x11_window(native_view) else {
        return false;
    };
    let shows = {
        let mut views = PAINT_HELD
            .lock()
            .expect("CEF paint-hold mutex should not be poisoned");
        let views = views.get_or_insert_with(HashMap::new);
        if held {
            views.insert(window, false);
            return true;
        }
        views.remove(&window)
    };
    if shows == Some(true) {
        set_native_view_visible(native_view, true);
    }
    true
}

/// Notes what a held view is to be once its page painted; returns whether it is held.
fn note_held_view(window: X11Window, visible: bool) -> bool {
    PAINT_HELD
        .lock()
        .expect("CEF paint-hold mutex should not be poisoned")
        .as_mut()
        .and_then(|views| views.get_mut(&window))
        .map(|shows| *shows = visible)
        .is_some()
}

pub(super) fn set_native_view_visible(native_view: *mut c_void, visible: bool) {
    let Some(window) = x11_window(native_view) else {
        return;
    };
    // Map/unmap mirrors NSView.hidden: the window keeps its geometry and
    // browser state, it just stops being composited. Neither request moves
    // keyboard focus; the shared shell's blur() handles focus release.
    // With an embed host the host is the mapped/unmapped unit so the CEF
    // window's own mapped state (owned by CefWindowX11) stays untouched.
    let visible = !note_held_view(window, visible) && visible;
    let (connection, _) = x11_connection();
    let target = embed_host_for_cef_window(window).unwrap_or(window);
    if visible {
        let _ = connection.map_window(target);
    } else {
        let _ = connection.unmap_window(target);
    }
    let _ = connection.flush();
    if visible && PUMP_INSTALLED.load(Ordering::SeqCst) {
        // Mapping a windowed X11 host while the pump is sleeping on a dormant timer must wake
        // immediately so `dispatch_pending_glib_main_context_sources()` drains MapNotify/Expose.
        schedule_message_pump_work(0);
    }
}

/// Tells Chromium that a page is put away, or back.
///
/// CDXC:CefRuntime 2026-12-26 WHY:
/// Chromium on X11 does not notice that the window around its page was unmapped: a hidden page went on drawing every frame and saw itself as visible, where macOS and Windows put it to sleep. It does follow its own window's `_NET_WM_STATE`, the way it sleeps while a window manager has it minimized, so the state is set on it here (as CEF's own sample app does). Only for a page that is put away (`CefBrowser::set_visible`), not for the few frames of a panel's slide.
pub(super) fn set_native_view_asleep(native_view: *mut c_void, asleep: bool) {
    static STATE_ATOMS: OnceLock<Option<(u32, u32)>> = OnceLock::new();
    let Some(window) = x11_window(native_view) else {
        return;
    };
    let (connection, _) = x11_connection();
    let atom = |name: &[u8]| {
        let atom = connection.intern_atom(false, name).ok()?.reply().ok()?.atom;
        (atom != 0).then_some(atom)
    };
    let atoms =
        STATE_ATOMS.get_or_init(|| Some((atom(b"_NET_WM_STATE")?, atom(b"_NET_WM_STATE_HIDDEN")?)));
    let Some((state, hidden)) = *atoms else {
        return;
    };
    let states: &[u32] = if asleep { &[hidden] } else { &[] };
    let _ = connection.change_property32(PropMode::REPLACE, window, state, AtomEnum::ATOM, states);
    let _ = connection.flush();
    if PUMP_INSTALLED.load(Ordering::SeqCst) {
        // Chromium reads its X events only while the pump runs.
        schedule_message_pump_work(0);
    }
}

/// Lets Chromium draw a hidden page, or stops it again (cef/shell/agent_page_wake.rs). The page's
/// window stays unmapped, so nobody sees it and it needs no other place.
pub(super) fn set_native_view_awake_out_of_sight(
    native_view: *mut c_void,
    awake: bool,
    _distance: f64,
) {
    set_native_view_asleep(native_view, !awake);
}

/// Not read on Linux: a Code window switch there waits out its fixed hold.
pub(super) fn native_view_content_identity(_native_view: *mut c_void) -> u64 {
    0
}

pub(super) fn order_native_view_front(native_view: *mut c_void) {
    let Some(window) = x11_window(native_view) else {
        return;
    };
    // Mirrors the macOS reorder above all current siblings: dropdown CEF
    // panels are reused across opens while other child windows keep being
    // created, so showing one must re-assert its top stacking position.
    let (connection, _) = x11_connection();
    let target = embed_host_for_cef_window(window).unwrap_or(window);
    let values = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
    let _ = connection.configure_window(target, &values);
    let _ = connection.flush();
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
    if PUMP_INSTALLED.load(Ordering::SeqCst) {
        schedule_message_pump_work(0);
    }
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
