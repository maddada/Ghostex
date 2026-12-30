// C1 wave-4 deferred split: apps/desktop/src/app/titlebar.rs (~3.9k lines)
// further divided into responsibility-scoped submodules, pure move (the
// only edit from the original app/titlebar.rs body is wrapping each group
// of `impl GhostexGpuiApp` methods in its own impl block; multiple impl
// blocks for the same type across files is the established pattern used by
// every sibling file in apps/desktop/src/app/). This file holds titlebar popup open/close state plumbing and generic popup content dispatch.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: titlebar menus, popups, actions, and titlebar render_* builders

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use gpui::AppContext as _;
use gpui::Bounds;
use gpui::Pixels;
use gpui::Window;
use gpui::WindowBackgroundAppearance;
use gpui::WindowBounds;
use gpui::WindowKind;
use gpui::WindowOptions;
use gpui_component::menu::PopupMenu;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::helpers::window_glass::*;
use crate::app::window::titlebar_panels::*;
use crate::app::window::titlebar_popup_chrome::*;
use crate::prelude::*;
use crate::support_logs;

impl GhostexGpuiApp {
    /// Closes the dropdown hanging from the button being pressed, whichever dropdown that is: the
    /// header's ⋯ also holds up Commit, Open and Share while their buttons are hidden, and the
    /// sidebar's menu button the panels its rows open. `true` when it closed one, and the click
    /// then opens nothing (window/menu_press.rs).
    pub(crate) fn close_titlebar_popup_of_pressed_button(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        use crate::app::window::menu_press::{left_press, pressed_on};
        let hangs_from_it = left_press()
            && self
                .titlebar_popup_menu
                .as_ref()
                .is_some_and(|state| pressed_on(state.trigger_bounds, window));
        if hangs_from_it {
            self.close_gpui_titlebar_popup(None, window, cx);
        }
        hangs_from_it
    }

    /// CDXC:Titlebar 2026-09-14 DECISION:
    /// User: clicking another dropdown's trigger closes the current dropdown and opens the clicked dropdown in the same click.
    pub(crate) fn set_gpui_titlebar_popup_open(
        &mut self,
        kind: GpuiTitlebarPopupKind,
        open: bool,
        trigger_bounds: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let _profile = crate::profiling::span(crate::profiling::Metric::PopupOpen);
        if !open {
            self.close_gpui_titlebar_popup(Some(kind), window, cx);
            return;
        }
        if self.titlebar_popup_menu_open(kind)
            || self.close_titlebar_popup_of_pressed_button(window, cx)
        {
            return;
        }

        if matches!(kind, GpuiTitlebarPopupKind::HeaderMore) && self.header_more_has_commit() {
            self.git_refresh_for_header_menu(cx);
        }
        if let GpuiTitlebarPopupKind::AccountUsage(id) = kind
            && self.titlebar_accounts.iter().any(|row| {
                row["titlebarKey"] == id.as_str()
                    && row["provider"] == "claude"
                    && row["hub"] != true
            })
        {
            self.refresh_opened_claude_usage(cx);
        }

        if self.titlebar_extension_popup.is_some() {
            self.close_titlebar_extension_popup(window, cx);
        }
        self.close_gpui_titlebar_popup(None, window, cx);
        /*
        CDXC:Titlebar 2026-09-27 WHY:
        A dropdown can be asked to open before its trigger has painted (a hotkey, a menu row, the
        very first frame), so its bounds are unknown. This used to call `request_animation_frame`,
        which is only valid while a view paints: from an event or a task it unwrapped an empty view
        stack and crashed the app, and even when it didn't the dropdown never opened. The request
        is now remembered and the trigger's own prepaint opens it at its real bounds
        (`open_pending_titlebar_popup`).
        */
        let Some(trigger_bounds) = trigger_bounds else {
            self.pending_titlebar_popup_open = Some(kind);
            cx.notify();
            return;
        };
        self.pending_titlebar_popup_open = None;

        let main_app = cx.entity().downgrade();
        let content_height = self.titlebar_popup_content_height(kind);
        let content_width = if kind == GpuiTitlebarPopupKind::ContextMenu {
            self.context_menu
                .as_ref()
                .expect("context menu supplied before opening")
                .content_width(window)
        } else {
            match kind {
                GpuiTitlebarPopupKind::HeaderMore => self.header_more_popup_width(window),
                GpuiTitlebarPopupKind::OpenTargets => {
                    self.titlebar_open_targets_popup_width(window)
                }
                _ => titlebar_popup_menu_width(kind),
            }
        };
        let popup_bounds = titlebar_popup_window_bounds_for_trigger_bounds(
            kind,
            trigger_bounds,
            content_height,
            content_width,
            window,
        );
        let popup_height = popup_bounds.size.height.as_f32();
        // PopupMenu's bordered root owns this chrome outside its inner items column.
        let menu_width =
            (popup_bounds.size.width.as_f32() - TITLEBAR_POPUP_MENU_BORDER_CHROME).max(0.0);
        let menu_max_height = (popup_height - TITLEBAR_POPUP_MENU_BORDER_CHROME).max(0.0);
        /*
        PopupMenu's scroll handle includes its inner chrome. Creating that
        handle for a content-sized menu makes the trailing chrome a tiny,
        blank scroll range on some display scales. Only clipped menus own a
        scroll viewport; content-sized menus remain ordinary layout.
        */
        let menu_scrollable = matches!(
            kind,
            GpuiTitlebarPopupKind::Actions
                | GpuiTitlebarPopupKind::Broadcast
                | GpuiTitlebarPopupKind::ContextMenu
                | GpuiTitlebarPopupKind::BrowserActions(_)
                | GpuiTitlebarPopupKind::BrowserDeviceView(_)
                | GpuiTitlebarPopupKind::Extensions
                | GpuiTitlebarPopupKind::Git
                | GpuiTitlebarPopupKind::HeaderMore
                | GpuiTitlebarPopupKind::Help
                | GpuiTitlebarPopupKind::Updates
                | GpuiTitlebarPopupKind::OpenTargets
        ) && content_height > popup_height;
        let content = self.build_gpui_titlebar_popup_content(
            kind,
            main_app.clone(),
            menu_width,
            menu_max_height,
            menu_scrollable,
            window,
            cx,
        );
        // The jobs popover is redrawn by the app whenever a job moves (background_jobs/).
        if let GpuiTitlebarPopupContent::Jobs(panel) = &content {
            self.background_jobs.panel = Some(panel.downgrade());
        }
        // With Windowless web views on, the dropdown draws inside this window (in_window_popup.rs).
        if self.open_titlebar_popup_in_window(kind, &content, popup_bounds, window, cx) {
            crate::crash_report::note_ui_open("titlebarPopup", &format!("{kind:?}"));
        } else if let Some(popup_window) =
            self.open_titlebar_popup_window(kind, content, popup_bounds, main_app, window, cx)
        {
            self.titlebar_popup_window = Some(popup_window);
        } else {
            return;
        }
        self.titlebar_popup_menu = Some(GpuiTitlebarPopupState {
            kind,
            trigger_bounds,
        });
        if kind == GpuiTitlebarPopupKind::Notifications {
            /*
            CDXC:Notifications 2026-11-24 DECISION:
            Opening the bell panel clears the unread count badge right away by marking unseen rows
            seen (`markAllSeen`), while rows keep their unread highlight until marked read or until
            the panel closes (`markShownRead`).
            */
            self.notifications_panel_kept_unread.clear();
            self.notifications_panel_seen_attempted.clear();
            let mut seen_rows: Vec<(ghostex_gx_core::MachineId, String, &'static str)> = Vec::new();
            for item in &self.notification_feed_state.items {
                if !item.read {
                    if !item.seen {
                        self.notifications_panel_seen_attempted.insert(item.key());
                    }
                    seen_rows.push((item.machine.clone(), item.id.clone(), item.kind.wire_name()));
                }
            }
            for (machine, id, kind) in seen_rows {
                self.gx_store_mark_notification_item_seen(&machine, id, kind);
            }
            self.notification_feed_state.mark_all_seen_optimistically();
            self.apply_app_icon_badge();
            self.mark_all_notifications_seen(cx);
        }
        cx.notify();
    }

    /// Opens dropdown `kind` in a pop-up window of its own at `popup_bounds` (screen
    /// coordinates). `None` when the window could not open.
    fn open_titlebar_popup_window(
        &mut self,
        kind: GpuiTitlebarPopupKind,
        content: GpuiTitlebarPopupContent,
        popup_bounds: Bounds<Pixels>,
        main_app: gpui::WeakEntity<Self>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Option<gpui::WindowHandle<GpuiTitlebarPopupWindow>> {
        // `popup_bounds` is measured from this window's frame.
        let display_id = crate::app::window::popup_frame::PopupOwner::of(window, cx)
            .display_for(popup_bounds, cx);
        /*
        The dropdown is an exact, owned popup window that stays on the trigger
        window's display. macOS and Windows keep it non-activating so opening a
        dropdown does not deactivate the main window and trigger its outside-app
        dismissal observer. The popup root focuses PopupMenu internally, so its
        rows still dispatch typed actions without native window activation.
        Linux retains native focus for its existing popup input path.
        */
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(popup_bounds)),
            display_id,
            // The usage popup has an X11 owner (below), and an owned popup that takes focus on map
            // deactivates the main window, which dismisses it at once. It needs no focus: the
            // main window forwards its keys (`forward_account_usage_key`).
            focus: !cfg!(any(target_os = "macos", target_os = "windows"))
                && !matches!(kind, GpuiTitlebarPopupKind::AccountUsage(_)),
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            titlebar: None,
            // Without the app's class Omarchy's Hyprland lets clicks raise the main window over it
            // (CDXC:PlatformSupport 2026-11-17 on `gpui_platform_window_app_id`).
            app_id: crate::gpui_platform_window_app_id(),
            // CDXC:AgentProviders 2026-12-13 WHY:
            // The usage popup refits after it opens (its content and the "More model limits"
            // list), moving up as it grows to stay above its tile. X11 moves a popup only relative
            // to an explicit owner (`set_x11_frame_in_parent`); without one it only resized, so it
            // grew down over the tiles and off screen. Other dropdowns keep no owner, which keeps
            // their focus behaviour.
            #[cfg(target_os = "linux")]
            x11_parent: matches!(kind, GpuiTitlebarPopupKind::AccountUsage(_))
                .then_some(self.main_window_handle)
                .flatten(),
            // Under window glass the dropdown blurs what is behind it, rounded to its 8px panel.
            // A popover that fits itself opens without its glass and turns it on as it fades in,
            // once it has fitted itself to its content (`reveal_titlebar_popup`).
            window_background: if window_glass_active() && !kind.fits_itself_before_showing() {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Transparent
            },
            ..Default::default()
        };
        crate::crash_report::note_ui_open("titlebarPopup", &format!("{kind:?}"));
        let owner_window = self
            .main_window_handle
            .unwrap_or_else(|| gpui::Window::window_handle(window));
        let picks = self.titlebar_menu_picks(kind);
        match cx.open_window(options, {
            let content = content.clone();
            move |popup_window, cx| {
                // Every dropdown, the Share and Jobs popovers included, is rounded like the
                // menus' panel (`popup_menu_frame`).
                popup_window.set_background_corner_radius(px(POPUP_MENU_RADIUS));
                apply_frosted_menu_blur(popup_window);
                prepare_gpui_titlebar_popup_window_chrome(popup_window);
                // Popover panels fade in as they open; one that fits itself fades in once fitted
                // (CDXC:AppModal 2026-11-13 in popup_frame.rs). Menus open at once.
                if kind.is_panel() && !kind.fits_itself_before_showing() {
                    crate::app::window::popup_frame::fade_in_popup_window(
                        popup_window,
                        cx.reduce_motion(),
                    );
                }
                GpuiTitlebarPopupWindow::new(
                    main_app,
                    owner_window,
                    kind,
                    content,
                    picks,
                    popup_window,
                    cx,
                )
            }
        }) {
            Ok(popup_window) => Some(popup_window),
            Err(error) => {
                support_logs::append(
                    support_logs::GpuiSupportLog::HostLifecycle,
                    "gpui.titlebarPopup.openWindowError",
                    serde_json::json!({
                        "error": error.to_string(),
                        "kind": kind.diagnostic_label(),
                    }),
                );
                None
            }
        }
    }

    /// Marks unseen rows seen on every online computer when the bell's panel opens.
    fn mark_all_notifications_seen(&mut self, cx: &mut gpui::Context<Self>) {
        self.request_notification_feed_command(
            "markAllSeen",
            None,
            ghostex_gx_core::NotificationFeedTab::All,
            cx,
        );
    }

    /// Marks every unread row that was shown in the bell panel as read when the panel closes
    /// (except active approvals and rows the user explicitly marked unread while it was open).
    fn mark_shown_notifications_read(&mut self, cx: &mut gpui::Context<Self>) {
        let kept_unread = std::mem::take(&mut self.notifications_panel_kept_unread);
        self.notifications_panel_seen_attempted.clear();
        let mut by_machine: std::collections::BTreeMap<ghostex_gx_core::MachineId, Vec<String>> =
            std::collections::BTreeMap::new();
        let mut seen_rows: Vec<(ghostex_gx_core::MachineId, String, &'static str)> = Vec::new();
        for item in &mut self.notification_feed_state.items {
            if kept_unread.contains(&item.key()) {
                continue;
            }
            // Keep every shown row (including active approvals) marked seen optimistically before
            // the popup closes so the bell badge never flashes back on the close frame.
            item.seen = true;
            if !item.read {
                seen_rows.push((item.machine.clone(), item.id.clone(), item.kind.wire_name()));
                if !item.awaiting_approval {
                    item.read = true;
                    by_machine
                        .entry(item.machine.clone())
                        .or_default()
                        .push(item.id.clone());
                }
            }
        }
        for (machine, id, kind) in seen_rows {
            self.gx_store_mark_notification_item_seen(&machine, id, kind);
        }
        self.notification_feed_state.recount_from_items();
        if by_machine.is_empty() {
            return;
        }
        self.gx_store_mark_shown_notifications_read(by_machine, cx);
    }

    /// Shows the held popover `kind` once it has fitted itself: its glass and fade, on the next
    /// frame of the popover's own window. The window is found by the app's own handle to it, never
    /// by a window a callback was handed (CDXC:AgentProviders 2026-11-11 in
    /// GpuiAppToastWindowChrome.m: the main window faded instead).
    pub(crate) fn reveal_titlebar_popup(
        &mut self,
        kind: GpuiTitlebarPopupKind,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self
            .titlebar_popup_menu
            .as_ref()
            .is_some_and(|state| state.kind == kind)
        {
            return;
        }
        if self.reveal_titlebar_popup_in_window(kind, cx) {
            return;
        }
        let (Some(popup), Some(main)) = (self.titlebar_popup_window, self.main_window_handle)
        else {
            return;
        };
        if gpui::AnyWindowHandle::from(popup) == main {
            return;
        }
        let _ = gpui::AnyWindowHandle::from(popup).update(cx, |_, window, _| {
            window.on_next_frame(|window, cx| {
                crate::app::window::popup_frame::reveal_popup_window(window, cx.reduce_motion());
            });
        });
    }

    pub(crate) fn cancel_gpui_titlebar_popup(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(popup) = self.titlebar_popup_window
            && popup
                .update(cx, |popup, window, cx| {
                    popup.dismiss_account_reset_menu(window, cx)
                })
                .unwrap_or(false)
        {
            return;
        }
        if let Some(view) = self.in_window_popup_view()
            && view.update(cx, |popup, cx| popup.dismiss_account_reset_menu(window, cx))
        {
            return;
        }
        self.close_gpui_titlebar_popup(None, window, cx);
    }

    /// Opens a dropdown that was asked for before its trigger had painted, now that the trigger at
    /// `trigger_bounds` has painted. `kinds` are the dropdowns this trigger anchors. Runs deferred
    /// from the trigger's prepaint, outside the paint.
    pub(crate) fn open_pending_titlebar_popup(
        app: gpui::WeakEntity<Self>,
        kinds: &[GpuiTitlebarPopupKind],
        trigger_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let Some(entity) = app.upgrade() else {
            return;
        };
        let Some(kind) = entity
            .read(cx)
            .pending_titlebar_popup_open
            .filter(|kind| kinds.contains(kind))
        else {
            return;
        };
        window.defer(cx, move |window, cx| {
            entity.update(cx, |app, cx| {
                if app.pending_titlebar_popup_open == Some(kind) {
                    app.set_gpui_titlebar_popup_open(kind, true, Some(trigger_bounds), window, cx);
                }
            });
        });
    }

    /// Gives an open Notifications dropdown the size and place it would open with now: the zoom
    /// keys and Settings' Scale change both while it is open. Called as the window draws.
    pub(crate) fn fit_open_notifications_dropdown(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let kind = GpuiTitlebarPopupKind::Notifications;
        let scale = crate::app::native_chat::zoom::chat_scale();
        let bell = self.titlebar_notification_bell_bounds.get();
        let Some(state) = self
            .titlebar_popup_menu
            .as_mut()
            .filter(|state| state.kind == kind)
        else {
            self.notifications_dropdown_fitted = None;
            return;
        };
        // The bell it hangs from grows with the sidebar.
        if let Some(bell) = bell.filter(|bell| bell.intersects(&state.trigger_bounds)) {
            state.trigger_bounds = bell;
        }
        let trigger_bounds = state.trigger_bounds;
        let now = (scale, trigger_bounds);
        let before = self.notifications_dropdown_fitted.replace(now);
        if before.is_none_or(|before| before == now) {
            return;
        }
        let bounds = titlebar_popup_window_bounds_for_trigger_bounds(
            kind,
            trigger_bounds,
            self.titlebar_popup_content_height(kind),
            titlebar_popup_menu_width(kind),
            window,
        );
        let place = Bounds::new(bounds.origin - window.bounds().origin, bounds.size);
        if self.place_titlebar_popup_in_window(kind, place, cx) {
            return;
        }
        if let Some(popup) = self.titlebar_popup_window {
            cx.defer(move |cx| {
                let _ = popup.update(cx, |_, popup, _| popup.resize(bounds.size));
            });
        }
    }

    pub(crate) fn close_gpui_titlebar_popup(
        &mut self,
        kind: Option<GpuiTitlebarPopupKind>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if kind.is_none_or(|kind| self.pending_titlebar_popup_open == Some(kind)) {
            self.pending_titlebar_popup_open = None;
        }
        let should_close = self
            .titlebar_popup_menu
            .as_ref()
            .is_some_and(|state| kind.is_none_or(|kind| state.kind == kind));
        if !should_close {
            return;
        }

        if self
            .titlebar_popup_menu
            .as_ref()
            .is_some_and(|state| matches!(state.kind, GpuiTitlebarPopupKind::AccountUsage(_)))
        {
            self.restore_account_usage_keyboard_focus();
        }

        if self
            .titlebar_popup_menu
            .as_ref()
            .is_some_and(|state| state.kind == GpuiTitlebarPopupKind::Notifications)
        {
            self.mark_shown_notifications_read(cx);
        }
        let closing_resources = self
            .titlebar_popup_menu
            .as_ref()
            .is_some_and(|state| state.kind == GpuiTitlebarPopupKind::Resources);
        self.context_menu = None;
        self.titlebar_popup_menu = None;
        self.close_titlebar_popup_in_window(window, cx);
        if closing_resources {
            self.resources_popup_machine_id = None;
        }
        if let Some(popup_window) = self.titlebar_popup_window.take() {
            let popup_window = gpui::AnyWindowHandle::from(popup_window);
            let _ = popup_window.update(cx, |_, popup_window, _| {
                popup_window.remove_window();
            });
        }
        if self
            .titlebar_dropdown_focus_handle
            .contains_focused(window, cx)
            && let Some(previous_focus_handle) = self.titlebar_dropdown_previous_focus_handle.take()
        {
            previous_focus_handle.focus(window, cx);
        } else {
            self.titlebar_dropdown_previous_focus_handle = None;
        }
        cx.notify();
    }

    pub(crate) fn clear_gpui_titlebar_popup_from_window(
        &mut self,
        kind: GpuiTitlebarPopupKind,
        cx: &mut gpui::Context<Self>,
    ) {
        let should_clear = self
            .titlebar_popup_menu
            .as_ref()
            .is_some_and(|state| state.kind == kind);
        if should_clear {
            if matches!(kind, GpuiTitlebarPopupKind::AccountUsage(_)) {
                self.restore_account_usage_keyboard_focus();
            }
            if kind == GpuiTitlebarPopupKind::Notifications {
                self.mark_shown_notifications_read(cx);
            }
            self.context_menu = None;
            self.titlebar_popup_menu = None;
            self.titlebar_popup_window = None;
            if kind == GpuiTitlebarPopupKind::Resources {
                self.resources_popup_machine_id = None;
            }
            self.titlebar_dropdown_previous_focus_handle = None;
            // A dropdown drawn inside the window that closed itself gave the keyboard back on its
            // own way out (`close_titlebar_popup_window`); one a panel's row closed goes here.
            self.drop_titlebar_popup_in_window(cx);
            if kind == GpuiTitlebarPopupKind::Notifications {
                self.apply_app_icon_badge();
            }
            cx.notify();
        }
    }

    /// CDXC:Git 2026-09-23 WHY:
    /// The Git dropdown is a separate native window. Notifying the main window leaves its menu frozen at the loading snapshot until it is reopened.
    pub(crate) fn refresh_open_git_popup(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.refresh_header_more_commit_row(window, cx);
        self.refresh_island_button_menu(cx);
        if !self.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Git) {
            return;
        }
        let content_height = self.titlebar_git_popup_content_height()
            + self.header_menu_unpin_rows_height(GpuiTitlebarPopupKind::Git);
        self.rebuild_open_titlebar_menu(
            content_height,
            true,
            |app, menu, width, max_height, scrollable| {
                app.header_menu_unpin_rows(
                    GpuiTitlebarPopupKind::Git,
                    app.build_gpui_titlebar_git_popup_menu(menu, width, max_height, scrollable),
                )
            },
            window,
            cx,
        );
    }

    pub(crate) fn build_gpui_titlebar_popup_content(
        &self,
        kind: GpuiTitlebarPopupKind,
        main_app: gpui::WeakEntity<GhostexGpuiApp>,
        menu_width: f32,
        menu_max_height: f32,
        menu_scrollable: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> GpuiTitlebarPopupContent {
        let _profile = crate::profiling::span(crate::profiling::Metric::PopupBuild);
        match kind {
            GpuiTitlebarPopupKind::ContextMenu => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    self.context_menu
                        .as_ref()
                        .expect("context menu supplied before opening")
                        .build(menu, menu_width, menu_max_height, menu_scrollable)
                }))
            }
            GpuiTitlebarPopupKind::BrowserActions(pane_id) => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    self.build_gpui_browser_actions_popup_menu(
                        menu,
                        pane_id,
                        menu_width,
                        menu_max_height,
                        menu_scrollable,
                    )
                }))
            }
            GpuiTitlebarPopupKind::BrowserDeviceView(pane_id) => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    self.build_gpui_browser_device_view_popup_menu(
                        menu,
                        pane_id,
                        menu_width,
                        menu_max_height,
                        menu_scrollable,
                    )
                }))
            }
            GpuiTitlebarPopupKind::AccountUsage(id) => {
                let account = crate::app::titlebar::account_usage::usage_popup_account(
                    &self.titlebar_accounts,
                    id.as_str(),
                )
                .expect("account checked before opening usage popup");
                let fold_duration = self.native_sidebar_fold_duration();
                GpuiTitlebarPopupContent::AccountUsage(cx.new(|cx| {
                    crate::app::window::account_usage::AccountUsagePanel::new(
                        main_app,
                        id,
                        account,
                        fold_duration,
                        cx,
                    )
                }))
            }
            GpuiTitlebarPopupKind::Jobs => {
                let rows = self.background_jobs.rows();
                GpuiTitlebarPopupContent::Jobs(cx.new(|_| {
                    crate::app::window::jobs_popover::JobsPopoverPanel::new(main_app.clone(), rows)
                }))
            }
            GpuiTitlebarPopupKind::CollabShare => {
                let key = crate::app::render::workarea_header::share_button::share_target()
                    .expect("chat chosen before opening its Share popover");
                GpuiTitlebarPopupContent::CollabShare(cx.new(|cx| {
                    crate::app::window::collab_share::CollabSharePanel::new(
                        key,
                        main_app.clone(),
                        cx,
                    )
                }))
            }
            GpuiTitlebarPopupKind::RemoteSites => {
                GpuiTitlebarPopupContent::RemoteSites(cx.new(|cx| {
                    crate::app::window::remote_sites::RemoteSitesPanel::new(main_app, cx)
                }))
            }
            GpuiTitlebarPopupKind::SessionLinks => {
                let key = self
                    .native_sidebar
                    .links_list_session
                    .clone()
                    .expect("session chosen before opening its links list");
                let links = self.session_links_of(&key);
                let merged = self.merged_worktrees_of(&key);
                // The dropdown follows what the list shows, up to half the window like the card.
                let max_height = crate::app::native_sidebar::links_list::session_links_max_height(
                    window.bounds().size.height.as_f32(),
                )
                .min((window.bounds().size.height.as_f32() - 28.0).max(180.0));
                GpuiTitlebarPopupContent::SessionLinks(cx.new(|cx| {
                    crate::app::native_sidebar::links_list::SessionLinksList::new(
                        main_app,
                        key,
                        crate::app::native_sidebar::links_list::SessionLinksListHost::Dropdown,
                        links,
                        merged,
                        max_height,
                        cx,
                    )
                }))
            }
            GpuiTitlebarPopupKind::Actions => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    self.header_menu_unpin_rows(
                        GpuiTitlebarPopupKind::Actions,
                        self.build_gpui_titlebar_actions_popup_menu(
                            menu,
                            menu_width,
                            menu_max_height,
                            menu_scrollable,
                        ),
                    )
                }))
            }
            GpuiTitlebarPopupKind::Git => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    self.header_menu_unpin_rows(
                        GpuiTitlebarPopupKind::Git,
                        self.build_gpui_titlebar_git_popup_menu(
                            menu,
                            menu_width,
                            menu_max_height,
                            menu_scrollable,
                        ),
                    )
                }))
            }
            GpuiTitlebarPopupKind::Updates => {
                let items = self.updates_badge_items();
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, move |menu, _, _| {
                    super::updates_menu::build_gpui_titlebar_updates_popup_menu(
                        menu,
                        &items,
                        menu_width,
                        menu_max_height,
                        menu_scrollable,
                    )
                }))
            }
            GpuiTitlebarPopupKind::Help => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    super::help_menu::build_gpui_titlebar_help_popup_menu(
                        menu,
                        menu_width,
                        menu_max_height,
                        menu_scrollable,
                    )
                }))
            }
            GpuiTitlebarPopupKind::OpenTargets => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    self.header_menu_unpin_rows(
                        GpuiTitlebarPopupKind::OpenTargets,
                        self.build_gpui_open_targets_popup_menu(
                            menu,
                            menu_width,
                            menu_max_height,
                            menu_scrollable,
                        ),
                    )
                }))
            }
            GpuiTitlebarPopupKind::Resources => {
                let (machine_id, computer_name, target) = self.resolve_resources_popup_target();
                GpuiTitlebarPopupContent::Reading(cx.new(|cx| {
                    GpuiTitlebarReadingPanel::resources(
                        main_app,
                        machine_id,
                        computer_name,
                        target,
                        cx,
                    )
                }))
            }
            GpuiTitlebarPopupKind::Notifications => {
                let feed = self.notification_feed_for_panel(self.notification_feed_state.clone());
                GpuiTitlebarPopupContent::Reading(
                    cx.new(|cx| GpuiTitlebarReadingPanel::notifications(main_app, feed, cx)),
                )
            }
            GpuiTitlebarPopupKind::Broadcast => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    super::broadcast_menu::build_gpui_titlebar_broadcast_popup_menu(
                        menu,
                        menu_width,
                        menu_max_height,
                        menu_scrollable,
                    )
                }))
            }
            GpuiTitlebarPopupKind::HeaderMore => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    self.build_gpui_header_more_popup_menu(
                        menu,
                        menu_width,
                        menu_max_height,
                        menu_scrollable,
                    )
                }))
            }
            GpuiTitlebarPopupKind::Extensions => {
                GpuiTitlebarPopupContent::Menu(PopupMenu::build(window, cx, |menu, _, _| {
                    self.build_gpui_titlebar_extensions_popup_menu(
                        menu,
                        menu_width,
                        menu_max_height,
                        menu_scrollable,
                    )
                }))
            }
        }
    }
}
