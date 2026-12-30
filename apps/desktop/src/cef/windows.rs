/*
CDXC:CefRuntime 2026-07-04:
Windows platform adapter for the shared windowed-CEF backend (cef/shell.rs).
This module owns only the truly per-OS pieces: the helper-exe subprocess
path, a message-only HWND that turns CEF's on_schedule_message_pump_work
callbacks into main-thread cef::do_message_loop_work() steps, and child-HWND
frame/visibility/focus operations. All browser/bridge/runtime logic stays
OS-agnostic in cef/shell.rs. Handles cross this seam as opaque `*mut c_void`;
only this file treats them as HWNDs.

Written without Windows hardware (P2 best-effort bring-up): the pump-state
machine mirrors apps/desktop/native/macos/GpuiCefAppKitHooks.m semantics 1:1 except
that timer-queue timers replace the uncancellable dispatch_after generation
counter. Runtime behavior needs device verification.
*/

use anyhow::{Context as _, Result};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreateEllipticRgn, CreateRectRgn, CreateSolidBrush, DCX_CACHE, DeleteObject,
    FillRect, GetDCEx, HBRUSH, HRGN, RGN_AND, RGN_DIFF, RGN_OR, ReleaseDC, ScreenToClient,
    SetWindowRgn,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateTimerQueueTimer, DeleteTimerQueueTimer, GetCurrentProcessId, GetCurrentThreadId,
    WT_EXECUTEINTIMERTHREAD, WT_EXECUTEONLYONCE,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus, SetFocus};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GWL_EXSTYLE,
    GetAncestor, GetClientRect, GetForegroundWindow, GetParent, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, HC_ACTION, HWND_MESSAGE, HWND_TOP, IsChild, IsWindow, LWA_ALPHA,
    MOUSEHOOKSTRUCT, PostMessageW, RegisterClassW, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetParent, SetWindowLongPtrW,
    SetWindowPos, SetWindowsHookExW, ShowWindow, USER_DEFAULT_SCREEN_DPI, WH_KEYBOARD, WH_MOUSE,
    WM_APP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_NCDESTROY,
    WM_RBUTTONDOWN, WM_SIZE, WM_XBUTTONDOWN, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP,
};

const PUMP_WINDOW_CLASS_NAME: &str = "GhostexGpuiCefMessagePump";
/// Private pump-window message: LPARAM carries the CEF-requested delay in ms.
const WM_GHOSTEX_SCHEDULE_PUMP_WORK: u32 = WM_APP + 0x47;
/// Private pump-window message: pending pump work is due. WPARAM is the number of its timer.
const WM_GHOSTEX_PUMP_WORK_DUE: u32 = WM_APP + 0x48;
/// Matches GhostexGpuiCEFMessagePumpPlaceholderDelayMs in the macOS shim.
const PUMP_PLACEHOLDER_DELAY_MS: i64 = i32::MAX as i64;
/// Matches GhostexGpuiCEFMessagePumpImmediateTimerDelayMs in the macOS shim.
const PUMP_IMMEDIATE_TIMER_DELAY_MS: i64 = 1000 / 120;
/// Safety cap while CEF is still bootstrapping (`!context_initialized()`), keeping startup latency
/// identical to the historical 30 Hz cap.
const PUMP_STARTUP_MAX_TIMER_DELAY_MS: i64 = 1000 / 30;
/// Steady fallback safety cap while at least one browser page is visible (1 Hz, matching
/// upstream OpenCode `AWAKE_IDLE_PUMP_DELAY` 866cfb0858). Real CEF work reported through
/// `on_schedule_message_pump_work(delay_ms)` still wakes immediately or at its exact delay.
const PUMP_IDLE_MAX_TIMER_DELAY_MS: i64 = 1_000;
/// Finite fallback safety cap when zero browser pages are visible (~0.03 Hz, matching upstream
/// OpenCode `DORMANT_IDLE_PUMP_DELAY` 866cfb0858 and honoring CEF 158's periodic
/// `do_message_loop_work` contract).
const PUMP_DORMANT_MAX_TIMER_DELAY_MS: i64 = 30_000;
/// How long CEF may ask for immediate work back to back, each step run straight from the posted
/// pump message, before one step goes through the timer so paint and input run first.
const PUMP_IMMEDIATE_BURST: std::time::Duration = std::time::Duration::from_millis(8);
/// Subclass id of the page-background painter on a CEF host window.
const HOST_BACKGROUND_SUBCLASS_ID: usize = 0x4758_4247;

/// Pump HWND as usize (0 = not created). Written on the main thread during
/// install; read from any thread by schedule_message_pump_work (PostMessageW
/// is the only cross-thread operation, and it is thread-safe by contract).
static PUMP_HWND: AtomicUsize = AtomicUsize::new(0);
static PUMP_INSTALLED: AtomicBool = AtomicBool::new(false);
static PUMP_WORK_PENDING: AtomicBool = AtomicBool::new(false);
static PUMP_WORK_ACTIVE: AtomicBool = AtomicBool::new(false);
static PUMP_REENTRANCY_DETECTED: AtomicBool = AtomicBool::new(false);
static PUMP_DISPATCH_PENDING: AtomicBool = AtomicBool::new(false);
static PUMP_DISPATCH_DELAY_MS: Mutex<i64> = Mutex::new(PUMP_PLACEHOLDER_DELAY_MS);

thread_local! {
    /// When the pump's pending one-shot timer is due (main thread).
    static PUMP_TIMER_DUE: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
    /// That timer and its number, which tells its message from an earlier timer's (main thread).
    static PUMP_TIMER: std::cell::Cell<(HANDLE, usize)> =
        const { std::cell::Cell::new((std::ptr::null_mut(), 0)) };
    /// When the current run of back-to-back immediate pump steps began (main thread).
    static PUMP_IMMEDIATE_BURST_START: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

/// libcef.dll, loaded from the verified runtime folder for the rest of the process.
pub(super) struct PlatformCefRuntime {
    library: std::path::PathBuf,
}

impl PlatformCefRuntime {
    /// The libcef.dll this process loaded by its full path. The delay-loaded CEF calls bind to
    /// the module of that name already in the process, which is this one.
    pub(super) fn library_path(&self) -> Option<std::path::PathBuf> {
        Some(self.library.clone())
    }
}

/// CDXC:CefRuntime 2026-09-28 WHY:
/// ghostex-gpui.exe delay-loads libcef.dll (apps/desktop/build.rs) so it starts without the optional web runtime. Before the first CEF call this loads the installed component's libcef.dll by full path with LOAD_WITH_ALTERED_SEARCH_PATH, so its own imports (chrome_elf.dll) resolve from that folder and the delay-load helper then finds the module already loaded. The folder also goes first on PATH, for the helper subprocess (load-time linked) and anything Chromium loads by name, which is exactly what the bootstrap arranged before it stopped installing CEF; SetDllDirectoryW is not used because it would put Chromium's DLLs ahead of System32 for the whole app. Development layouts keep the DLL beside the executable, which is the same path.
pub(super) fn load_cef_runtime() -> Result<PlatformCefRuntime> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
    };

    let runtime_dir = std::env::var_os(crate::cef_component_window::CEF_RUNTIME_DIR_ENV)
        .map(std::path::PathBuf::from)
        .context("verified CEF runtime directory is not configured")?;
    let library = runtime_dir.join("libcef.dll");
    if !library.is_file() {
        anyhow::bail!("verified CEF runtime is missing {}", library.display());
    }
    let library_wide = library
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<u16>>();
    // SAFETY: the path is a NUL-terminated UTF-16 string that outlives the call; the module
    // handle is never freed, because CEF stays loaded until the process exits.
    unsafe {
        if LoadLibraryExW(
            library_wide.as_ptr(),
            std::ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        )
        .is_null()
        {
            anyhow::bail!(
                "Windows could not load {}: {}",
                library.display(),
                std::io::Error::last_os_error()
            );
        }
    }
    let current_path = std::env::var_os("PATH").unwrap_or_default();
    // First, not just present: a Ghostex started by an older version's updater inherits that
    // version's runtime folder at the front of PATH (GitHub #889), and the helper processes take
    // the first libcef.dll they find there.
    if std::env::split_paths(&current_path).next().as_ref() != Some(&runtime_dir) {
        let joined = std::env::join_paths(
            std::iter::once(runtime_dir.clone())
                .chain(std::env::split_paths(&current_path).filter(|path| *path != runtime_dir)),
        )
        .context("the CEF runtime folder cannot be added to PATH")?;
        // SAFETY: runs on the main thread inside cef::initialize, before CEF starts its own
        // threads, and Windows serialises environment reads and writes itself.
        unsafe { std::env::set_var("PATH", joined) };
    }
    if crate::shared_settings::shared_sidebar_settings_snapshot().debugging_mode()
        && crate::support_logs::scenario_id_enabled("native.host.lifecycle")
    {
        eprintln!(
            "Ghostex CEF runtime: verified Windows component {}",
            runtime_dir.display()
        );
    }
    Ok(PlatformCefRuntime { library })
}

pub(super) fn prepare_application() {
    // macOS disables AppKit crash-state restoration here; Windows has no
    // equivalent process-level state to prepare before CEF touches it.
}

pub(super) fn install_application_hooks() {
    // The macOS CefAppProtocol/sendEvent swizzle and Edit-menu install have
    // no Windows counterpart: Chromium's Windows message pump needs no host
    // application protocol, and edit-command dispatch (Ctrl+A/C/V/X) reaches
    // the focused Chromium child HWND through normal Win32 key routing.
    install_real_press_hooks();
}

static REAL_PRESS_HOOKS_INSTALLED: AtomicBool = AtomicBool::new(false);

/// CDXC:Browser 2026-11-26 DECISION:
/// Coordinator, on the user's behalf (re-check of #762, N3): a file chooser on a page an agent drives opens only when a real person's press on that same page came after the agent's input (cef/shell/hidden_page_dialogs.rs). Chromium's windows belong to this, the main, thread (CEF runs on the external pump here), so a mouse and a keyboard hook on this thread see every press the user gives them, as window messages that DevTools input never becomes. A mouse button going down reports the window it lands on and its parents, a key going down the window holding focus and its parents; only a page's own host window is kept. Mouse moves do not count, unlike the system-wide `GetLastInputInfo` this replaces.
fn install_real_press_hooks() {
    if REAL_PRESS_HOOKS_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    unsafe {
        let thread = GetCurrentThreadId();
        SetWindowsHookExW(
            WH_MOUSE,
            Some(real_mouse_press_hook),
            std::ptr::null_mut(),
            thread,
        );
        SetWindowsHookExW(
            WH_KEYBOARD,
            Some(real_key_press_hook),
            std::ptr::null_mut(),
            thread,
        );
    }
}

unsafe extern "system" fn real_mouse_press_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32
        && matches!(
            wparam as u32,
            WM_LBUTTONDOWN
                | WM_RBUTTONDOWN
                | WM_MBUTTONDOWN
                | WM_XBUTTONDOWN
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
        )
        && lparam != 0
    {
        let hwnd = unsafe { (*(lparam as *const MOUSEHOOKSTRUCT)).hwnd };
        // A scroll is no press: it closes the page's menus (receive_scroll in
        // linux_x11_pointer_focus.rs) but answers no file chooser.
        if !matches!(wparam as u32, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
            note_real_press_in(hwnd);
        }
        if matches!(
            wparam as u32,
            WM_LBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
        ) {
            note_page_press_in(hwnd);
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn real_key_press_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Bit 31 of the key's flags is its transition: 0 while it goes down.
    if code == HC_ACTION as i32 && (lparam as u32) >> 31 == 0 {
        note_real_press_in(unsafe { GetFocus() });
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// Reports a real press in `hwnd` for it and each of its parents; only a page's host is kept.
fn note_real_press_in(mut hwnd: HWND) {
    while !hwnd.is_null() {
        super::shell::note_real_user_press(hwnd.cast());
        hwnd = unsafe { GetParent(hwnd) };
    }
}

/// Reports a left press or a scroll in `hwnd` to the page whose host is it or one of its parents.
///
/// CDXC:ContextMenus 2026-12-15 WHY:
/// User: right-click in a Live page, then a click on the page, and "the right click menu from before doesn't go away". The page taking focus was the only page press Windows reported (popup_dismissal::PagePointerPress), and a page keeps its focus while its own right-click menu is up (the menu window never activates), so the next click on it reported nothing. Linux reports the press itself (cef/linux_x11_pointer_focus.rs) and macOS its AppKit mouse-down; Windows now does too, from this hook. Left button and scrolls only, like Linux: the right-click that opens a menu must not count as a click away from it.
fn note_page_press_in(mut hwnd: HWND) {
    while !hwnd.is_null() {
        if super::shell::receive_native_page_press(hwnd.cast()) {
            return;
        }
        hwnd = unsafe { GetParent(hwnd) };
    }
}

/// Brings this process's main window to the front when Ghostex is launched while it already runs: the largest
/// visible top-level window without an owner, which skips app modals attached to the main window.
pub(super) fn activate_running_app() {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, SW_RESTORE, SetForegroundWindow,
    };
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `lparam` is the `best` tuple below, alive for the whole EnumWindows call.
        let best = unsafe { &mut *(lparam as *mut (HWND, i64)) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != std::process::id()
            || unsafe { IsWindowVisible(hwnd) } == 0
            || !unsafe { GetWindow(hwnd, GW_OWNER) }.is_null()
        {
            return 1;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe { GetWindowRect(hwnd, &mut rect) };
        let area = i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top);
        if area > best.1 {
            *best = (hwnd, area);
        }
        1
    }
    let mut best: (HWND, i64) = (std::ptr::null_mut(), 0);
    // SAFETY: `visit` only reads windows and writes through the pointer to `best`.
    unsafe { EnumWindows(Some(visit), &mut best as *mut (HWND, i64) as LPARAM) };
    if best.0.is_null() {
        return;
    }
    // SAFETY: `best.0` is a live top-level window of this process found above.
    unsafe {
        if IsIconic(best.0) != 0 {
            ShowWindow(best.0, SW_RESTORE);
        }
        SetForegroundWindow(best.0);
    }
}

pub(super) fn install_message_pump(_cx: &gpui::App) {
    // The GPUI app context is unused here: PostMessageW to the message-only
    // pump HWND is the OS-level main-thread scheduler, so the pump needs no
    // gpui executor (unlike Linux, where gpui's foreground executor is the
    // only way into the main event loop).
    if PUMP_INSTALLED.load(Ordering::SeqCst) {
        return;
    }

    ensure_pump_window();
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
    stop_pump_timer();
    PUMP_TIMER_DUE.set(None);
}

pub(super) fn schedule_message_pump_work(delay_ms: i64) {
    let Ok(mut pending_delay_ms) = PUMP_DISPATCH_DELAY_MS.lock() else {
        return;
    };
    let should_post = !PUMP_DISPATCH_PENDING.load(Ordering::SeqCst);
    if should_post {
        *pending_delay_ms = delay_ms;
        PUMP_DISPATCH_PENDING.store(true, Ordering::SeqCst);
    } else if delay_ms < PUMP_PLACEHOLDER_DELAY_MS {
        // Keep the earliest real deadline while a pump dispatch message is already in flight so
        // an immediate (`0`) wake from an IO/renderer thread is never overwritten by a later
        // delayed timer.
        if *pending_delay_ms >= PUMP_PLACEHOLDER_DELAY_MS {
            *pending_delay_ms = delay_ms;
        } else {
            *pending_delay_ms = (*pending_delay_ms).min(delay_ms);
        }
    }
    drop(pending_delay_ms);
    if !should_post {
        return;
    }

    let hwnd = pump_hwnd();
    if hwnd.is_null() {
        PUMP_DISPATCH_PENDING.store(false, Ordering::SeqCst);
        return;
    }
    unsafe {
        PostMessageW(
            hwnd,
            WM_GHOSTEX_SCHEDULE_PUMP_WORK,
            0 as WPARAM,
            0 as LPARAM,
        );
    }
}

pub(super) fn apply_platform_settings(settings: &mut cef::Settings) {
    /*
    On macOS the bundle layout discovers the helper apps; on Windows CEF
    re-launches the main executable for subprocesses unless
    browser_subprocess_path points at the dedicated helper, so the packaged
    layout must place ghostex-gpui-cef-helper.exe beside the main exe.
    */
    let executable =
        std::env::current_exe().expect("failed to resolve GPUI executable path for CEF helper");
    let helper = executable
        .parent()
        .expect("GPUI executable path has no parent directory")
        .join("ghostex-gpui-cef-helper.exe");
    settings.browser_subprocess_path = cef::CefString::from(helper.to_string_lossy().as_ref());
    let runtime_dir = std::env::var_os(crate::cef_component_window::CEF_RUNTIME_DIR_ENV)
        .map(std::path::PathBuf::from)
        .expect("verified CEF runtime directory must be configured before CEF initialization");
    settings.resources_dir_path = cef::CefString::from(runtime_dir.to_string_lossy().as_ref());
    settings.locales_dir_path =
        cef::CefString::from(runtime_dir.join("locales").to_string_lossy().as_ref());
}

/// CDXC:CefRuntime 2026-10-07 WHY:
/// Without overlay scrollbars Chromium on Windows draws a scrollbar with a solid track and arrow buttons, and an element scroller on a dark page that does not declare `color-scheme: dark` (most HTML files opened in Files, most websites) gets a white track. Chromium's `OverlayScrollbar` feature (chrome://flags#overlay-scrollbars) draws the thin Fluent overlay thumb with no track instead, close to macOS, for every CEF page at once (Files, browser tabs, the Code view, extension views) without injecting CSS into anyone's page. The old `FluentScrollbar` / `FluentOverlayScrollbar` feature names are gone in Chromium 154 (Fluent is always on), so this is the only switch that does it. SEE-ALSO: cef/linux_x11.rs sets the same feature.
///
/// CDXC:CefRuntime 2026-12-11 WHY:
/// Chromium's own Windows occlusion check (`CalculateNativeWinOcclusion`, run in the browser process) decides a page whose window it thinks is covered is hidden and stops drawing it. It misjudges Ghostex's pages: a page's host is a layered child window with a rounded-corner region (`ensure_child_composited_by_dwm`, `set_native_view_paint_held`, `apply_corner_shape`), which that check does not treat as a plain visible window, so in a Live page window a video showed about two frames and GIFs stood still while the window was in plain sight (GitHub #1564). Ghostex already tells each page when it is hidden (`set_visible`, Auto Sleep), so the check is turned off. `disable-backgrounding-occluded-windows` was only handed to the child processes (lifecycle.rs), and Chromium reads it in the browser process, so it goes here too.
pub(super) fn append_platform_command_line_switches(command_line: &mut cef::CommandLine) {
    use cef::ImplCommandLine as _;
    super::shell::append_chromium_feature(command_line, "enable-features", "OverlayScrollbar");
    super::shell::append_chromium_feature(
        command_line,
        "disable-features",
        "CalculateNativeWinOcclusion",
    );
    command_line.append_switch(Some(&cef::CefString::from(
        "disable-backgrounding-occluded-windows",
    )));
    // Pin Chromium's GPU process to the DXGI adapter GPUI draws on so shared D3D11 NT
    // handles open on the same GPU on hybrid iGPU + dGPU systems instead of defaulting to
    // DXGI Adapter 0. Skip software adapters (WARP / Microsoft Basic Render Driver).
    if gpui_windows::is_software_adapter() != Some(true)
        && let Some((high, low)) = gpui_windows::adapter_luid()
    {
        let luid = format!("{high},{low}");
        command_line.append_switch_with_value(
            Some(&cef::CefString::from("use-adapter-luid")),
            Some(&cef::CefString::from(luid.as_str())),
        );
        super::shell::gpu_frames::note_windows_chromium_adapter_luid((high, low));
    }
}

pub(super) fn child_window_info(
    parent_native_view: *mut c_void,
    bounds: &cef::Rect,
) -> cef::WindowInfo {
    /*
    CEF's default runtime style is Chrome when the Chrome runtime is enabled.
    On Windows that style ignores the client-provided child HWND contract and
    creates a separate top-level Chromium window with browser chrome. Embedded
    Ghostex panes are Alloy child windows, so select that style explicitly
    rather than relying on CEF's platform-dependent default.
    */
    let mut window_info =
        cef::WindowInfo::default().set_as_child(cef::sys::HWND(parent_native_view.cast()), bounds);
    window_info.runtime_style = cef::RuntimeStyle::ALLOY;
    window_info
}

/// A browser made in the background (`create_without_activating_window`): CEF creates its window
/// without activating it, so the window it lives in never comes forward.
pub(super) fn never_activate_on_creation(window_info: &mut cef::WindowInfo) {
    window_info.ex_style |= WS_EX_NOACTIVATE;
}

/// The handle a windowless page names as its parent (CEF's own menus and dialogs).
pub(super) fn parent_window_handle(
    parent_native_view: *mut c_void,
) -> cef::sys::cef_window_handle_t {
    cef::sys::HWND(parent_native_view.cast())
}

pub(super) fn native_view_ptr(handle: cef::sys::cef_window_handle_t) -> *mut c_void {
    handle.0.cast()
}

pub(super) fn prepare_native_view_for_focus(_native_view: *mut c_void) {
    // The macOS focus subclass exists to route AppKit first-responder and
    // command-key dispatch into the exact CEF NSView. Win32 keyboard focus
    // already follows the clicked Chromium child HWND, and select-all runs
    // inside Chromium's own accelerator handling, so no per-view setup is
    // needed here.
}

pub(super) fn set_native_view_frame(
    native_view: *mut c_void,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    _scale_factor: f32,
) {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return;
    }
    /*
    The shared shell passes gpui logical pixels with a top-left origin. Child
    HWND placement is physical pixels (also top-left origin), so scale by the
    window's DPI; the browser HWND inherits its parent window's DPI. The
    GPUI-provided scale factor is intentionally unused: GetDpiForWindow is
    the authoritative per-window value on Windows and gpui derives its own
    scale from the same source.
    */
    ensure_child_composited_by_dwm(hwnd);
    let scale = unsafe { GetDpiForWindow(hwnd) } as f64 / USER_DEFAULT_SCREEN_DPI as f64;
    let scale = if scale > 0.0 { scale } else { 1.0 };
    // GPUI's lengths are in points of the app's zoom.
    let scale = scale * f64::from(crate::app::app_zoom::app_zoom());
    let physical_width = (width * scale).round().max(0.0) as i32;
    let physical_height = (height * scale).round().max(0.0) as i32;
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            (x * scale).round() as i32,
            (y * scale).round() as i32,
            physical_width,
            physical_height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    reshape_corners_for_frame(hwnd, physical_width, physical_height);
}

/// A CEF window's rounded corners: physical radii (top-left, top-right, bottom-right, bottom-left)
/// and the frame size they were last cut for.
#[derive(Clone, Copy, Default, PartialEq)]
struct CornerShape {
    radii: [i32; 4],
    width: i32,
    height: i32,
}

/// Each CEF window's frame size and corner radii, by HWND, from its first frame until it closes.
static CORNER_SHAPES: Mutex<Option<HashMap<usize, CornerShape>>> = Mutex::new(None);

/// CDXC:Workarea 2026-11-15 WHY:
/// A page is a child HWND over the GPUI window, so nothing GPUI paints can round it; with the work area frame on, its square corners would sit over the card's rounded ones. The page's HWND takes a window region cut to the card's inner corners (its child windows are clipped by it), so the card's corner and border show through and clicks there reach the card. The region is recut whenever the page's frame changes size. Written without Windows hardware.
/// SEE-ALSO: app/element/work_area_frame.rs (`clip_native_view_to_work_area_frame`), cef/linux_x11.rs (`set_native_view_corner_radii`), native/macos/GpuiWindowCorners.h (the macOS clip).
pub(super) fn set_native_view_corner_radii(
    native_view: *mut c_void,
    radii: [f32; 4],
    _scale_factor: f32,
) {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return;
    }
    // Physical pixels at the window's own DPI, as `set_native_view_frame` places it.
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / USER_DEFAULT_SCREEN_DPI as f32;
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let scale = scale * crate::app::app_zoom::app_zoom();
    let radii = radii.map(|radius| (radius.max(0.0) * scale).round() as i32);
    let shape = {
        let mut shapes = CORNER_SHAPES
            .lock()
            .expect("CEF corner-shape mutex should not be poisoned");
        let shape = shapes
            .get_or_insert_with(HashMap::new)
            .entry(hwnd as usize)
            .or_default();
        if shape.radii == radii {
            return;
        }
        shape.radii = radii;
        *shape
    };
    if shape.width > 0 && shape.height > 0 {
        apply_corner_shape(hwnd, shape);
    }
}

/// Records a CEF window's new frame size and recuts its region when it has rounded corners.
fn reshape_corners_for_frame(hwnd: HWND, width: i32, height: i32) {
    let shape = {
        let mut shapes = CORNER_SHAPES
            .lock()
            .expect("CEF corner-shape mutex should not be poisoned");
        let shape = shapes
            .get_or_insert_with(HashMap::new)
            .entry(hwnd as usize)
            .or_default();
        if shape.width == width && shape.height == height {
            return;
        }
        shape.width = width;
        shape.height = height;
        *shape
    };
    if shape.radii != [0; 4] {
        apply_corner_shape(hwnd, shape);
    }
}

fn forget_corner_shape(hwnd: HWND) {
    if let Some(shapes) = CORNER_SHAPES
        .lock()
        .expect("CEF corner-shape mutex should not be poisoned")
        .as_mut()
    {
        shapes.remove(&(hwnd as usize));
    }
}

/// Gives the window a region with `shape`'s rounded corners, or removes its region when every
/// corner is square.
fn apply_corner_shape(hwnd: HWND, shape: CornerShape) {
    if shape.radii == [0; 4] {
        unsafe { SetWindowRgn(hwnd, std::ptr::null_mut(), 1) };
        return;
    }
    let CornerShape {
        radii,
        width,
        height,
    } = shape;
    let limit = width.min(height) / 2;
    let [top_left, top_right, bottom_right, bottom_left] =
        radii.map(|radius| radius.clamp(0, limit));
    unsafe {
        let region: HRGN = CreateRectRgn(0, 0, width, height);
        if region.is_null() {
            return;
        }
        // Each rounded corner: cut its square out, then add back the quarter of a circle that
        // fills it.
        let corners = [
            (top_left, 0, 0),
            (top_right, width - top_right, 0),
            (bottom_right, width - bottom_right, height - bottom_right),
            (bottom_left, 0, height - bottom_left),
        ];
        for (radius, left, top) in corners {
            if radius <= 0 {
                continue;
            }
            let square = CreateRectRgn(left, top, left + radius, top + radius);
            let circle_left = if left == 0 { 0 } else { width - 2 * radius };
            let circle_top = if top == 0 { 0 } else { height - 2 * radius };
            let circle = CreateEllipticRgn(
                circle_left,
                circle_top,
                circle_left + 2 * radius + 1,
                circle_top + 2 * radius + 1,
            );
            if !square.is_null() {
                CombineRgn(region, region, square, RGN_DIFF);
                DeleteObject(square);
            }
            if !circle.is_null() {
                let corner = CreateRectRgn(left, top, left + radius, top + radius);
                if !corner.is_null() {
                    // Only the circle's quarter inside this corner's square.
                    CombineRgn(corner, corner, circle, RGN_AND);
                    CombineRgn(region, region, corner, RGN_OR);
                    DeleteObject(corner);
                }
                DeleteObject(circle);
            }
        }
        // The system owns the region once it is set.
        if SetWindowRgn(hwnd, region, 1) == 0 {
            DeleteObject(region);
        }
    }
}

/// CDXC:Theming 2026-09-25 WHY:
/// A main window opened with window glass presents through DirectComposition (`WS_EX_NOREDIRECTIONBITMAP`), which has no redirection surface for ordinary child HWNDs to draw into, so windowed CEF pages would stay black (the 2026-07-25 PlatformSupport note in main.rs). Since Windows 8 a child window may be layered, and a layered child gets a redirection surface of its own that DWM composites above its parent, so each CEF child is made layered and fully opaque when its root window has no redirection surface. Opaque main windows keep plain children.
fn ensure_child_composited_by_dwm(hwnd: HWND) {
    unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        if root.is_null() {
            return;
        }
        let root_style = GetWindowLongPtrW(root, GWL_EXSTYLE) as u32;
        if root_style & WS_EX_NOREDIRECTIONBITMAP == 0 {
            return;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if style & WS_EX_LAYERED != 0 {
            return;
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (style | WS_EX_LAYERED) as isize);
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
    }
}

/// CDXC:CefRuntime 2026-10-26 WHY:
/// The layered surface `ensure_child_composited_by_dwm` gives a CEF host is seeded with whatever is on screen under the window each time it grows, and CEF never paints its host (`CefBrowserWindow` has no class brush and answers WM_ERASEBKGND with 0), so on window glass a new Browser tab showed those stale screen pixels (a stray frame over an empty area) until Chromium's first frame covered it (seen 2026-10-26 on Windows). The host paints itself in the page's own background colour (the colour Chromium starts from, `background_color` in `CefBrowser::new`) after every size change. It paints on WM_SIZE with a DC that ignores child windows because Chromium's widget covers the whole host: WM_ERASEBKGND never reaches the host, and a style-clipped DC would paint nothing. Chromium's own frames stay above this surface. Hosts of an opaque main window draw into the window's own surface and are left alone.
pub(super) fn set_native_view_background_color(native_view: *mut c_void, argb: u32) {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return;
    }
    let colorref = ((argb >> 16) & 0xff) | (argb & 0xff00) | ((argb & 0xff) << 16);
    unsafe {
        let brush = CreateSolidBrush(colorref);
        if brush.is_null() {
            return;
        }
        if SetWindowSubclass(
            hwnd,
            Some(host_background_subclass_proc),
            HOST_BACKGROUND_SUBCLASS_ID,
            brush as usize,
        ) == 0
        {
            DeleteObject(brush);
        }
    }
}

unsafe extern "system" fn host_background_subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    brush: usize,
) -> LRESULT {
    match message {
        WM_SIZE => {
            // CEF resizes its widget to the new client size first.
            let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
            paint_host_background(hwnd, brush as HBRUSH);
            result
        }
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(
                hwnd,
                Some(host_background_subclass_proc),
                HOST_BACKGROUND_SUBCLASS_ID,
            );
            DeleteObject(brush as HBRUSH);
            DefSubclassProc(hwnd, message, wparam, lparam)
        },
        _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
    }
}

fn paint_host_background(hwnd: HWND, brush: HBRUSH) {
    unsafe {
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED == 0 {
            return;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        GetClientRect(hwnd, &mut rect);
        let dc = GetDCEx(hwnd, std::ptr::null_mut(), DCX_CACHE);
        if dc.is_null() {
            return;
        }
        FillRect(dc, &rect, brush);
        ReleaseDC(hwnd, dc);
    }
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

/// Makes the page's host window see-through (`held`) or opaque again, keeping it shown so Chromium
/// keeps drawing into it (CDXC:CefRuntime 2026-12-03 in cef/shell/page_first_paint.rs). The host
/// becomes a layered window if `ensure_child_composited_by_dwm` did not already make it one, and
/// at zero alpha DWM leaves it out, the host's own background fill and Chromium's first frames
/// included.
pub(super) fn set_native_view_paint_held(native_view: *mut c_void, held: bool) -> bool {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return false;
    }
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if style & WS_EX_LAYERED == 0 {
            if !held {
                return true;
            }
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (style | WS_EX_LAYERED) as isize);
        }
        SetLayeredWindowAttributes(hwnd, 0, if held { 0 } else { 255 }, LWA_ALPHA) != 0
    }
}

/// A panel slide only needs the page out of sight for its few frames; it comes back without a fade.
pub(super) fn set_native_view_motion_hidden(
    native_view: *mut c_void,
    hidden: bool,
    _fade_in_seconds: f64,
) {
    set_native_view_visible(native_view, !hidden);
}

pub(super) fn set_native_view_visible(native_view: *mut c_void, visible: bool) {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return;
    }
    // SW_SHOWNA mirrors NSView.hidden = NO: reveal without stealing
    // activation or keyboard focus from GPUI chrome.
    unsafe {
        ShowWindow(hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
    }
    if visible && PUMP_INSTALLED.load(Ordering::SeqCst) {
        // Revealing a page while the pump was sleeping on a dormant placeholder timer should
        // transition immediately to the active/idle cadence.
        schedule_message_pump_work(0);
    }
}

/// Shows a hidden page's window `distance` GPUI logical pixels left of its place, where its parent
/// window clips it, or hides it and puts it back (cef/shell/agent_page_wake.rs). Moved while
/// hidden, both ways, so the page is never seen in its place.
pub(super) fn set_native_view_awake_out_of_sight(
    native_view: *mut c_void,
    awake: bool,
    distance: f64,
) {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return;
    }
    if !awake {
        set_native_view_visible(native_view, false);
    }
    // The scale `set_native_view_frame` places the window with.
    let scale = unsafe { GetDpiForWindow(hwnd) } as f64 / USER_DEFAULT_SCREEN_DPI as f64;
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let distance = (distance * scale * f64::from(crate::app::app_zoom::app_zoom())).round() as i32;
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return;
        }
        let mut origin = POINT {
            x: rect.left,
            y: rect.top,
        };
        ScreenToClient(GetParent(hwnd), &mut origin);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            origin.x + if awake { -distance } else { distance },
            origin.y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    if awake {
        set_native_view_visible(native_view, true);
    }
}

/// Not read on Windows: a Code window switch there waits out its fixed hold.
pub(super) fn native_view_content_identity(_native_view: *mut c_void) -> u64 {
    0
}

/// Moves the page's child window into `parent` (another Ghostex window's HWND), keeping the page
/// running: the side panel's own window (app/side_panel_window/). With `from`, only a page that is
/// in `from`'s window moves.
pub(super) fn reparent_pane_native_view(
    view: *mut c_void,
    parent: *mut c_void,
    from: *mut c_void,
) -> bool {
    let hwnd: HWND = view.cast();
    let parent: HWND = parent.cast();
    if hwnd.is_null() || parent.is_null() {
        return false;
    }
    let current = unsafe { GetParent(hwnd) };
    if current == parent || (!from.is_null() && current != from as HWND) {
        return false;
    }
    unsafe { SetParent(hwnd, parent) };
    true
}

pub(super) fn order_native_view_front(native_view: *mut c_void) {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return;
    }
    // Mirrors the macOS reorder above all current siblings: dropdown CEF
    // panels are reused across opens while other child windows keep being
    // created, so showing one must re-assert its top position.
    unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn window_root_is_foreground_and_active(hwnd: HWND) -> bool {
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.is_null() {
        return false;
    }
    unsafe { GetForegroundWindow() == root && GetActiveWindow() == root }
}

fn foreground_is_other_ghostex_window(hwnd: HWND) -> bool {
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_null() || foreground == root {
        return false;
    }
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(foreground, &mut process_id) };
    process_id == unsafe { GetCurrentProcessId() }
}

pub(super) fn focus_native_view(native_view: *mut c_void) -> bool {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return false;
    }
    // CDXC:FocusRouting 2026-09-14 WHY:
    // A mouse click already focuses Chromium's inner widget on Windows. Moving focus to its browser root and back emits a window blur that immediately dismisses sidebar agent menus.
    // Preserve the focused descendant while recording the app-owned grant.
    if native_view_owns_first_responder(native_view) {
        super::shell::mark_native_view_focused(native_view);
        return true;
    }
    // CDXC:FocusRouting 2026-12-01 (issue #792, PR #937): SetFocus activates an inactive window
    // on Windows; never move focus into a Chromium view while another app or another Ghostex
    // window is foreground.
    let allowed = window_root_is_foreground_and_active(hwnd)
        || (crate::app::window_activation::user_asked_recently()
            && !foreground_is_other_ghostex_window(hwnd));
    if !allowed {
        return false;
    }
    // Record the exact registered browser root only after the focus guard allows it so the shared
    // focus guard never blames a blocked background grant on an app-owned Windows handoff.
    super::shell::mark_native_view_focused(native_view);
    unsafe {
        SetFocus(hwnd);
    }
    true
}

pub(super) fn focus_gpui_root_view(native_view: *mut c_void) {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return;
    }
    /*
    CDXC:FocusRouting 2026-12-16 WHY:
    `SetFocus` on a window that is not active activates it, so this in-window handoff (meant to pull the keys out of a Chromium child) once moved the keyboard across windows: with an app modal open, the chat composer a closing sidebar menu had refocused activated the main window, so Rename Session lost its caret and History (Quick Access) vanished (2026-10-09). It therefore only moves focus inside the window that is already this thread's active window, like macOS's `makeFirstResponder`; while another app or another Ghostex window is active, `GetActiveWindow()` names that window or nothing, and the call does nothing. It no longer also requires `GetForegroundWindow()` to be this window (2026-10-09 to 2026-12-16): whenever the two disagreed while the main window was active, a click on the chat box or a terminal after a Browser or other page had the keys left them in Chromium, so the caret blinked in the chat box but typing went nowhere until a right-click menu re-activated the window.`SetFocus` inside the active window never activates or raises anything, so the foreground check added no protection.
    */
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let active = unsafe { GetActiveWindow() };
    if root.is_null() || active != root {
        crate::support_logs::append(
            crate::support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.terminalFocus.windowsRootFocusSkipped",
            serde_json::json!({
                "root": root as usize,
                "active": active as usize,
                "foreground": unsafe { GetForegroundWindow() } as usize,
                "focus": unsafe { GetFocus() } as usize,
            }),
        );
        return;
    }
    super::shell::clear_active_native_view();
    unsafe {
        SetFocus(hwnd);
    }
}

pub(super) fn native_view_owns_first_responder(native_view: *mut c_void) -> bool {
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return false;
    }
    let focused = unsafe { GetFocus() };
    !focused.is_null() && (focused == hwnd || unsafe { IsChild(hwnd, focused) } != 0)
}

pub(super) fn native_view_has_direct_focus(native_view: *mut c_void) -> bool {
    let hwnd: HWND = native_view.cast();
    !hwnd.is_null() && unsafe { GetFocus() == hwnd }
}

pub(super) fn release_native_view(native_view: *mut c_void) {
    /*
    CDXC:CefRuntime 2026-08-24:
    GhostexGpuiLifeSpanHandler::do_close returns handled, so per
    cef_life_span_handler.h's DoClose docs the app is still required to complete
    the close by proceeding with window-hierarchy tear-down. Without it the
    browser stays partially closed, on_before_close never fires, and every
    closed surface keeps a live renderer subprocess. DestroyWindow on the CEF
    child HWND is that tear-down: WM_DESTROY reaches Chromium's own window
    procedure and lets CEF finish the close, mirroring what macOS does by
    removing the CEF child NSView from its superview and Linux by destroying its
    embed-host X window. `native_view` is the CEF-created child window CEF
    reported through native_view_ptr — the same handle every other per-surface
    function in this file drives — so this destroys the browser's child tree
    (DestroyWindow tears down child windows depth-first) and never the parent
    GPUI window.

    Threading: this runs from `impl Drop for CefBrowser` on the main/UI thread,
    which is the thread that owns this window — the same thread assumption the
    pump window above documents. DestroyWindow must be called from the window's
    creating thread, and that requirement is satisfied here.
    */
    let hwnd: HWND = native_view.cast();
    if hwnd.is_null() {
        return;
    }
    forget_corner_shape(hwnd);
    unsafe {
        // Win32 recycles HWND values. If the parent GPUI window was destroyed
        // first, Win32 already destroyed this child and the handle may now name
        // an unrelated window; destroy only a handle that is still a live
        // window.
        if IsWindow(hwnd) == 0 {
            return;
        }
        DestroyWindow(hwnd);
    }
}

fn pump_hwnd() -> HWND {
    PUMP_HWND.load(Ordering::SeqCst) as HWND
}

fn ensure_pump_window() {
    if !pump_hwnd().is_null() {
        return;
    }

    let class_name: Vec<u16> = PUMP_WINDOW_CLASS_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let window_class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(pump_window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        // Registration fails harmlessly if the class already exists (pump
        // reinstall after invalidate); CreateWindowExW resolves it by name.
        RegisterClassW(&window_class);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        PUMP_HWND.store(hwnd as usize, Ordering::SeqCst);
    }
}

unsafe extern "system" fn pump_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_GHOSTEX_SCHEDULE_PUMP_WORK => {
            let delay_ms = if let Ok(delay_ms) = PUMP_DISPATCH_DELAY_MS.lock() {
                let delay_ms = *delay_ms;
                PUMP_DISPATCH_PENDING.store(false, Ordering::SeqCst);
                delay_ms
            } else {
                PUMP_DISPATCH_PENDING.store(false, Ordering::SeqCst);
                PUMP_PLACEHOLDER_DELAY_MS
            };
            on_schedule_message_pump_work(delay_ms);
            0
        }
        WM_GHOSTEX_PUMP_WORK_DUE if wparam == PUMP_TIMER.get().1 => {
            stop_pump_timer();
            PUMP_TIMER_DUE.set(None);
            if PUMP_INSTALLED.load(Ordering::SeqCst) && PUMP_WORK_PENDING.load(Ordering::SeqCst) {
                PUMP_WORK_PENDING.store(false, Ordering::SeqCst);
                run_scheduled_message_pump_work();
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// CDXC:CefRuntime 2026-12-25 WHY:
/// Clamping `PUMP_PLACEHOLDER_DELAY_MS` to 33 ms kept CEF's external message pump waking the main
/// thread at 30 Hz forever once CEF started, even when all browser pages were idle or hidden.
/// Windows child HWNDs receive OS input and paint messages through the main Win32 message loop,
/// and Chromium calls `on_schedule_message_pump_work(delay_ms)` for all real timers, IPCs, and
/// frames, so the fallback placeholder cap can safely relax to 1 s while pages are visible and
/// 30 s when zero pages are visible (adapted from OpenCode commit 866cfb0858).
fn pump_max_timer_delay_ms() -> i64 {
    if !super::shell::context_initialized() || super::shell::pump_may_have_leftover_work() {
        return PUMP_STARTUP_MAX_TIMER_DELAY_MS;
    }
    let counts = super::shell::pump_page_counts();
    if counts.visible > 0 {
        PUMP_IDLE_MAX_TIMER_DELAY_MS
    } else {
        PUMP_DORMANT_MAX_TIMER_DELAY_MS
    }
}

/// CDXC:CefRuntime 2026-12-12 WHY:
/// Immediate work (`delay_ms <= 0`) used to wait for an 8 ms `SetTimer`, which Windows rounds up to its timer tick (about 15.6 ms) and delivers only once paint and input are done. Windowless pages run their whole frame loop through this pump (each external BeginFrame and each frame Chromium hands back is a browser-process task on this thread), so pages stayed far below a 240Hz display. Immediate work now runs straight from the posted pump message, as GPUI's own foreground tasks do; after `PUMP_IMMEDIATE_BURST` of back-to-back steps one step takes the timer path so paint and input are not starved.
fn on_schedule_message_pump_work(delay_ms: i64) {
    if !PUMP_INSTALLED.load(Ordering::SeqCst) {
        return;
    }

    if delay_ms >= PUMP_PLACEHOLDER_DELAY_MS && PUMP_WORK_PENDING.load(Ordering::SeqCst) {
        return;
    }

    let pending = PUMP_TIMER_DUE.take();
    PUMP_WORK_PENDING.store(false, Ordering::SeqCst);
    stop_pump_timer();

    if delay_ms > 0 {
        PUMP_IMMEDIATE_BURST_START.set(None);
    } else {
        let now = std::time::Instant::now();
        let burst_start = PUMP_IMMEDIATE_BURST_START.get().unwrap_or(now);
        if now.duration_since(burst_start) < PUMP_IMMEDIATE_BURST {
            PUMP_IMMEDIATE_BURST_START.set(Some(burst_start));
            run_scheduled_message_pump_work();
            return;
        }
        PUMP_IMMEDIATE_BURST_START.set(None);
    }

    let clamped_delay_ms = if delay_ms <= 0 {
        PUMP_IMMEDIATE_TIMER_DELAY_MS
    } else {
        delay_ms.min(pump_max_timer_delay_ms())
    };
    // A new delay never moves pending work later (CDXC:CefRuntime 2026-12-25 in linux_x11.rs).
    let now = std::time::Instant::now();
    let asked = now + std::time::Duration::from_millis(clamped_delay_ms as u64);
    let due = pending.map_or(asked, |pending| pending.min(asked));
    PUMP_TIMER_DUE.set(Some(due));
    let wait_ms = due.saturating_duration_since(now).as_millis() as u32;
    PUMP_WORK_PENDING.store(true, Ordering::SeqCst);
    start_pump_timer(wait_ms);
}

/// Posts `WM_GHOSTEX_PUMP_WORK_DUE` to the pump window in `wait_ms`.
///
/// CDXC:CefRuntime 2026-12-28 WHY:
/// This was a `SetTimer`. Windows hands out WM_TIMER only when nothing waits to be painted, and a page that waits for its first frame, or for one of its new size, keeps the window painting. Where one paint takes longer than a refresh (no graphics card, a busy computer) the timer never came, so Chromium never got to draw that frame: with two web pages in view after a start both stayed black and the app kept several cores busy until its window was minimized. A posted message comes before a paint. The pause after each burst stays, and paint and input run in it.
fn start_pump_timer(wait_ms: u32) {
    let number = PUMP_TIMER.get().1.wrapping_add(1);
    let mut timer: HANDLE = std::ptr::null_mut();
    // SAFETY: the callback only posts a message, and the number it carries is no pointer.
    unsafe {
        CreateTimerQueueTimer(
            &mut timer,
            std::ptr::null_mut(),
            Some(pump_timer_fired),
            number as *const c_void,
            wait_ms,
            0,
            WT_EXECUTEINTIMERTHREAD | WT_EXECUTEONLYONCE,
        );
    }
    PUMP_TIMER.set((timer, number));
}

/// Ends the pending timer. A message it has posted already is told apart by its number.
fn stop_pump_timer() {
    let (timer, number) = PUMP_TIMER.get();
    PUMP_TIMER.set((std::ptr::null_mut(), number.wrapping_add(1)));
    if !timer.is_null() {
        // SAFETY: `timer` is from CreateTimerQueueTimer and is given back once.
        unsafe {
            DeleteTimerQueueTimer(std::ptr::null_mut(), timer, std::ptr::null_mut());
        }
    }
}

/// Runs on a timer thread.
unsafe extern "system" fn pump_timer_fired(number: *mut c_void, _: bool) {
    let hwnd = pump_hwnd();
    if !hwnd.is_null() {
        // SAFETY: PostMessageW may be called from any thread.
        unsafe {
            PostMessageW(
                hwnd,
                WM_GHOSTEX_PUMP_WORK_DUE,
                number as WPARAM,
                0 as LPARAM,
            );
        }
    }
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
    super::shell::run_pump_step();
    PUMP_WORK_ACTIVE.store(false, Ordering::SeqCst);

    PUMP_REENTRANCY_DETECTED.load(Ordering::SeqCst)
}
