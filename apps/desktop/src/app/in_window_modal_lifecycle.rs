//! Opens, draws and closes the app dialog drawn inside the main window
//! (window/in_window_modal.rs). It shares the one-dialog-at-a-time rule with the dialogs in windows
//! of their own (native_app_modal_lifecycle.rs): whichever opens next takes the other's place.

use crate::app::core::*;
use crate::app::model::app_modal_kind::*;
use crate::app::window::in_window_modal::InWindowModalFrame;
use crate::app::window::modal_window_frame::ModalWindowFrame;
use crate::app::window::native_modal_kit::InWindowModal;
use crate::prelude::*;
use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
    WindowHandle, deferred, div,
};
use gpui_component::Root;

/// Over every menu, toast and card drawn in the window.
const DRAW_PRIORITY: usize = 40;

pub(crate) struct OpenInWindowModal {
    pub(crate) kind: GpuiAppModalKind,
    pub(crate) frame: Entity<InWindowModalFrame>,
    /// The Settings (or Docs) window, hidden while the dialog is open.
    put_aside: Option<WindowHandle<Root>>,
}

impl GhostexGpuiApp {
    /// Opens `kind` in the middle of the main window. Replaces any open app dialog.
    pub(crate) fn open_in_window_modal<V: InWindowModal>(
        &mut self,
        kind: GpuiAppModalKind,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
        cx: &mut gpui::Context<Self>,
    ) {
        self.clear_way_for_app_modal(kind, cx);
        let Some(main) = self.main_window_handle else {
            return;
        };
        self.in_window_modal_opening = Some(kind);
        let palette = self.gpui_native_dialog_palette();
        let app = cx.weak_entity();
        // The press that asked for it arrives while its window is being updated.
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                let _ = app.update(cx, |app, cx| {
                    // Closed, or another dialog took its place, before it came up.
                    if app.in_window_modal_opening.take() != Some(kind) {
                        return;
                    }
                    let frozen =
                        crate::app::ghostex_capture::own_window::freeze_shown_window(window);
                    if window.is_window_active() {
                        // A web page may have the system's keyboard.
                        app.reclaim_gpui_root_for_native_chat_composer(window);
                    }
                    let content = build(window, cx);
                    let frame =
                        cx.new(|cx| InWindowModalFrame::new(content, palette, frozen, window, cx));
                    let put_aside = app.put_settings_window_aside(cx);
                    app.in_window_modal = Some(OpenInWindowModal {
                        kind,
                        frame,
                        put_aside,
                    });
                    crate::app::window_activation::activate_window_if_frontmost(
                        window,
                        cx,
                        kind.modal_id(),
                    );
                    app.sync_app_modal_over_chat(cx);
                    cx.notify();
                });
            });
        });
    }

    /// Takes the dialog out of the window. False when none is open.
    pub(crate) fn take_in_window_modal(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let opening = self.in_window_modal_opening.take().is_some();
        let Some(modal) = self.in_window_modal.take() else {
            return opening;
        };
        modal.frame.update(cx, |frame, cx| frame.forget_glass(cx));
        if let Some(window) = modal.put_aside {
            self.bring_settings_window_back(window, cx);
        }
        self.sync_app_modal_over_chat(cx);
        // The pane that gets the keyboard back gets it while this frame is drawn. An island drawn
        // from its cache would not hear of it, and a terminal's cursor would stay hollow.
        if let Some(main) = self.main_window_handle {
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, _| window.refresh());
            });
        }
        cx.notify();
        true
    }

    /// The dialog `kind` closed by itself: the keyboard goes back to where it was. False when it
    /// is not open in the window.
    pub(crate) fn release_in_window_modal(
        &mut self,
        kind: GpuiAppModalKind,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(modal) = self.in_window_modal.as_ref().filter(|it| it.kind == kind) else {
            return false;
        };
        let settings_return = modal.put_aside.is_some();
        self.take_in_window_modal(cx);
        if settings_return {
            // Settings is in front again and has the keyboard; the main window only keeps a place
            // for it.
            self.request_keyboard_handoff_for_shell_focus(cx);
        } else {
            self.restore_keyboard_focus_after_app_modal(cx);
        }
        true
    }

    /// `content`, the whole window, with the open dialog over it.
    ///
    /// CDXC:AppModal 2027-01-01 WHY:
    /// The dialog lies beside the app's root, not in it: the root's key listeners and actions (Flow's arrow keys, typing that lands in the chat, New Session) then never hear a key pressed in the dialog, as when it had a window of its own.
    pub(crate) fn with_in_window_modal(&self, content: AnyElement) -> AnyElement {
        let Some(modal) = &self.in_window_modal else {
            return content;
        };
        div()
            .relative()
            .size_full()
            .child(content)
            .child(
                deferred(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .child(crate::app::element::page_cover())
                        .child(modal.frame.clone()),
                )
                .with_priority(DRAW_PRIORITY),
            )
            .into_any_element()
    }

    /// Hides the Settings window, still running with what was typed in it.
    ///
    /// CDXC:Settings 2027-01-01 WHY:
    /// Settings closes only on its X (CDXC:Settings 2026-12-05 in window/settings_modal/shell.rs) and lies over the middle of the main window, so What's New, opened from Settings > Updates, came up behind it. It steps aside and comes back when the dialog closes.
    fn put_settings_window_aside(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> Option<WindowHandle<Root>> {
        let window = self.settings_window.as_ref()?.window;
        let natives = natives_of(window, cx);
        let (native, _) = natives.first()?;
        crate::app::ghostex_capture::platform::detach_from_parent(*native);
        for (native, _) in natives {
            crate::app::ghostex_capture::platform::hide_window(native);
        }
        Some(window)
    }

    /// Shows the Settings window where it was, unless it was closed or replaced meanwhile.
    fn bring_settings_window_back(&self, window: WindowHandle<Root>, cx: &mut gpui::Context<Self>) {
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let main_native = app.read_with(cx, |app, _| {
                let same = app.settings_window.as_ref().map(|it| it.window) == Some(window);
                same.then_some(app.parent_ns_view)
            });
            let Ok(Some(main_native)) = main_native else {
                return;
            };
            let take_focus = crate::app::window_activation::may_take_keyboard(cx);
            for (native, is_settings) in natives_of(window, cx) {
                // On macOS this would order it over another app; attaching it below orders it with
                // the main window instead.
                if take_focus || !cfg!(target_os = "macos") {
                    crate::app::ghostex_capture::platform::show_window(
                        native,
                        take_focus && is_settings,
                    );
                }
            }
            let _ = window.update(cx, |_, window, cx| {
                crate::app::window::visual_page_modal::frame::attach_to_main_window(
                    window,
                    main_native,
                );
                #[cfg(target_os = "linux")]
                crate::app::window::visual_page_modal::window_fit::stand_where_left(window, cx);
                #[cfg(not(target_os = "linux"))]
                let _ = cx;
            });
        });
    }
}

/// The native view of a dialog's window, then that of its corner close button, which Windows and
/// X11 don't hide with it; each with whether it is the dialog's own.
fn natives_of(window: WindowHandle<Root>, cx: &mut App) -> Vec<(usize, bool)> {
    let native = |window: &mut Window| {
        crate::app::helpers::cef_parent_native_view(window)
            .ok()
            .map(|native| native as usize)
    };
    let Ok((own, button)) = window.update(cx, |root, window, cx| {
        let frame = root.view().clone().downcast::<ModalWindowFrame>().ok();
        let button = frame.and_then(|frame| frame.read(cx).corner_close_window());
        (native(window), button)
    }) else {
        return Vec::new();
    };
    let button = button
        .filter(|_| !cfg!(target_os = "macos"))
        .and_then(|button| button.update(cx, |_, window, _| native(window)).ok())
        .flatten();
    own.map(|own| (own, true))
        .into_iter()
        .chain(button.map(|button| (button, false)))
        .collect()
}
