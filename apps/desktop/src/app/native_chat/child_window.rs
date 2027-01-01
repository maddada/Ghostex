//! Moving the chat's open child windows after the pane they cover or anchor to moved.

use super::state::{NativeChatEvent, NativeChatView};
use crate::app::native_sidebar::status::OptimisticSidebarPings;
use gpui::{Bounds, Context, Pixels};
use std::time::Duration;

/// How long a chat that is shown again waits for what it missed, so its first picture has it. With
/// nothing missed there is no wait to speak of.
const SHOWN_AGAIN_WAIT: Duration = Duration::from_millis(16);

/// The chat's card when one of its windows (a menu, a preview, a dialog) did not open.
///
/// CDXC:SessionChat 2026-11-14 WHY: A window that failed to open showed the platform's own words as the card's title ("X11 transient owner is no longer open" on Omarchy). The card's title is the message's lead-in before its first ": " (gx-chat-core `error_card`), so the title says what happened in plain words and the platform's reason stays in the card's details.
pub(crate) fn window_open_failed(error: impl std::fmt::Display) -> String {
    format!("Window didn't open: {error}")
}

impl NativeChatView {
    pub(crate) fn active_child_window_source(&self, cx: &gpui::App) -> Option<gpui::WindowId> {
        let source = self.main_window?.window_id();
        let children = [
            self.image_viewer.handle.map(|handle| handle.window_id()),
            self.table_preview.handle.map(|handle| handle.window_id()),
            self.save_markdown_window
                .handle
                .map(|handle| handle.window_id()),
            self.rewind_window.handle.map(|handle| handle.window_id()),
            self.context_editor_window
                .handle
                .map(|handle| handle.window_id()),
            self.maximized_window.map(|handle| handle.window_id()),
            self.reply_popover_window(),
            self.draft_project_picker_window(),
        ];
        if let Some(menu_source) = self.active_option_menu_source(cx)
            && (menu_source == source || children.contains(&Some(menu_source)))
        {
            return Some(source);
        }
        children
            .contains(&Some(cx.active_window()?.window_id()))
            .then_some(source)
    }

    /// CDXC:SessionChat 2026-09-24 DECISION:
    /// User: nothing the chat pops up may stay on screen once the user switches to another session, and a modal the session still owns (the image preview, the rewind confirmation and its "could not be rewound" message, Save as Markdown, the context editor, the maximized composer) comes back when the user returns to that session, sized to the pane it is in by then. Menus, the `@` list and the floating pills are dismissed for good instead, because reopening a dropdown nobody asked for would be its own surprise. This supersedes the 2026-09-19 decision, which took the image preview and the model picker down without bringing them back.
    pub(crate) fn dismiss_windows_for_hidden_pane(&mut self, cx: &mut Context<Self>) {
        self.pictured = false;
        if self.pane_hidden {
            return;
        }
        self.pane_hidden = true;
        self.clear_message_hover();
        self.close_own_menu(cx);
        self.close_reply_popover(cx);
        self.close_draft_project_picker(cx);
        // The dock ask panel belongs to this chat's dock: it goes with the pane.
        self.close_dock_ask_modal(cx);
        // Catch up's Live page is a view above the window's drawing: it goes with the pane and is
        // made again when the pane shows (catch_up_page.rs).
        self.drop_catch_up_page(cx);
        self.pending_model_menu = None;
        self.hide_frosted_overlays(cx);
        self.sync_pane_modal_windows(cx);
        self.schedule_hidden_image_trim(cx);
    }

    /// Reopens the modals the session still owns, on the pane's current frame.
    pub(crate) fn restore_windows_for_shown_pane(&mut self, cx: &mut Context<Self>) {
        if !self.pane_hidden {
            return;
        }
        self.pane_hidden = false;
        self.came_back();
        self.cancel_hidden_image_trim();
        self.sync_pane_modal_windows(cx);
        // A form that came while another chat was in front.
        self.sync_resource_card(cx);
    }

    /// Stops or restarts this view's document (the runtime's `set_paused`).
    ///
    /// CDXC:SessionStatus 2026-12-25 WHY:
    /// A chat's own count of open questions goes before gxserver's in the sidebar, so an answer sent in it clears the pink dot in the same frame. A paused chat no longer hears of answers given elsewhere: one answered from the Inbox or Catch up kept its dot until the chat was opened, in Flow from the moment it left the screen, in Classic after its 20 seconds. So a paused chat reports no count, and gxserver's holds.
    pub(crate) fn set_document_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        let was_paused = std::mem::replace(&mut self.document_paused, paused);
        if let Some(runtime) = &self.runtime {
            if was_paused && !paused {
                runtime.resume_within(SHOWN_AGAIN_WAIT);
                self.pump(cx);
            } else {
                runtime.set_paused(paused);
            }
        }
        let view = cx.weak_entity();
        let session = &self.config.sidebar_session_id;
        if paused && OptimisticSidebarPings::forget(session, &view, cx) {
            cx.emit(NativeChatEvent::WorkButton);
        }
    }

    fn sync_pane_modal_windows(&mut self, cx: &mut Context<Self>) {
        self.sync_owned_modal_windows(cx);
        self.sync_suggestion_window(cx);
    }

    fn sync_owned_modal_windows(&mut self, cx: &mut Context<Self>) {
        self.sync_image_viewer_window(cx);
        self.sync_table_preview_window(cx);
        self.sync_rewind_window(cx);
        self.sync_save_markdown_window(cx);
        self.sync_context_editor_window(cx);
        self.sync_maximized_window(cx);
    }

    /// The window the pane was last drawn in, forgotten once that window has closed.
    pub(super) fn open_main_window(&mut self, cx: &gpui::App) -> Option<gpui::AnyWindowHandle> {
        if self
            .main_window
            .is_some_and(|window| !cx.windows().contains(&window))
        {
            self.main_window = None;
        }
        self.main_window
    }

    /// CDXC:SessionChat 2026-09-25 WHY:
    /// The floating sessions panel draws the chat in a window of its own and closes it when it goes away, and the chat's owned modals are restored when the pane is next shown, which comes before the chat is drawn in the window that shows it now. Opening them then read the closed panel window's frame, and GPUI's "window not found" landed in the chat's error banner and stayed there. A modal owed to a pane whose window is gone therefore waits for the pane's next draw, which names the window it belongs to, and opens once that draw has measured the pane there.
    pub(super) fn note_drawn_in(&mut self, window: &gpui::Window, cx: &mut Context<Self>) {
        self.drawn_native_view = window_native_view(window);
        #[cfg(not(ghostex_web))]
        {
            self.drawn_page_parent = crate::app::helpers::cef_parent_native_view(window).ok();
        }
        self.drawn_window_size = window.viewport_size();
        #[cfg(not(ghostex_web))]
        if self.main_window != Some(window.window_handle()) {
            self.watch_window_cover(window, cx);
        }
        let window = window.window_handle();
        if self.main_window.replace(window) == Some(window) || self.pane_hidden {
            return;
        }
        let chat = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = chat.update(cx, |chat, cx| {
                chat.hide_frosted_overlays(cx);
                chat.close_suggestion_window(cx);
                chat.sync_owned_modal_windows(cx);
                cx.notify();
            });
        });
    }

    /// Follows whether the window the chat is drawn in is minimized or fully covered, so its core
    /// holds the reads that start git while nobody can see their answers (gx-chat-core
    /// `session::timers::held_while_covered`).
    #[cfg(not(ghostex_web))]
    fn watch_window_cover(&mut self, window: &gpui::Window, cx: &mut Context<Self>) {
        let chat = cx.weak_entity();
        self.window_visibility =
            Some(window.observe_window_visibility(move |visibility, _, cx| {
                let _ = chat.update(cx, |chat, _| {
                    chat.set_window_covered(!visibility.is_visible());
                });
            }));
        self.set_window_covered(!window.is_visible());
    }

    #[cfg(not(ghostex_web))]
    fn set_window_covered(&mut self, covered: bool) {
        if std::mem::replace(&mut self.window_covered, covered) == covered {
            return;
        }
        if let Some(runtime) = &self.runtime {
            runtime.set_window_covered(covered);
        }
    }

    /// CDXC:SessionChat 2026-09-26 WHY:
    /// The chat's popups (the `$`, `@` and `/` list, the scroll-to-bottom pill, menus and pane modals) take their frames in the coordinates of the window the chat is drawn in, and moving one in place measured those frames against the parent it is attached to. That parent was always the main window, so while the chat was drawn in the floating sessions panel every moved popup landed the panel's offset away, over the sidebar. They attach to, and are placed in, the window that draws the chat, and the ones already open are closed when the chat moves to another window so its next paint reopens them there.
    pub(in crate::app::native_chat) fn child_window_parent(
        &self,
        cx: &gpui::App,
    ) -> *mut std::ffi::c_void {
        // The floating panel's window is closed when the panel goes away; its view is never reused.
        self.drawn_native_view
            .filter(|_| {
                self.main_window
                    .is_some_and(|window| cx.windows().contains(&window))
            })
            .unwrap_or(self.config.parent_native_view)
    }

    /// CDXC:SessionChat 2026-10-01 DECISION:
    /// User: "When I click expand for a table or a diagram, or any of the things we expand out, we should show it large, outside the chat view itself, not constrained inside it." The table preview and the image viewer open over the whole window the chat is drawn in, not over the chat pane; the Mermaid viewer already opens as an app modal centred on the main window (mermaid_diagram_modal_lifecycle.rs). Supersedes the pane-sized frames of 2026-09-18 (image viewer) and 2026-09-24 (table preview).
    pub(in crate::app::native_chat) fn expanded_area(&self) -> Bounds<Pixels> {
        let size = self.drawn_window_size;
        if size.width <= gpui::px(0.0) || size.height <= gpui::px(0.0) {
            return self.bounds.get();
        }
        Bounds::new(gpui::Point::default(), size)
    }

    pub(super) fn pane_windows_open(&self) -> bool {
        self.image_viewer.handle.is_some()
            || self.table_preview.handle.is_some()
            || self.save_markdown_window.handle.is_some()
            || self.rewind_window.handle.is_some()
            || self.context_editor_window.handle.is_some()
            || self.maximized_window.is_some()
    }

    /// CDXC:SessionChat 2026-09-24 DECISION:
    /// User: a modal that is still open when the pane is resized or moved to another pane is resized with it. An anchored menu cannot follow that way (its trigger moved under it), so it closes instead, which is what the 2026-09-17 model-picker rule did for the picker the model pop-up replaced.
    pub(super) fn pane_frame_changed(&mut self, cx: &mut Context<Self>) {
        // A menu whose first panel is still opening was asked for by this very frame.
        if self
            .option_menu
            .as_ref()
            .is_some_and(|menu| !menu.read(cx).is_opening())
        {
            self.close_own_menu(cx);
        }
        self.follow_pane_windows(cx);
    }

    /// Closes the open menu, unless it is anchored to another surface and this view is only hosting it.
    pub(super) fn close_own_menu(&mut self, cx: &mut Context<Self>) {
        if self
            .option_menu
            .as_ref()
            .is_some_and(|menu| menu.read(cx).is_outside_pane())
        {
            return;
        }
        if let Some(menu) = self.option_menu.take() {
            menu.update(cx, |menu, cx| menu.close_with_focus(None, false, cx));
            cx.notify();
        }
    }

    /// Keep every pane-covering child window on the pane after the pane was resized or moved;
    /// React draws these as overlays inside the pane, so they follow it for free.
    pub(super) fn follow_pane_windows(&mut self, cx: &mut Context<Self>) {
        let pane = self.bounds.get();
        let expanded = self.expanded_area();
        let parent = self.child_window_parent(cx);
        let scale = super::appearance::ChatAppearance::current(&self.snapshot).scale;
        let windows: [Option<(gpui::AnyWindowHandle, Bounds<Pixels>)>; 6] = [
            self.image_viewer
                .handle
                .map(|handle| (handle.into(), expanded)),
            self.table_preview.handle.map(|handle| {
                (
                    handle.into(),
                    super::table_preview::table_preview_frame(expanded),
                )
            }),
            self.save_markdown_window
                .handle
                .map(|handle| (handle.into(), pane)),
            self.rewind_window
                .handle
                .map(|handle| (handle.into(), pane)),
            self.context_editor_window.handle.map(|handle| {
                (
                    handle.into(),
                    super::context_editor::context_editor_frame(pane, scale),
                )
            }),
            self.maximized_window.map(|handle| (handle.into(), pane)),
        ];
        for (handle, frame) in windows.into_iter().flatten() {
            if !move_child_window(handle, parent, frame, cx) {
                // GPUI has no cross-platform way to move a window, so elsewhere it keeps its
                // origin and only takes the pane's size.
                let _ = handle.update(cx, |_, window, _| window.resize(frame.size));
            }
        }
    }
}

/// Whether `bounds` lies wholly inside the current content mask, so a floating control's own window
/// can stand in for it without poking out of its pane.
///
/// CDXC:SessionChat 2026-10-04 WHY:
/// This used to be `mask.intersect(&bounds) == bounds`. At a fractional display scale (Windows at 125% or 150%), layout lands on thirds and fifths of a pixel, and `intersect` rebuilds the size as `(origin + size) - origin`, which in f32 often differs from `size` in the last bit. The test then failed on most frames, so under window glass the "Scroll to bottom" pill and the Escape and "Agent was interrupted" toasts never opened their window and did not show at all. At 2x (macOS) the values are exact. The edges are now compared with a hundredth-of-a-pixel tolerance.
pub(crate) fn bounds_inside_content_mask(window: &gpui::Window, bounds: Bounds<Pixels>) -> bool {
    let mask = window.content_mask().bounds;
    let slack = gpui::px(0.01);
    bounds.left() >= mask.left() - slack
        && bounds.top() >= mask.top() - slack
        && bounds.right() <= mask.right() + slack
        && bounds.bottom() <= mask.bottom() + slack
}

/// The chat window's content area in screen coordinates, which is what element bounds and child
/// window frames are measured from. Chat Lab's regular macOS titlebar sits outside it; the app's
/// own windows draw under their titlebar, so there the two are the same.
pub(crate) fn content_bounds(window: &gpui::Window) -> Bounds<Pixels> {
    let bounds = window.bounds();
    #[cfg(all(target_os = "macos", not(ghostex_web)))]
    let bounds = Bounds::from_corners(
        bounds.origin
            + gpui::point(
                gpui::px(0.0),
                (bounds.size.height - window.viewport_size().height).max(gpui::px(0.0)),
            ),
        bounds.bottom_right(),
    );
    bounds
}

/// The window's root native view (its HWND on Windows), which the chat's child windows attach to
/// and are moved against. Elsewhere they keep the parent the chat was created with.
#[cfg(all(target_os = "macos", not(ghostex_web)))]
pub(crate) fn window_native_view(window: &gpui::Window) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::AppKit(handle) => Some(handle.ns_view.as_ptr()),
        _ => None,
    }
}

#[cfg(all(target_os = "windows", not(ghostex_web)))]
pub(crate) fn window_native_view(window: &gpui::Window) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

#[cfg(not(any(
    all(target_os = "macos", not(ghostex_web)),
    all(target_os = "windows", not(ghostex_web))
)))]
pub(crate) fn window_native_view(_: &gpui::Window) -> Option<*mut std::ffi::c_void> {
    None
}

/// Move an open child window to `frame`, given in the chat window's content coordinates. False
/// when the window is gone or this platform cannot move it.
///
/// CDXC:SessionChat 2026-09-19 WHY:
/// AppKit reports the new size to GPUI synchronously from `setFrame:`, and GPUI drops that report while the app is borrowed, which left a child window moved from inside an update painting at its old size inside its new frame. The frame is therefore set from a task that runs outside any app update, the way GPUI's own `Window::resize` does.
#[cfg(all(target_os = "macos", not(ghostex_web)))]
pub(crate) fn move_child_window(
    handle: gpui::AnyWindowHandle,
    parent: *mut std::ffi::c_void,
    frame: Bounds<Pixels>,
    cx: &mut gpui::App,
) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    unsafe extern "C" {
        fn GhostexGpuiSetChildWindowContentFrame(
            child_native_view: *mut std::ffi::c_void,
            main_native_view: *mut std::ffi::c_void,
            x: f64,
            y: f64,
            width: f64,
            height: f64,
        );
    }
    fn native_view(window: &gpui::Window) -> Option<*mut std::ffi::c_void> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::AppKit(handle) => Some(handle.ns_view.as_ptr()),
            _ => None,
        }
    }
    if !matches!(
        handle.update(cx, |_, window, _| native_view(window)),
        Ok(Some(_))
    ) {
        return false;
    }
    cx.spawn(async move |cx| {
        let Ok(Some(view)) = handle.update(cx, |_, window, _| native_view(window)) else {
            return;
        };
        unsafe {
            GhostexGpuiSetChildWindowContentFrame(
                view,
                parent,
                crate::app::app_zoom::system_points(frame.origin.x.as_f32()),
                crate::app::app_zoom::system_points(frame.origin.y.as_f32()),
                crate::app::app_zoom::system_points(frame.size.width.as_f32()),
                crate::app::app_zoom::system_points(frame.size.height.as_f32()),
            );
        }
    })
    .detach();
    true
}

/// CDXC:PlatformSupport 2026-09-24 WHY:
/// Floating X11 windows are still independent frames; owner-relative placement keeps previews and editors aligned when their chat pane moves. The backend uses the explicit creation-time owner rather than keyboard focus.
#[cfg(all(target_os = "linux", not(ghostex_web)))]
pub(crate) fn move_child_window(
    handle: gpui::AnyWindowHandle,
    _: *mut std::ffi::c_void,
    frame: Bounds<Pixels>,
    cx: &mut gpui::App,
) -> bool {
    handle
        .update(cx, |_, window, _| window.set_x11_frame_in_parent(frame))
        .unwrap_or(false)
}

/// CDXC:PlatformSupport 2026-10-22 WHY:
/// This used to answer "cannot move" on Windows, and every caller then closed the window and opened it again (a chat menu that changed height, the `$`/`@`/`/` list, the Docs note composer and format bar, the "Scroll to bottom" pill) or only resized it where it stood (the chat's pane dialogs). Removing an active pop-up handed activation to another app, so clicking the Threads menu's "N more" closed the menu and brought another app's window in front of Ghostex. `parent` is the HWND of the window `frame` is measured in (`window_native_view`), and the move runs from a task: `SetWindowPos` delivers `WM_SIZE` at once and GPUI's resize callback needs the app free (CDXC:ContextMenus 2026-10-02 in frosted_host.rs).
#[cfg(all(target_os = "windows", not(ghostex_web)))]
pub(crate) fn move_child_window(
    handle: gpui::AnyWindowHandle,
    parent: *mut std::ffi::c_void,
    frame: Bounds<Pixels>,
    cx: &mut gpui::App,
) -> bool {
    if parent.is_null()
        || !matches!(
            handle.update(cx, |_, window, _| window_native_view(window)),
            Ok(Some(_))
        )
    {
        return false;
    }
    cx.spawn(async move |cx| {
        let over = cx.update(|cx| {
            cx.windows().into_iter().find_map(|window| {
                window
                    .update(cx, |_, window, _| {
                        (window_native_view(window) == Some(parent))
                            .then(|| (content_bounds(window).origin, window.scale_factor()))
                    })
                    .ok()
                    .flatten()
            })
        });
        let Some((origin, scale)) = over else {
            return;
        };
        let Ok(Some(hwnd)) = handle.update(cx, |_, window, _| window_native_view(window)) else {
            return;
        };
        place_child_hwnd(hwnd, origin, scale, frame);
    })
    .detach();
    true
}

/// Puts a child window's HWND on `frame`, in the content coordinates of the parent whose origin and
/// `scale_factor` these are, without activating it or changing its stacking. Call it from a task:
/// `SetWindowPos` delivers `WM_SIZE` at once and GPUI's resize callback needs the app free.
///
/// CDXC:PlatformSupport 2026-12-29 WHY:
/// The place is worked out at the parent's scale, never the child's own: a hidden tooltip or menu window that is kept for its next use still has the scale of the screen it was last on, so after the main window moved to a screen with another scale it landed in the wrong place at the wrong size. Its size follows the screen it lands on, which its content is drawn for (a parent may lie across two), and is set again after the move: crossing screens makes Windows send `WM_DPICHANGED`, whose suggested size GPUI takes.
#[cfg(all(target_os = "windows", not(ghostex_web)))]
pub(crate) fn place_child_hwnd(
    hwnd: *mut std::ffi::c_void,
    origin: gpui::Point<Pixels>,
    scale: f32,
    frame: Bounds<Pixels>,
) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
    };
    let device = |value: Pixels, scale: f32| (f32::from(value) * scale).round() as i32;
    let left = device(origin.x + frame.origin.x, scale);
    let top = device(origin.y + frame.origin.y, scale);
    let size_at = |scale| {
        (
            device(frame.size.width, scale),
            device(frame.size.height, scale),
        )
    };
    let place = |(width, height)| unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            left,
            top,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
        )
    };
    place(size_at(scale));
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `rect` outlives the calls, and a window that is gone only makes them fail.
    let (read, dpi) = unsafe { (GetWindowRect(hwnd, &mut rect) != 0, GetDpiForWindow(hwnd)) };
    if !read || dpi == 0 {
        return;
    }
    let wanted = size_at(dpi as f32 / 96.0 * crate::app::app_zoom::app_zoom());
    if (rect.right - rect.left, rect.bottom - rect.top) != wanted {
        place(wanted);
    }
}

#[cfg(not(any(
    all(target_os = "macos", not(ghostex_web)),
    all(target_os = "linux", not(ghostex_web)),
    all(target_os = "windows", not(ghostex_web))
)))]
pub(crate) fn move_child_window(
    _: gpui::AnyWindowHandle,
    _: *mut std::ffi::c_void,
    _: Bounds<Pixels>,
    _: &mut gpui::App,
) -> bool {
    false
}

/// CDXC:Theming 2026-09-27 DECISION:
/// User: "yes pls make all those that could be glass glass". Under window glass the chat's pane-sized dialogs (Save as Markdown, Rewind and its "could not be rewound" message, the image preview) are frosted: their window blurs the chat behind it instead of laying a dark scrim over it, and a dialog card takes the chat's frosted menu surface. Glass off, they keep the solid card over a dim (light since 2026-11-09, see `pane_dialog_scrim`).
pub(super) fn pane_dialog_window_background(glass: bool) -> gpui::WindowBackgroundAppearance {
    if glass {
        gpui::WindowBackgroundAppearance::Blurred
    } else {
        gpui::WindowBackgroundAppearance::Transparent
    }
}

/// What a pane dialog's card carries under glass: an invisible canvas that limits the window's blur
/// to the card, so the rest of the window is clear and the chat shows through it under the dim.
///
/// CDXC:AppModal 2026-11-09 WHY:
/// A pane dialog's window covers the whole chat pane. Blurred over all of it, macOS put GPUI's blur view across the pane, and that view paints a black base under the live blur (gpui_macos `blurred_view_update_layer`, for window snapshots); the dialog also gave the same window a WindowServer background blur (`GhostexGpuiPrepareChatDialogWindow`, now removed). The chat behind Save to Markdown showed as solid black and the frosted card as a near-black slab. The blur is now confined to the card, as the toasts' is, which masks the black base to the card too; the rest of the window draws only the light dim (`pane_dialog_scrim`). Only on macOS: Windows confines a window's blur by clipping the window itself, which would cut away the dim and the click outside the card that closes the dialog.
pub(super) fn pane_dialog_blur_region(glass: bool, radius: Pixels) -> Option<gpui::AnyElement> {
    use gpui::{IntoElement as _, Styled as _};
    if !glass || !cfg!(all(target_os = "macos", not(ghostex_web))) {
        return None;
    }
    thread_local! {
        static APPLIED: std::cell::RefCell<std::collections::HashMap<gpui::WindowId, (Bounds<Pixels>, f32)>> =
            Default::default();
    }
    Some(
        gpui::canvas(
            move |bounds, window, _| {
                let id = window.window_handle().window_id();
                let region = (bounds, window.zoom());
                let changed =
                    APPLIED.with(|applied| applied.borrow_mut().insert(id, region) != Some(region));
                if changed {
                    window.set_background_blur_region(vec![(bounds, radius)]);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    )
}

/// Gives a pane dialog's blurred window the frosted menus' blur (see `pane_dialog_window_background`).
pub(super) fn prepare_pane_dialog_window(window: &gpui::Window, glass: bool) {
    if glass {
        crate::app::helpers::apply_frosted_menu_blur(window);
    }
}

/// The dim a pane dialog lays over the chat: a light one, so the conversation stays in view behind
/// the dialog in both appearances, with glass on or off.
///
/// CDXC:AppModal 2026-11-09 DECISION:
/// User, of Save to Markdown opened from a chat reply with the whole chat behind it gone black: "why does everything turn black in chat transcript when this modal is shown??? please fix all similar cases this doesn't make sense". A dialog over the chat (Save to Markdown, Rewind and its "could not be rewound" message) dims the chat lightly and never blacks it out: off glass the dim is 30% black in dark mode and 16% in light mode (was 65% and 45%), and under glass it stays the faint dim over the window's blur. Supersedes "Glass off, they keep ... the dark scrim" in the 2026-09-27 decision above.
pub(super) fn pane_dialog_scrim(glass: bool, light: bool) -> gpui::Hsla {
    gpui::black().opacity(match (glass, light) {
        (false, false) => 0.3,
        (false, true) => 0.16,
        (true, false) => 0.18,
        (true, true) => 0.04,
    })
}
