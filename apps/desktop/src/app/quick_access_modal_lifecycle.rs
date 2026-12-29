//! Open, snapshot routing, command dispatch and close for the native Quick Access window.
//!
//! The six Quick Access modal kinds (`quickAccess`, `commandPalette`, `recentProjects`,
//! `previousSessions`, `stashedPrompts`, `quickAccessFiles`) are one window: opening a second kind
//! while it is showing switches the open window to that kind instead of tearing it down.
//! SEE-ALSO: apps/desktop/src/app/window/quick_access/ (the window), apps/desktop/src/app/quick_access/host.rs
//! (the gx-core Quick Access model that answers every command and publishes every snapshot).

use crate::app::window::quick_access::*;
use crate::*;

const QUICK_ACCESS_PREVIEW_WINDOW_WIDTH: f32 = 960.0;

#[cfg(not(ghostex_web))]
fn place_quick_access_window(handle: gpui::AnyWindowHandle, width: f32, cx: &mut gpui::App) {
    use crate::app::ghostex_capture::platform;
    use crate::app::session_popup::{clamp_into, window_global_bounds};
    let placed = handle.update(cx, |_, window, cx| {
        let current = window_global_bounds(window, cx);
        let screen = window.display(cx).map(|display| display.visible_bounds());
        let room = screen.map_or(width, |screen| {
            f32::from(screen.size.width) - crate::app::window::MODAL_SCROLL_FIT_SCREEN_MARGIN * 2.0
        });
        let size = gpui::size(px(width.min(room)), current.size.height);
        if (f32::from(size.width) - f32::from(current.size.width)).abs() < 1.0 {
            return None;
        }
        let mut target = gpui::Bounds::centered_at(current.center(), size);
        if let Some(screen) = screen {
            target = clamp_into(target, screen);
        }
        let native = crate::app::helpers::cef_parent_native_view(window)
            .ok()
            .map(|view| view as usize);
        Some((native, target, window.scale_factor()))
    });
    let Ok(Some((native, target, scale))) = placed else {
        return;
    };
    match native {
        // Moves and sizes the window in one step where the OS lets a client place it.
        Some(native) if platform::supported() => platform::set_window_frame(native, target, scale),
        _ => {
            let _ = handle.update(cx, |_, window, _| window.resize(target.size));
        }
    }
    let _ = handle.update(cx, |_, window, cx| window.bounds_changed(cx));
}

#[cfg(ghostex_web)]
fn place_quick_access_window(handle: gpui::AnyWindowHandle, width: f32, cx: &mut gpui::App) {
    let _ = handle.update(cx, |_, window, _| {
        let current = window.viewport_size();
        let width = crate::app::web_host::modals::centre_modal_canvas(width);
        if (width - f32::from(current.width)).abs() >= 1.0 {
            window.resize(gpui::size(px(width), current.height));
        }
    });
}

impl GhostexGpuiApp {
    /// Opens (or re-targets) Quick Access for one of its modal kinds.
    pub(crate) fn open_gpui_quick_access_modal(
        &mut self,
        kind: GpuiAppModalKind,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(tab) = QuickAccessTabId::from_modal_kind(kind) else {
            return;
        };
        let mut open = serde_json::json!({ "type": "open", "tab": tab.wire_name() });
        for (source, target) in [
            ("initialQuery", "query"),
            ("initialProjectId", "projectId"),
            ("initialSessionScope", "scope"),
            ("machineId", "machineId"),
            ("projectId", "promptProjectId"),
            ("sessionId", "promptSessionId"),
            ("initialScope", "promptScope"),
        ] {
            if let Some(value) = message.get(source) {
                open[target] = value.clone();
            }
        }
        // A project's History across computers: each copy wears its computer's icon, as the
        // sidebar draws it (gx_store/computer_icons.rs).
        if let Some(copies) = message
            .get("initialProjectCopies")
            .and_then(serde_json::Value::as_array)
        {
            open["projectCopies"] = serde_json::Value::Array(
                copies
                    .iter()
                    .map(|copy| {
                        let mut copy = copy.clone();
                        let icon = copy
                            .get("machineId")
                            .and_then(serde_json::Value::as_str)
                            .and_then(|machine_id| self.sidebar_machine_icon_asset(machine_id));
                        if let Some(icon) = icon
                            && let Some(name) = icon
                                .asset
                                .strip_prefix("titlebar/")
                                .and_then(|asset| asset.strip_suffix(".svg"))
                        {
                            copy["icon"] = serde_json::json!(name);
                            copy["letters"] = serde_json::json!(icon.letters);
                        }
                        copy
                    })
                    .collect(),
            );
        }
        // A second open request while the window is up only switches its tab.
        if self
            .native_app_modal_kind()
            .is_some_and(|open_kind| QuickAccessTabId::from_modal_kind(open_kind).is_some())
        {
            if let Some(modal) = self.native_app_modal.as_mut() {
                modal.kind = kind;
            }
            self.dispatch_gpui_quick_access_command(open, cx);
            if let Some(modal) = self.native_app_modal.as_ref() {
                let _ = modal.window.update(cx, |_root, window, cx| {
                    crate::app::window_activation::activate_window_if_frontmost(
                        window,
                        cx,
                        "quick access",
                    );
                });
            }
            return;
        }
        crate::app::page_pictures::ask_through(cx.weak_entity());
        let host = self.native_app_modal_host(cx, |app, (origin, command), cx| {
            if let Some((opening, key)) = origin {
                if opening == app.quick_access.opening
                    && app
                        .native_app_modal_kind()
                        .and_then(QuickAccessTabId::from_modal_kind)
                        .is_some()
                {
                    app.quick_access_command(command, Some(key), cx);
                }
            } else {
                app.handle_gpui_quick_access_command(&command, cx);
            }
        });
        self.open_native_app_modal(
            kind,
            APP_MODAL_HOST_COMMAND_PALETTE_WINDOW_WIDTH,
            APP_MODAL_HOST_PREVIOUS_SESSIONS_WINDOW_HEIGHT,
            move |window, cx| cx.new(|cx| GpuiQuickAccessWindow::new(host, window, cx)),
            cx,
        );
        self.dispatch_gpui_quick_access_command(open, cx);
    }

    /// The model's display state for the open window: a snapshot, a row's actions menu, or close.
    pub(crate) fn apply_native_quick_access_update(
        &mut self,
        update: QuickAccessUpdate,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(kind) = self.native_app_modal_kind() else {
            return;
        };
        if QuickAccessTabId::from_modal_kind(kind).is_none() {
            return;
        }
        match update {
            QuickAccessUpdate::Snapshot(snapshot) if snapshot.version == 1 => {
                // The window's modal kind follows the tab so the "one app modal at
                // a time" bookkeeping and the hotkey return-focus target stay true.
                if let Some(modal) = self.native_app_modal.as_mut() {
                    modal.kind = snapshot.tab.modal_kind();
                }
                self.size_quick_access_window(snapshot.preview.is_some(), cx);
                let opening = self.quick_access.opening;
                let hits = self.quick_access.controller.short_id_hits();
                self.update_native_app_modal::<GpuiQuickAccessWindow, ()>(
                    snapshot.tab.modal_kind(),
                    cx,
                    move |view, window, cx| {
                        view.begin_opening(opening);
                        view.id_hits = hits;
                        view.apply_snapshot(snapshot, window, cx);
                    },
                );
            }
            QuickAccessUpdate::Menu { items } => {
                let target = self.quick_access.controller.short_id_menu_target();
                self.update_native_app_modal::<GpuiQuickAccessWindow, ()>(
                    kind,
                    cx,
                    move |view, _window, cx| view.apply_menu(items, target, cx),
                );
            }
            QuickAccessUpdate::Close => {
                self.close_gpui_quick_access_window(cx);
            }
            QuickAccessUpdate::Snapshot(_) => {}
        }
    }

    /// The window is wider while a chat's preview is at its right, around the same centre.
    ///
    /// CDXC:AppModal 2026-12-25 DECISION:
    /// User, of the search that finds everything: "i want hitting space to show preview on the right for conversations messages or conversation title match (if conversation title matches then we can Show the bottom of that chat basically". Space types a space while words are being typed, and shows or hides the preview once a row was chosen with the arrows or the pointer.
    fn size_quick_access_window(&mut self, preview: bool, cx: &mut gpui::Context<Self>) {
        let width = if preview {
            QUICK_ACCESS_PREVIEW_WINDOW_WIDTH
        } else {
            APP_MODAL_HOST_COMMAND_PALETTE_WINDOW_WIDTH
        };
        let Some(modal) = self.native_app_modal.as_ref() else {
            return;
        };
        let handle: gpui::AnyWindowHandle = modal.window.into();
        cx.defer(move |cx| place_quick_access_window(handle, width, cx));
    }

    fn handle_gpui_quick_access_command(
        &mut self,
        command: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        if command.get("type").and_then(serde_json::Value::as_str) == Some("close") {
            self.close_gpui_quick_access_window(cx);
            return;
        }
        self.dispatch_gpui_quick_access_command(command.clone(), cx);
    }

    pub(crate) fn close_gpui_quick_access_window(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(kind) = self.native_app_modal_kind() else {
            return;
        };
        if QuickAccessTabId::from_modal_kind(kind).is_none() {
            return;
        }
        let return_focus_target = self.app_modal_command_return_focus_target;
        // `remove_native_app_modal_window` tells the controller the window is gone.
        self.remove_native_app_modal_window(cx);
        self.app_modal_command_return_focus_target = return_focus_target;
        self.restore_keyboard_focus_after_app_modal(cx);
    }

    /// Hands one command to the Quick Access model.
    pub(crate) fn dispatch_gpui_quick_access_command(
        &mut self,
        command: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.quick_access_command(command, None, cx);
    }
}
