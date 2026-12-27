//! Asks before a close that would stop a coordinator or a busy agent, then runs the same close;
//! the sidebar's other confirmations ask through the same dialog (`gx_store_confirm_in_app`).
//! Which closes ask and what they say is gx-core's `close_confirmation`; this file holds the close
//! while the question is open. The desktop and the GPUI web build compile it.
//!
//! SEE-ALSO: packages/gx-core/src/sidebar_actions/close_confirm.rs (the DECISION and the rule),
//! apps/desktop/src/app/window/close_sessions_confirm_modal.rs (the dialog),
//! apps/desktop/src/app/focus/agents_tab_actions.rs (the tab closes and Cmd+W that ask through it).

use ghostex_gx_core::{
    CONFIRM_SESSION_CLOSE_SETTING_KEY, CloseConfirmMode, CloseConfirmation, SessionKey,
    close_confirmation_for, sidebar_close_targets,
};
use gpui::AppContext;
use serde_json::Value;

use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::{
    CLOSE_SESSIONS_CONFIRM_MODAL_INITIAL_HEIGHT, CLOSE_SESSIONS_CONFIRM_MODAL_WIDTH,
    CloseSessionsConfirmModalCommand, GpuiCloseSessionsConfirmModalWindow,
};

/// The close a confirmation holds until it is answered.
pub(crate) type PendingSessionClose =
    Box<dyn FnOnce(&mut GhostexGpuiApp, &mut gpui::Context<GhostexGpuiApp>)>;

/// Confirm before closing a session, as saved (Smart when unset).
pub(crate) fn close_confirm_mode() -> CloseConfirmMode {
    CloseConfirmMode::from_setting(
        crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get(CONFIRM_SESSION_CLOSE_SETTING_KEY)
            .and_then(Value::as_str),
    )
}

/// A confirmation callback that also receives the optional checkbox's final checked state.
pub(crate) type PendingSessionConfirmWithCheckbox =
    Box<dyn FnOnce(&mut GhostexGpuiApp, bool, &mut gpui::Context<GhostexGpuiApp>)>;

impl GhostexGpuiApp {
    /// Asks first when closing `sessions` would stop a coordinator or a busy agent (or any
    /// session, or none, as Confirm before closing a session says): opens the question, keeps
    /// `close` for its Close button, and answers true, so the caller stops. Answers false (run the
    /// close now) when nothing asks, or when this is the confirmed close running.
    pub(crate) fn gx_store_ask_before_close(
        &mut self,
        sessions: &[SessionKey],
        close: PendingSessionClose,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.gx_store.session_close_confirmed {
            return false;
        }
        let mode = close_confirm_mode();
        let Some(confirmation) = close_confirmation_for(&self.gx_store.core, sessions, mode) else {
            return false;
        };
        self.gx_store_confirm_in_app(confirmation, close, cx);
        true
    }

    /// Asks `confirmation` in Ghostex's own dialog (Cancel and a red confirm button) and runs
    /// `action` on its confirm. Nothing runs when the dialog cannot open.
    ///
    /// CDXC:ContextMenus 2026-11-18 DECISION:
    /// User, of the sidebar's Close Group question drawn as a macOS alert: "it should use a ghostex
    /// one instead that looks like the other dialogs we have". The sidebar's confirmations (Remove
    /// GBot, Destroy Box) ask through the dialog a busy close already uses, not `window.prompt`.
    /// Close Group and Remove Department ask "Are you sure?" in their menu row instead since
    /// 2026-12-06 (CDXC:ContextMenus 2026-12-07 in gx-core confirm_in_place.rs, CDXC:GBots
    /// 2026-12-06 in native_sidebar/gbots_departments.rs).
    pub(crate) fn gx_store_confirm_in_app(
        &mut self,
        confirmation: CloseConfirmation,
        action: PendingSessionClose,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_confirm_in_app_or(confirmation, "Cancel", action, cx);
    }

    /// [`Self::gx_store_confirm_in_app`] with its own words on the button that changes nothing.
    pub(crate) fn gx_store_confirm_in_app_or(
        &mut self,
        confirmation: CloseConfirmation,
        cancel_label: &'static str,
        action: PendingSessionClose,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store.pending_session_confirm_checkbox = None;
        self.gx_store.pending_session_close = Some(action);
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, |app, command, cx| {
            app.gx_store_answer_close_confirmation(command, cx);
        });
        self.open_native_app_modal(
            GpuiAppModalKind::CloseSessionsConfirm,
            CLOSE_SESSIONS_CONFIRM_MODAL_WIDTH,
            CLOSE_SESSIONS_CONFIRM_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| {
                    GpuiCloseSessionsConfirmModalWindow::new(
                        palette,
                        host,
                        confirmation,
                        window,
                        cx,
                    )
                    .cancel_label(cancel_label)
                })
            },
            cx,
        );
        if self.native_app_modal_kind() != Some(GpuiAppModalKind::CloseSessionsConfirm) {
            // The dialog could not open: nothing closes rather than closing without asking.
            self.gx_store.pending_session_close = None;
        }
    }

    /// Asks `confirmation` with an optional checkbox row (e.g. Q4769 "Use Native for new chats
    /// with <agent>") and a primary or danger confirm button, handing the checkbox state to
    /// `action` on confirm.
    pub(crate) fn gx_store_confirm_with_checkbox(
        &mut self,
        confirmation: CloseConfirmation,
        checkbox: Option<(String, bool)>,
        primary_tone: bool,
        action: PendingSessionConfirmWithCheckbox,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store.pending_session_close = None;
        self.gx_store.pending_session_confirm_checkbox = Some(action);
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, |app, command, cx| {
            app.gx_store_answer_close_confirmation(command, cx);
        });
        self.open_native_app_modal(
            GpuiAppModalKind::CloseSessionsConfirm,
            CLOSE_SESSIONS_CONFIRM_MODAL_WIDTH,
            CLOSE_SESSIONS_CONFIRM_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| {
                    GpuiCloseSessionsConfirmModalWindow::with_options(
                        palette,
                        host,
                        confirmation,
                        checkbox,
                        primary_tone,
                        window,
                        cx,
                    )
                })
            },
            cx,
        );
        if self.native_app_modal_kind() != Some(GpuiAppModalKind::CloseSessionsConfirm) {
            self.gx_store.pending_session_confirm_checkbox = None;
        }
    }

    /// The sidebar's doors: a row's Close button, middle click and menu item, a multi-selection's
    /// Close, a project's Close Inactive, and a menu batch of them. True when it asked.
    pub(crate) fn gx_store_ask_before_sidebar_close(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        // A menu row that already asked "Are you sure?" in its place (gx-core
        // confirm_in_place.rs) does not ask again.
        if command[ghostex_gx_core::confirm_in_place::CONFIRMED_IN_PLACE] == true {
            return false;
        }
        let sessions = sidebar_close_targets(&self.gx_store.core, command);
        if sessions.is_empty() {
            return false;
        }
        let command = command.clone();
        self.gx_store_ask_before_close(
            &sessions,
            Box::new(move |app, cx| app.dispatch_native_sidebar_ui(command, cx)),
            cx,
        )
    }

    fn gx_store_answer_close_confirmation(
        &mut self,
        command: CloseSessionsConfirmModalCommand,
        cx: &mut gpui::Context<Self>,
    ) {
        self.release_native_app_modal_window(GpuiAppModalKind::CloseSessionsConfirm, cx);
        let pending_close = self.gx_store.pending_session_close.take();
        let pending_checkbox = self.gx_store.pending_session_confirm_checkbox.take();
        if let CloseSessionsConfirmModalCommand::Close { checkbox_checked } = command {
            if let Some(close) = pending_close {
                self.gx_store.session_close_confirmed = true;
                close(self, cx);
                self.gx_store.session_close_confirmed = false;
            } else if let Some(confirm) = pending_checkbox {
                confirm(self, checkbox_checked, cx);
            }
        }
        cx.notify();
    }
}
