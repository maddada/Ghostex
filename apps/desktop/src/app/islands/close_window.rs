//! "Close the whole window?": what the window's own X asks in Flow while panes are open, so a click
//! meant for the pane's X costs nothing. "Close pane" is the button Enter presses.
//!
//! CDXC:Islands 2026-12-28 DECISION:
//! User, on the page "Window buttons and pane buttons": "B + C", where C is "Own corner, and it asks": "the X asks while panes are open. Enter closes only the pane", with "Ask before closing the window" as its setting, on at first, and Don't ask again in the question. Only the X button asks: Alt+F4, the taskbar and a desktop's own key close at once, for whoever uses those means the window.

use ghostex_gx_core::CloseConfirmation;
use ghostex_islands_core::Action;
use ghostex_settings_catalog::FLOW_ASK_BEFORE_WINDOW_CLOSE;
use gpui::{AnyWindowHandle, AppContext as _, Context, Window};
use serde_json::Value;

use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::{
    CLOSE_SESSIONS_CONFIRM_MODAL_INITIAL_HEIGHT, CLOSE_SESSIONS_CONFIRM_MODAL_WIDTH,
    CloseSessionsConfirmModalCommand as Answer, GpuiCloseSessionsConfirmModalWindow,
};
use crate::shared_settings;

fn switched_on() -> bool {
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    settings
        .object()
        .get(FLOW_ASK_BEFORE_WINDOW_CLOSE)
        .and_then(Value::as_bool)
        != Some(false)
}

impl GhostexGpuiApp {
    /// The window's X was pressed. Returns whether it asks now, so the window stays until there is
    /// an answer. It doesn't where no pane is in sight to have been meant (nothing open, the Inbox),
    /// nor where closing has a question of its own to ask, about what would be lost.
    pub(super) fn islands_ask_before_window_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !switched_on() || self.islands_covered() || self.workspace_window_close_loses(window) {
            return false;
        }
        let Some((panes, close)) = self.islands_stage_if_drawn().and_then(|stage| {
            let lanes = &stage.read(cx).scene.lanes;
            let pane = lanes.current()?.focused()?;
            // What the pane's own X does.
            let close = Action::CloseTab(pane.id, pane.tab().id);
            // Those of every project go with the window.
            Some((lanes.all().flat_map(|lane| lane.tiles()).count(), close))
        }) else {
            return false;
        };
        let count = panes.to_string();
        let open = match panes {
            1 => ghostex_i18n::tr("1 pane is open.").to_string(),
            _ => ghostex_i18n::tr_args("{count} panes are open.", &[("count", &count)]),
        };
        let after = ghostex_i18n::tr(
            "Your chats keep running, and the panes are back when you open Ghostex again.",
        );
        let question = CloseConfirmation {
            title: ghostex_i18n::tr("Close the whole window?").to_string(),
            message: format!("{open} {after}"),
            confirm_label: ghostex_i18n::tr("Close pane").to_string(),
        };
        let handle = Window::window_handle(window);
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, move |app, answer, cx| {
            app.release_native_app_modal_window(GpuiAppModalKind::CloseSessionsConfirm, cx);
            app.islands_answer_window_close(answer, close, handle, cx);
        });
        self.open_native_app_modal(
            GpuiAppModalKind::CloseSessionsConfirm,
            CLOSE_SESSIONS_CONFIRM_MODAL_WIDTH,
            CLOSE_SESSIONS_CONFIRM_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                let never = ghostex_i18n::tr("Don't ask again").to_string();
                cx.new(|cx| {
                    GpuiCloseSessionsConfirmModalWindow::with_options(
                        palette,
                        host,
                        question,
                        Some((never, false)),
                        true,
                        window,
                        cx,
                    )
                    .other_label("Close window")
                })
            },
            cx,
        );
        self.native_app_modal_kind() == Some(GpuiAppModalKind::CloseSessionsConfirm)
    }

    fn islands_answer_window_close(
        &mut self,
        answer: Answer,
        pane: Action,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let (Answer::Close { checkbox_checked } | Answer::Other { checkbox_checked }) = answer
        else {
            return;
        };
        if checkbox_checked {
            let patch = serde_json::json!({ FLOW_ASK_BEFORE_WINDOW_CLOSE: false });
            self.handle_gpui_app_modal_update_settings_patch_message(
                &serde_json::json!({ "patch": patch, "source": "flow:closeWindow" }),
                cx,
            );
        }
        if matches!(answer, Answer::Close { .. }) {
            self.islands_close(pane, "tabCloseButton", cx);
            return;
        }
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let closes =
                    app.update(cx, |app, cx| app.workspace_window_should_close(window, cx));
                if closes.unwrap_or(true) {
                    window.remove_window();
                }
            });
        });
    }
}
