//! A v1 coordinator's move to Coordinator v2 from its chat: the "Meet Coordinators v2" modal its
//! "Coordinator v2 is out!" chip opens (native_chat/coordinator_v2_chip.rs), and the one-step
//! upgrade that modal's "Migrate to Coordinator v2" button and the "Queued for v2" chip run.

use std::rc::Rc;

use gpui::AppContext as _;

use crate::app::core::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::app_modal_kind::*;
use crate::app::window::{
    COORDINATORS_V2_INTRO_MODAL_INITIAL_HEIGHT, COORDINATORS_V2_INTRO_MODAL_WIDTH,
    CoordinatorsV2IntroCommand, CoordinatorsV2IntroHost, CoordinatorsV2IntroModalConfig,
    CoordinatorsV2UpgradeOffer, GpuiCoordinatorsV2IntroModalWindow,
};

impl GhostexGpuiApp {
    /// Opens "Meet Coordinators v2" with the migrate button for this chat's coordinator.
    pub(crate) fn open_coordinator_v2_upgrade_modal(
        &mut self,
        session_id: TerminalSessionId,
        busy_note: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let config = CoordinatorsV2IntroModalConfig {
            palette: self.gpui_native_dialog_palette(),
        };
        let host: CoordinatorsV2IntroHost =
            self.native_app_modal_host(cx, |app, command, cx| match command {
                CoordinatorsV2IntroCommand::LookAtNumbers => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    app.open_coordinators_v2_numbers_page(cx);
                }
                CoordinatorsV2IntroCommand::Dismiss => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    cx.notify();
                }
            });
        let main_app = cx.weak_entity();
        let on_upgrade: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx| {
            let main_app = main_app.clone();
            cx.defer(move |cx| {
                let _ = main_app.update(cx, |app, cx| {
                    app.convert_coordinator_to_v2(session_id, false, cx);
                });
            });
        });
        let offer = CoordinatorsV2UpgradeOffer {
            busy_note,
            on_upgrade,
        };
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                app.open_native_app_modal(
                    GpuiAppModalKind::CoordinatorsV2Intro,
                    COORDINATORS_V2_INTRO_MODAL_WIDTH,
                    COORDINATORS_V2_INTRO_MODAL_INITIAL_HEIGHT,
                    move |window, cx| {
                        cx.new(|cx| {
                            GpuiCoordinatorsV2IntroModalWindow::new(config, host, window, cx)
                                .with_upgrade(offer)
                        })
                    },
                    cx,
                );
            });
        });
    }

    /// The one-step v1 to v2 upgrade (or, with `cancel`, dropping a queued one) for this chat's
    /// coordinator, local or on a connected computer.
    pub(crate) fn convert_coordinator_to_v2(
        &mut self,
        session_id: TerminalSessionId,
        cancel: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let request = if let Some(key) = self.agents_chat_local_key_for_session(session_id) {
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
                "cancel": cancel,
            });
            cx.background_executor().spawn(async move {
                gpui_gxserver_rpc_result(
                    "/api/convertCoordinatorToV2",
                    &params,
                    std::time::Duration::from_secs(30),
                )
            })
        } else if let Some(key) = self.agents_chat_remote_key_for_session(session_id)
            && let Some(target) = self.gpui_remote_gxserver_request_target(&key.remote_machine_id)
        {
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
                "cancel": cancel,
            });
            cx.background_executor().spawn(async move {
                gpui_remote_gxserver_rpc_result(
                    &target,
                    "/api/convertCoordinatorToV2",
                    &params,
                    std::time::Duration::from_secs(30),
                )
            })
        } else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |app, cx| match result {
                Ok(value) => match value.get("status").and_then(serde_json::Value::as_str) {
                    Some("converted") | Some("alreadyConverted") => {
                        let new_pid = value
                            .get("newProjectId")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default();
                        let new_sid = value
                            .get("newSessionId")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default();
                        app.dispatch_gpui_workspace_action_toast(
                            "info",
                            "Coordinator v2 ready",
                            "Open work moved without v1 instructions. Your old v1 stays open as a silenced backup and forwards new work here.",
                            cx,
                        );
                        if !new_pid.is_empty() && !new_sid.is_empty() {
                            app.select_session_chat_fork_branch(
                                session_id,
                                &serde_json::json!({
                                    "projectId": new_pid,
                                    "sessionId": new_sid,
                                }),
                                cx,
                            );
                        }
                    }
                    Some("queued") => {
                        let busy_threads = value
                            .get("busyThreadCount")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0);
                        let busy_coord = value
                            .get("busyCoordinator")
                            .and_then(serde_json::Value::as_bool)
                            == Some(true);
                        let detail = match (busy_coord, busy_threads) {
                            (true, 0) => "Will upgrade to v2 as soon as this coordinator goes idle. Click Queued for v2 to cancel.".to_string(),
                            (false, 1) => "Waiting for 1 active helper to go idle before upgrading to v2. Click Queued for v2 to cancel.".to_string(),
                            (false, n) => format!("Waiting for {n} active helpers to go idle before upgrading to v2. Click Queued for v2 to cancel."),
                            (true, 1) => "Waiting for this coordinator and 1 active helper to go idle. Click Queued for v2 to cancel.".to_string(),
                            (true, n) => format!("Waiting for this coordinator and {n} active helpers to go idle. Click Queued for v2 to cancel."),
                        };
                        app.dispatch_gpui_workspace_action_toast(
                            "info",
                            "Upgrade to v2 queued",
                            &detail,
                            cx,
                        );
                    }
                    Some("cancelled") => {
                        app.dispatch_gpui_workspace_action_toast(
                            "info",
                            "Upgrade to v2 cancelled",
                            "This coordinator stays on v1.",
                            cx,
                        );
                    }
                    _ => {}
                },
                Err(error) => {
                    app.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Could not upgrade to v2",
                        &error,
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}
