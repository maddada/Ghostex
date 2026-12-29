//! The regions of the window's top band that move the window when dragged.

use std::rc::Rc;
use std::sync::Mutex;

use gpui::InteractiveElement;
use gpui::MouseButton;
use gpui::WindowControlArea;

/// Where a left press landed on a drag region that has not moved the window yet. One slot serves
/// every region: there is one pointer.
static WINDOW_DRAG_PRESS: Mutex<Option<gpui::Point<gpui::Pixels>>> = Mutex::new(None);

/// How far the pointer travels before a press becomes a window move, so a click that wobbles on a
/// control inside a region stays a click.
const WINDOW_DRAG_THRESHOLD: f32 = 3.0;

fn set_window_drag_press(press: Option<gpui::Point<gpui::Pixels>>) {
    if let Ok(mut slot) = WINDOW_DRAG_PRESS.lock() {
        *slot = press;
    }
}

#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn window_drag_is_app_owned(_window: &gpui::Window) -> bool {
    true
}

/// CDXC:PlatformSupport 2026-11-14 WHY:
/// On Omarchy the page window a `ghostex show` card opens could not be dragged by its top band. Hyprland's XWayland does not advertise `_GTK_FRAME_EXTENTS`, so GPUI reports every window as server-decorated, yet Hyprland never draws a title bar for one: with the drag left to the window manager there was nothing to drag. On Hyprland the app's drag regions always move the window (gpui_linux moves it itself there, since Hyprland also drops `_NET_WM_MOVERESIZE`).
#[cfg(all(target_os = "linux", not(ghostex_web)))]
fn window_drag_is_app_owned(window: &gpui::Window) -> bool {
    crate::app::helpers::linux_app_draws_window_caption(window)
}

// The browser build (apps/gpui-web) compiles this file too; a page has no window to drag.
#[cfg(any(all(target_os = "windows", not(ghostex_web)), ghostex_web))]
fn window_drag_is_app_owned(_window: &gpui::Window) -> bool {
    false
}

/// Whether the second press of a double click landed on a drag region itself rather than on a
/// control inside it, so the release that completes it zooms the window.
static WINDOW_DRAG_DOUBLE_PRESS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/*
CDXC:Titlebar 2026-08-23:
GPUI paints the whole top band itself, so AppKit's own titlebar view never sees a double click there
and the standard macOS zoom gesture silently did nothing. Forward it to the platform window, which
honours the user's NSGlobalDomain AppleActionOnDoubleClick preference (Maximize/Fill/Minimize/
Do Nothing). Linux compositors leave the same gesture to the client, so zoom directly there;
Windows already resolves it from the WindowControlArea::Drag hit test in the platform layer.
*/
#[cfg(all(target_os = "macos", not(ghostex_web)))]
fn window_drag_double_click_action(window: &mut gpui::Window) {
    window.titlebar_double_click();
}

#[cfg(all(target_os = "linux", not(ghostex_web)))]
fn window_drag_double_click_action(window: &mut gpui::Window) {
    window.zoom_window();
    // The maximize button's icon follows; Hyprland's maximize can leave the size unchanged.
    window.refresh();
}

#[cfg(any(all(target_os = "windows", not(ghostex_web)), ghostex_web))]
fn window_drag_double_click_action(_window: &mut gpui::Window) {}

/// CDXC:Titlebar 2026-09-21 WHY:
/// The view tab strip sits in the window's top band, and on macOS AppKit moved the window from any
/// drag that started in that band, so dragging a tab to reorder it dragged the window instead.
/// Reporting only the tabs' rectangle to AppKit as app-owned was tried and did not stop it, so the
/// main window owns its titlebar drag outright (`app_owns_titlebar_drag` in main.rs) and the band's
/// empty regions hand the move to the platform themselves, the way the header already had to on
/// X11, which never reads GPUI's `WindowControlArea` hit boxes. The move starts once the
/// pointer has travelled a few pixels so clicks and the double-click zoom keep working. Controls inside a region
/// stop their own presses from reaching it, which is what keeps a tab drag a tab drag. Windows
/// resolves the same regions from the `Drag` hit test in the platform layer.
/// CDXC:Titlebar 2026-09-23 DECISION:
/// User: double-clicking the view tab strip, or an empty spot at the top of the sidebar, maximizes
/// the window the way double-clicking the header beside them does. So the double-click zoom
/// belongs to every drag region, not to the header alone. It needs both halves of the second click
/// on the region: the tabs stop only their presses and the sidebar's buttons only their clicks, and
/// double-clicking either must stay theirs.
pub(crate) fn window_drag_region<E: InteractiveElement>(element: E) -> E {
    drag_region(element, false, DoubleClick::Zooms)
}

/// What a double click on a drag region does.
#[derive(Clone)]
enum DoubleClick {
    Zooms,
    Nothing,
    /// The window's own way to change its size (the Live page window's).
    Runs(DoubleClickAction),
}

pub(crate) type DoubleClickAction = Rc<dyn Fn(&mut gpui::Window, &mut gpui::App)>;

/// A drag region for a child window that moves on its own (the page window, a dock row's
/// question): on macOS the window comes off its parent for the drag (CDXC:AppModal 2026-11-25 in
/// GpuiGhostexCapture.m). Every other region keeps `window_drag_region`, and with it the drag it
/// always had.
pub(crate) fn child_window_drag_region<E: InteractiveElement>(element: E) -> E {
    drag_region(element, true, DoubleClick::Zooms)
}

/// `child_window_drag_region` for a window that is moved but never zoomed (Settings, which keeps
/// its size): a double click on it does nothing. The web build draws no Settings window.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn child_window_move_region<E: InteractiveElement>(element: E) -> E {
    drag_region(element, true, DoubleClick::Nothing)
}

/// `child_window_drag_region` for a window with its own answer to a double click, on every
/// platform and whatever the system's own title bars do on one. The web build has no such window.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn child_window_drag_region_with_double_click<E: InteractiveElement>(
    element: E,
    action: DoubleClickAction,
) -> E {
    drag_region(element, true, DoubleClick::Runs(action))
}

/// Where the window was at the last single press on a drag region.
///
/// CDXC:Titlebar 2026-12-27 WHY:
/// GPUI counts clicks on Windows and Linux by where they land in the window. A window dragged by its band stays under the pointer, so a press right after a drag landed on the same spot in it and counted as a double click. Only a window that did not move between the two presses was double-clicked.
static WINDOW_AT_FIRST_PRESS: Mutex<Option<gpui::Point<gpui::Pixels>>> = Mutex::new(None);

fn window_stayed_since_first_press(click_count: usize, window: &gpui::Window) -> bool {
    let now = window.bounds().origin;
    let Ok(mut first) = WINDOW_AT_FIRST_PRESS.lock() else {
        return false;
    };
    if click_count == 1 {
        *first = Some(now);
    }
    *first == Some(now)
}

fn drag_region<E: InteractiveElement>(
    element: E,
    child_window: bool,
    double_click: DoubleClick,
) -> E {
    #[cfg(not(all(target_os = "macos", not(ghostex_web))))]
    let _ = child_window;
    let on_release = double_click.clone();
    element
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let stayed = window_stayed_since_first_press(event.click_count, window);
            // Windows answers the second press itself, on the press, unless it is taken here; its
            // release never carries the click count.
            #[cfg(all(target_os = "windows", not(ghostex_web)))]
            if let DoubleClick::Runs(action) = &double_click
                && event.click_count == 2
            {
                cx.stop_propagation();
                if stayed {
                    action(window, cx);
                }
                return;
            }
            let _ = &cx;
            let app_owned = window_drag_is_app_owned(window);
            log_window_drag(
                "press",
                event.position,
                serde_json::json!({ "appOwned": app_owned }),
            );
            set_window_drag_press(app_owned.then_some(event.position));
            WINDOW_DRAG_DOUBLE_PRESS.store(
                event.click_count == 2
                    && match &double_click {
                        DoubleClick::Zooms => true,
                        DoubleClick::Nothing => false,
                        DoubleClick::Runs(_) => stayed,
                    },
                std::sync::atomic::Ordering::Relaxed,
            );
            WINDOW_DRAG_MOVE_LOGGED.store(false, std::sync::atomic::Ordering::Relaxed);
        })
        .on_mouse_up(MouseButton::Left, move |event, window, cx| {
            set_window_drag_press(None);
            if WINDOW_DRAG_DOUBLE_PRESS.swap(false, std::sync::atomic::Ordering::Relaxed)
                && event.click_count == 2
            {
                match &on_release {
                    DoubleClick::Runs(action) => action(window, cx),
                    _ => window_drag_double_click_action(window),
                }
            }
        })
        .on_mouse_move(move |event, window, _| {
            let Some(press) = WINDOW_DRAG_PRESS.lock().ok().and_then(|slot| *slot) else {
                return;
            };
            if !WINDOW_DRAG_MOVE_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log_window_drag(
                    "firstMove",
                    event.position,
                    serde_json::json!({ "leftHeld": event.pressed_button == Some(MouseButton::Left) }),
                );
            }
            // A release that some control swallowed leaves the press behind; without the button
            // still held there is no drag to hand over.
            if event.pressed_button != Some(MouseButton::Left) {
                log_window_drag(
                    "pressDroppedNoButton",
                    event.position,
                    serde_json::json!({}),
                );
                set_window_drag_press(None);
                WINDOW_DRAG_DOUBLE_PRESS.store(false, std::sync::atomic::Ordering::Relaxed);
                return;
            }
            if (event.position - press).magnitude() > f64::from(WINDOW_DRAG_THRESHOLD) {
                log_window_drag("startWindowMove", event.position, serde_json::json!({}));
                set_window_drag_press(None);
                WINDOW_DRAG_DOUBLE_PRESS.store(false, std::sync::atomic::Ordering::Relaxed);
                // A child window glides only off its parent (CDXC:AppModal 2026-11-25 in
                // GpuiGhostexCapture.m); the main window and popped-out sessions have none.
                #[cfg(all(target_os = "macos", not(ghostex_web)))]
                if let Some(native) = child_window
                    .then(|| crate::app::helpers::cef_parent_native_view(window).ok())
                    .flatten()
                {
                    crate::app::ghostex_capture::platform::detach_from_parent_while_dragged(
                        native as usize,
                    );
                }
                window.start_window_move();
            }
        })
}

/// Diagnostics only: whether this press's first move has been logged.
static WINDOW_DRAG_MOVE_LOGGED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// A line in the Terminal focus diagnostic log (scenario `native.terminal.focus`) for the window
/// move a drag region hands to the platform; written only while that scenario is on.
pub(crate) fn log_window_drag(
    event: &str,
    position: gpui::Point<gpui::Pixels>,
    mut details: serde_json::Value,
) {
    if let Some(object) = details.as_object_mut() {
        object.insert("x".into(), serde_json::json!(position.x.as_f32().round()));
        object.insert("y".into(), serde_json::json!(position.y.as_f32().round()));
    }
    crate::support_logs::append(
        crate::support_logs::GpuiSupportLog::TerminalFocus,
        &format!("gpui.windowDrag.{event}"),
        details,
    );
}
