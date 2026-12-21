//! The page's "Meet Coordinators v2" modal opened from a v1 coordinator's "Coordinator v2 is out!"
//! chip, with "Migrate to Coordinator v2" running the chat's `convertCoordinatorToV2` (the
//! desktop's session_chat/coordinator_v2_upgrade.rs; CDXC:Coordinators 2026-12-09 in
//! native_chat/coordinator_v2_chip.rs).

use std::rc::Rc;

use ghostex_gx_core::SessionKey;
use gpui::{AppContext as _, Context};
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::{
    COORDINATORS_V2_INTRO_MODAL_INITIAL_HEIGHT, COORDINATORS_V2_INTRO_MODAL_WIDTH,
    CoordinatorsV2IntroCommand, CoordinatorsV2IntroHost, CoordinatorsV2IntroModalConfig,
    CoordinatorsV2UpgradeOffer, GpuiCoordinatorsV2IntroModalWindow,
};

impl GhostexGpuiApp {
    pub(crate) fn web_open_coordinator_v2_upgrade_modal(
        &mut self,
        session: SessionKey,
        busy_note: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let config = CoordinatorsV2IntroModalConfig {
            palette: self.gpui_native_dialog_palette(),
        };
        let host: CoordinatorsV2IntroHost =
            self.native_app_modal_host(cx, |app, command, cx| match command {
                CoordinatorsV2IntroCommand::LookAtNumbers => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    cx.spawn(async move |this, cx| {
                        let result = crate::app::gx_store::gx_rpc(
                            None,
                            "/api/openCoordinatorsV2NumbersPage",
                            json!({}),
                        )
                        .await;
                        let _ = this.update(cx, |app, cx| match result {
                            Ok(value) => {
                                if let Some(url) = value["url"].as_str().filter(|u| !u.is_empty())
                                    && let Some(win) = web_sys::window()
                                {
                                    let _ = win.open_with_url_and_target(url, "_blank");
                                }
                            }
                            Err(err) => app.dispatch_gpui_app_modal_toast(
                                "error",
                                "Could not open numbers page",
                                &err.message,
                                cx,
                            ),
                        });
                    })
                    .detach();
                }
                CoordinatorsV2IntroCommand::Dismiss => {
                    app.release_native_app_modal_window(GpuiAppModalKind::CoordinatorsV2Intro, cx);
                    cx.notify();
                }
            });
        let main_app = cx.weak_entity();
        let on_upgrade: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx| {
            let main_app = main_app.clone();
            let session = session.clone();
            cx.defer(move |cx| {
                let _ = main_app.update(cx, |app, cx| {
                    app.web_chat_host_action(
                        &session,
                        &json!({ "action": "convertCoordinatorToV2" }),
                        cx,
                    );
                });
            });
        });
        let offer = CoordinatorsV2UpgradeOffer {
            busy_note,
            on_upgrade,
        };
        self.open_native_app_modal(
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
    }
}
