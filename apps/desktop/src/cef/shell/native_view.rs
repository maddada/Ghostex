// C4 light split: native focus/pointer delegate functions and
// edit-command/zoom dispatch -- the exact surface `cef/macos.rs`,
// `cef/windows.rs`, and `cef/linux_x11.rs` call into via `super::shell::*`.
// Pure move out of `cef/shell.rs`. See
// docs/2026-08-22/repo-restructure/SPLITS.md C4.
use super::*;

#[cfg(target_os = "linux")]
thread_local! {
    static POINTER_FOCUS_HANDLERS: RefCell<HashMap<usize, StdRc<dyn Fn()>>> = RefCell::new(HashMap::new());
}

#[cfg(target_os = "linux")]
pub(crate) fn receive_native_pointer_focus(native_view: *mut c_void) {
    let browser = CEF_BROWSERS_BY_NATIVE_VIEW
        .with(|browsers| browsers.borrow().get(&(native_view as usize)).cloned());
    let Some(browser) = browser else {
        return;
    };
    set_active_cef_native_view(native_view as usize);
    if let Some(host) = browser.host() {
        host.set_focus(1);
    }
    let handler = POINTER_FOCUS_HANDLERS
        .with(|handlers| handlers.borrow().get(&(native_view as usize)).cloned());
    if let Some(handler) = handler {
        handler();
    }
}

/// Delivers a wheel scroll to the browser shown in `native_view` at view coordinates `x`, `y`
/// (the X11 adapter's lost-scroll delivery, CDXC:PlatformSupport 2026-10-27 in
/// cef/linux_x11_lost_scroll.rs).
#[cfg(target_os = "linux")]
pub(crate) fn send_native_view_mouse_wheel(
    native_view: *mut c_void,
    x: i32,
    y: i32,
    modifiers: u32,
    delta_x: i32,
    delta_y: i32,
) {
    let browser = CEF_BROWSERS_BY_NATIVE_VIEW
        .with(|browsers| browsers.borrow().get(&(native_view as usize)).cloned());
    if let Some(host) = browser.and_then(|browser| browser.host()) {
        host.send_mouse_wheel_event(Some(&cef::MouseEvent { x, y, modifiers }), delta_x, delta_y);
    }
}

#[cfg(target_os = "linux")]
thread_local! {
    static NATIVE_PARENT_BY_GPUI_WINDOW: RefCell<HashMap<gpui::WindowId, usize>> = RefCell::new(HashMap::new());
}

/// Records the X11 window that CEF children of `window_id` are parented on, so
/// `detach_native_views_of_closing_window` can find them once GPUI no longer can.
#[cfg(target_os = "linux")]
pub(crate) fn note_gpui_window_native_parent(window_id: gpui::WindowId, native_view: *mut c_void) {
    NATIVE_PARENT_BY_GPUI_WINDOW.with(|parents| {
        parents.borrow_mut().insert(window_id, native_view as usize);
    });
}

/// The GPUI window whose X11 window is `native_parent` (the parent CEF children were placed on).
#[cfg(target_os = "linux")]
pub(crate) fn gpui_window_of_native_parent(native_parent: usize) -> Option<gpui::WindowId> {
    NATIVE_PARENT_BY_GPUI_WINDOW.with(|parents| {
        parents
            .borrow()
            .iter()
            .find_map(|(window, parent)| (*parent == native_parent).then_some(*window))
    })
}

/// CDXC:CefRuntime 2026-09-30 WHY:
/// GPUI destroys a removed window's X11 window (and with it every embed host and Chromium child inside it) before it releases the window's entities, so `CefBrowser::drop` detaches the embed host too late: opening Settings on Linux dropped the React modal window while Chromium's GPU process was still creating that page's surface, and ANGLE's WindowSurfaceGLX crashed on the vanished window. GPUI's `on_window_closed` observers run while the X11 window still exists, so the embed hosts leave it there and the browser then closes through the same path as a browser dropped from a live window.
#[cfg(target_os = "linux")]
pub(crate) fn detach_native_views_of_closing_window(window_id: gpui::WindowId) {
    let parent =
        NATIVE_PARENT_BY_GPUI_WINDOW.with(|parents| parents.borrow_mut().remove(&window_id));
    if let Some(parent) = parent {
        platform::detach_native_views_from_parent(parent as *mut c_void);
    }
}

/// CDXC:CefRuntime 2026-11-19 WHY:
/// Quitting skips the `on_window_closed` detach above: GPUI's `App::shutdown` drops every remaining window (destroying its X11 window and every embed host and Chromium child inside it) without calling the window-closed observers, and the browsers close only afterwards. On 2026-11-19 a Linux quit that way left Chromium's GPU process recreating a page's output surface on a vanished window; ANGLE's WindowSurfaceGLX read the null visual of the failed XGetWindowAttributes and the GPU helper crashed (SIGSEGV, a desktop crash notice) as the app was closing. Quit observers run before GPUI drops the windows, so every embed host leaves its GPUI window there, as it does when one window closes.
#[cfg(target_os = "linux")]
pub(crate) fn register_linux_quit_detach(cx: &gpui::App) {
    cx.on_app_quit(|_| {
        let parents: Vec<usize> = NATIVE_PARENT_BY_GPUI_WINDOW.with(|parents| {
            parents
                .borrow_mut()
                .drain()
                .map(|(_, parent)| parent)
                .collect()
        });
        for parent in parents {
            platform::detach_native_views_from_parent(parent as *mut c_void);
        }
        async {}
    })
    .detach();
}

thread_local! {
    /// What each page does when Chromium tells it the page took focus (`on_got_focus`) or a left
    /// press or a scroll lands in it, by native view. Only Windows calls these (`receive_native_page_focus`,
    /// `receive_native_page_press`).
    static PAGE_FOCUS_HANDLERS: RefCell<HashMap<usize, StdRc<dyn Fn()>>> = RefCell::new(HashMap::new());
}

/// Chromium says the page in `native_view` took focus. On Windows a click in a page reaches only
/// Chromium's own child window, and its taking focus is the one sign of it the app gets
/// (popup_dismissal::PagePointerPress); Linux reports the click itself
/// (cef/linux_x11_pointer_focus.rs) and macOS sees it through its AppKit observer, so only Windows
/// acts on it.
pub(crate) fn receive_native_page_focus(native_view: *mut c_void) {
    if !cfg!(target_os = "windows")
        || native_view.is_null()
        || cef_native_view_is_hidden(native_view)
    {
        return;
    }
    let handler = PAGE_FOCUS_HANDLERS
        .with(|handlers| handlers.borrow().get(&(native_view as usize)).cloned());
    if let Some(handler) = handler {
        handler();
    }
}

/// A left press or a scroll landed in the page whose host is `native_view` (Windows, from the
/// thread's mouse hook in cef/windows.rs), which the page's focus handler reports like the page taking focus. Returns whether `native_view` is a page's host. Runs inside the hook, so the
/// handlers only schedule their work.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn receive_native_page_press(native_view: *mut c_void) -> bool {
    if native_view.is_null() {
        return false;
    }
    let Some(handler) = PAGE_FOCUS_HANDLERS.with(|handlers| {
        let handlers = handlers.try_borrow().ok()?;
        handlers.get(&(native_view as usize)).cloned()
    }) else {
        return false;
    };
    if !cef_native_view_is_hidden(native_view) {
        handler();
    }
    true
}

pub(crate) fn remove_page_focus_handler(native_view: *mut c_void) {
    PAGE_FOCUS_HANDLERS.with(|handlers| handlers.borrow_mut().remove(&(native_view as usize)));
}

thread_local! {
    /// What a page does on a press in it, by native view. Only macOS calls these
    /// (`receive_native_page_pointer_down`), and only pages that ask for it register one.
    static PAGE_POINTER_DOWN_HANDLERS: RefCell<HashMap<usize, StdRc<dyn Fn()>>> =
        RefCell::new(HashMap::new());
}

/// AppKit's mouse-down reached the page in `native_view` (GpuiCefAppKitHooks.m). Runs inside the
/// AppKit event, so a handler must not touch GPUI state there and then.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn receive_native_page_pointer_down(native_view: *mut c_void) {
    if native_view.is_null() {
        return;
    }
    // A person's press on this page, which a file chooser the page opens next may answer
    // (hidden_page_dialogs.rs).
    note_real_user_press(native_view);
    let handler = PAGE_POINTER_DOWN_HANDLERS
        .with(|handlers| handlers.borrow().get(&(native_view as usize)).cloned());
    if let Some(handler) = handler {
        handler();
    }
}

pub(crate) fn remove_page_pointer_down_handler(native_view: *mut c_void) {
    PAGE_POINTER_DOWN_HANDLERS
        .with(|handlers| handlers.borrow_mut().remove(&(native_view as usize)));
}

impl CefBrowser {
    /// Runs `handler` on every real press in this page (macOS only; Linux reports presses through
    /// `on_native_pointer_focus` and popup_dismissal::PagePointerPress).
    pub(crate) fn on_native_page_pointer_down(&self, handler: StdRc<dyn Fn()>) {
        if let Some(native_view) = self.native_view() {
            PAGE_POINTER_DOWN_HANDLERS
                .with(|handlers| handlers.borrow_mut().insert(native_view as usize, handler));
        }
    }

    pub(crate) fn on_native_page_focus(&self, handler: StdRc<dyn Fn()>) {
        if let Some(native_view) = self.native_view() {
            PAGE_FOCUS_HANDLERS
                .with(|handlers| handlers.borrow_mut().insert(native_view as usize, handler));
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn remove_pointer_focus_handler(native_view: *mut c_void) {
    POINTER_FOCUS_HANDLERS.with(|handlers| handlers.borrow_mut().remove(&(native_view as usize)));
}

#[cfg(target_os = "linux")]
impl CefBrowser {
    pub(crate) fn on_native_pointer_focus(&self, handler: StdRc<dyn Fn()>) {
        if let Some(native_view) = self.native_view() {
            POINTER_FOCUS_HANDLERS
                .with(|handlers| handlers.borrow_mut().insert(native_view as usize, handler));
        }
    }
}

impl CefBrowser {
    /// True while the page has the keyboard: its native view or a child of it is focused, or, for
    /// a windowless page, its element has GPUI's focus.
    pub(crate) fn owns_native_focus(&self) -> bool {
        if self.is_windowless() {
            return windowless_page_has_focus(self.identifier());
        }
        let browser = self.browser.borrow();
        browser.host().is_some_and(|host| {
            platform::native_view_owns_first_responder(platform::native_view_ptr(
                host.window_handle(),
            ))
        })
    }
}

pub(crate) fn active_cef_native_view() -> Option<usize> {
    match ACTIVE_CEF_NATIVE_VIEW.load(Ordering::Acquire) {
        0 => None,
        native_view => Some(native_view),
    }
}

pub(crate) fn set_active_cef_native_view(native_view: usize) {
    ACTIVE_CEF_NATIVE_VIEW.store(native_view, Ordering::Release);
}

pub(crate) fn set_cef_native_view_hidden(native_view: *mut c_void, hidden: bool) {
    if native_view.is_null() {
        return;
    }
    HIDDEN_CEF_NATIVE_VIEWS.with(|views| {
        if hidden {
            views.borrow_mut().insert(native_view as usize);
        } else {
            views.borrow_mut().remove(&(native_view as usize));
        }
    });
}

pub(crate) fn cef_native_view_is_hidden(native_view: *mut c_void) -> bool {
    if native_view.is_null() {
        return false;
    }
    HIDDEN_CEF_NATIVE_VIEWS.with(|views| views.borrow().contains(&(native_view as usize)))
}

pub fn prepare_application() {
    platform::prepare_application();
}

#[cfg(target_os = "macos")]
pub fn refresh_application_menu_hooks() {
    platform::install_application_hooks();
}

#[allow(dead_code)] // no caller: call sites use platform::focus_native_view directly; kept to mirror cef/unsupported.rs
pub fn focus_native_view(native_view: *mut c_void) -> bool {
    platform::focus_native_view(native_view)
}

pub fn focus_gpui_root_view(native_view: *mut c_void) {
    platform::focus_gpui_root_view(native_view);
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn gpui_root_view_has_native_focus(native_view: *mut c_void) -> bool {
    platform::native_view_has_direct_focus(native_view)
}

#[cfg(target_os = "macos")]
pub fn install_first_responder_observer(native_view: *mut c_void) {
    platform::install_first_responder_observer(native_view);
}

/*
CDXC:Sidebar 2026-08-20:
`data-native-pointer-inside` is only cheap because the AppKit observer keeps a
cache of what the page was last told and skips redundant writes on the
mouse-moved path. Window activation changes have to move through that same
cache instead of writing the page directly, or the cache and the page disagree
and the next real crossing is dropped as redundant.
*/
#[cfg(target_os = "macos")]
pub fn report_sidebar_pointer_outside() {
    platform::report_sidebar_pointer_outside();
}

#[cfg(target_os = "macos")]
pub fn refresh_sidebar_pointer_inside() {
    platform::refresh_sidebar_pointer_inside();
}

#[cfg(target_os = "macos")]
pub fn native_view_contains_responder(
    root_native_view: *mut c_void,
    responder: *mut c_void,
) -> bool {
    platform::native_view_contains_responder(root_native_view, responder)
}
/*
CDXC:Hotkeys 2026-07-09:
Cut/Copy/Paste join Select All as bridged edit commands because GPUI's
window-level key dispatch consumes Cmd-chords before AppKit can deliver
them to CEF child views, so settings, modal-host, sidebar, and browser
pages never receive the standard clipboard shortcuts. The raw values are
the ABI contract with the AppKit shim (GpuiCefAppKitHooks.m); both sides
must stay in sync.
*/
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CefEditCommand {
    Cut,
    Copy,
    Paste,
}

impl CefEditCommand {
    pub(crate) fn from_raw(raw: c_int) -> Option<Self> {
        match raw {
            1 => Some(Self::Cut),
            2 => Some(Self::Copy),
            3 => Some(Self::Paste),
            _ => None,
        }
    }
}

/*
CDXC:Hotkeys 2026-07-14:
The AppKit CEF responder subclass forwards only the standard page-zoom
commands for Browser, main project-workarea, and Session Chat native views.
The raw values are the narrow ABI contract with GpuiCefAppKitHooks.m. Sidebar,
modal and titlebar CEF views are deliberately absent from the
keyboard zoom registry even though they share the browser registry used by
editing.
*/
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CefZoomCommand {
    In,
    Out,
    Reset,
}

impl CefZoomCommand {
    pub(crate) fn from_raw(raw: c_int) -> Option<Self> {
        match raw {
            1 => Some(Self::In),
            2 => Some(Self::Out),
            3 => Some(Self::Reset),
            _ => None,
        }
    }
}

pub(crate) fn edit_command_in_browser(browser: &cef::Browser, command: CefEditCommand) -> bool {
    let Some(frame) = browser.focused_frame().or_else(|| browser.main_frame()) else {
        return false;
    };
    match command {
        CefEditCommand::Cut => frame.cut(),
        CefEditCommand::Copy => frame.copy(),
        CefEditCommand::Paste => frame.paste(),
    }
    true
}

/*
CDXC:CefRuntime 2026-07-04:
The select-all/active-view helpers stay in shared code because the registry
they consult is shared, but the entry points that reach them are per-OS:
macOS exports them to the AppKit responder-chain shim (cef/macos.rs), while
Windows/Chromium routes Ctrl+A to the focused browser HWND natively and
needs no external dispatch hook.
*/
pub(crate) fn select_all_for_native_view(native_view: *mut c_void) -> c_int {
    if native_view.is_null() {
        return 0;
    }

    let browser = CEF_BROWSERS_BY_NATIVE_VIEW
        .with(|browsers| browsers.borrow().get(&(native_view as usize)).cloned());
    let Some(browser) = browser else {
        return 0;
    };

    set_active_cef_native_view(native_view as usize);

    /*
    CDXC:Hotkeys 2026-08-18:
    Taking native focus here is only for the case where GPUI chrome still owns
    the first responder while the page holds the caret. When Chromium already
    owns the keyboard, re-running the focus handoff walks the responder out of
    the render widget and back, and Blink reports that round trip to the page
    as a blur/focus pair — which commits and closes any field that saves on
    blur, such as the sidebar group rename. Select All must never disturb the
    focus that already exists.
    */
    if let Some(host) = browser.host() {
        let host_view = host_view_key(&host);
        if is_windowless_view_key(host_view) {
            host.set_focus(1);
        } else if !platform::native_view_owns_first_responder(host_view)
            && platform::focus_native_view(host_view)
        {
            host.set_focus(1);
        }
    }

    if select_all_in_browser(&browser) {
        1
    } else {
        0
    }
}

pub(crate) fn select_all_for_active_native_view() -> c_int {
    let native_view = active_cef_native_view();
    let Some(native_view) = native_view else {
        return 0;
    };
    select_all_for_native_view(native_view as *mut c_void)
}

/*
CDXC:Hotkeys 2026-07-09:
Unlike Select All, clipboard commands are destructive to shared clipboard
state, so the AppKit shim resolves the target by walking the key window's
actual first responder instead of the last-active CEF view registry; a
stale active view (e.g. after clicking into a native Ghostty terminal)
must never receive a mirrored Cmd+C/X/V.
*/
pub(crate) fn edit_command_for_native_view(
    native_view: *mut c_void,
    command: CefEditCommand,
    from_key_event: bool,
) -> c_int {
    if native_view.is_null() {
        crate::support_logs::append(
            crate::support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.cef.editCommandNativeViewRoute",
            serde_json::json!({
                "command": format!("{command:?}"),
                "matchedBrowser": false,
                "nativeViewWasNull": true,
            }),
        );
        return 0;
    }

    let browser = CEF_BROWSERS_BY_NATIVE_VIEW
        .with(|browsers| browsers.borrow().get(&(native_view as usize)).cloned());
    let Some(browser) = browser else {
        return 0;
    };

    /*
    CDXC:Hotkeys 2026-12-21 WHY:
    GitHub #2005: Cmd+V in the Code view's terminal pasted twice. Ghostex takes Cmd+X/C/V out of the Edit menu while the Code view has the keyboard, so the key reaches the page, and VS Code's terminal pastes on that key itself (it may read the clipboard; see trusted_clipboard_origin). The AppKit mirror then pasted again with Frame::paste. For this page a key press is not run here (0 also lets AppKit hand the key down to the page); when the page does not take the key (the editor has no Cmd+V binding in a browser), the surface keyboard handler's on_key_event runs the command once instead (lifecycle.rs). Edit menu clicks still run it here.
    */
    if from_key_event
        && PAGE_CLIPBOARD_KEY_CEF_NATIVE_VIEWS
            .with(|views| views.borrow().contains(&(native_view as usize)))
    {
        return 0;
    }

    set_active_cef_native_view(native_view as usize);

    if let Some(host) = browser.host() {
        host.set_focus(1);
    }

    let handled = edit_command_in_browser(&browser, command);
    crate::support_logs::append(
        crate::support_logs::GpuiSupportLog::TerminalFocus,
        "gpui.cef.editCommandNativeViewRoute",
        serde_json::json!({
            "command": format!("{command:?}"),
            "matchedBrowser": true,
            "browserId": browser.identifier(),
            "isPopup": browser.is_popup() != 0,
            "handled": handled,
        }),
    );
    if handled { 1 } else { 0 }
}

pub(crate) fn zoom_command_for_native_view(
    native_view: *mut c_void,
    command: CefZoomCommand,
) -> c_int {
    if native_view.is_null()
        || !KEYBOARD_ZOOM_CEF_NATIVE_VIEWS
            .with(|views| views.borrow().contains(&(native_view as usize)))
    {
        return 0;
    }

    let browser = CEF_BROWSERS_BY_NATIVE_VIEW
        .with(|browsers| browsers.borrow().get(&(native_view as usize)).cloned());
    let Some(browser) = browser else {
        return 0;
    };
    let Some(host) = browser.host() else {
        return 0;
    };

    set_active_cef_native_view(native_view as usize);
    host.set_focus(1);
    match command {
        CefZoomCommand::In => host.zoom(ZoomCommand::IN),
        CefZoomCommand::Out => host.zoom(ZoomCommand::OUT),
        CefZoomCommand::Reset => host.zoom(ZoomCommand::RESET),
    }
    1
}

pub(crate) fn mark_native_view_focused(native_view: *mut c_void) -> c_int {
    if native_view.is_null() {
        return 0;
    }

    let is_cef_view = CEF_BROWSERS_BY_NATIVE_VIEW
        .with(|browsers| browsers.borrow().contains_key(&(native_view as usize)));
    if !is_cef_view {
        return 0;
    }

    set_active_cef_native_view(native_view as usize);
    1
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn log_native_mouse_down(
    native_view: *mut c_void,
    event_window_x: f64,
    event_window_y: f64,
    frame_window_x: f64,
    frame_window_y: f64,
    frame_width: f64,
    frame_height: f64,
    parent_bounds_width: f64,
    parent_bounds_height: f64,
    hidden: bool,
    responder_class: String,
) {
    let browser = CEF_BROWSERS_BY_NATIVE_VIEW
        .with(|browsers| browsers.borrow().get(&(native_view as usize)).cloned());
    let event_inside_native_frame = event_window_x >= frame_window_x
        && event_window_y >= frame_window_y
        && event_window_x < frame_window_x + frame_width
        && event_window_y < frame_window_y + frame_height;
    crate::support_logs::append(
        crate::support_logs::GpuiSupportLog::TerminalFocus,
        "gpui.cef.nativeMouseDown",
        serde_json::json!({
            "browserId": browser.as_ref().map(cef::Browser::identifier),
            "isPopup": browser.as_ref().is_some_and(|browser| browser.is_popup() != 0),
            "eventWindow": [event_window_x, event_window_y],
            "nativeFrameWindow": [frame_window_x, frame_window_y, frame_width, frame_height],
            "parentBounds": [parent_bounds_width, parent_bounds_height],
            "eventInsideNativeFrame": event_inside_native_frame,
            "hidden": hidden,
            "responderClass": responder_class,
        }),
    );
}

pub(crate) fn clear_active_native_view_registry() {
    clear_active_native_view();
}

/// Moves every page whose native view sits in the Ghostex window `from` (its native parent) into
/// `to`, still running: the side panel's own window hands its pages back to the main window before
/// it closes (app/side_panel_window/), because closing a window takes its child views with it on
/// Windows. The next frame of `to` places and shows the pages it draws.
pub(crate) fn move_native_views_between_windows(from: *mut c_void, to: *mut c_void) {
    if from.is_null() || to.is_null() || from == to {
        return;
    }
    let views: Vec<usize> =
        CEF_BROWSERS_BY_NATIVE_VIEW.with(|browsers| browsers.borrow().keys().copied().collect());
    for view in views {
        if !is_windowless_view_key(view as *mut c_void) {
            platform::reparent_pane_native_view(view as *mut c_void, to, from);
        }
    }
}
