//! The panel's side of the Cua driver notice: asks gxserver whether this computer's Cua driver is
//! behind when Freefall comes on, and sends Update, Try again, Not now and Done
//! (server/src/freefall/cua_driver.rs holds the rules and runs the update).

use std::time::Duration;

use ghostex_gx_protocol::freefall::FreefallCuaDriver;
use serde_json::Value;

use super::{READ_TIMEOUT, client_params};
use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_gxserver_rpc_result;
use crate::app::window::settings_modal::tabs::freefall::CuaDriverNotice;

/// gxserver asks the driver for its version and the newest one, which can wait on the network.
const CHECK_TIMEOUT: Duration = Duration::from_secs(45);
/// How often an update in progress is read.
const UPDATE_POLL: Duration = Duration::from_millis(1200);

impl GhostexGpuiApp {
    /// Looks for a newer Cua driver; gxserver keeps its answer for a few hours.
    pub(super) fn check_cua_driver(&mut self, cx: &mut gpui::Context<Self>) {
        if self.freefall.cua_driver_shared.is_none() {
            self.freefall.cua_driver_shared =
                Some(cx.observe_global::<CuaDriverNotice>(|_, cx| cx.notify()));
        }
        self.send_cua_driver_command("checkCuaDriver", CHECK_TIMEOUT, cx);
    }

    pub(crate) fn update_cua_driver(&mut self, cx: &mut gpui::Context<Self>) {
        self.send_cua_driver_command("updateCuaDriver", READ_TIMEOUT, cx);
    }

    /// Not now, or Done on a finished update.
    pub(crate) fn dismiss_cua_driver(&mut self, cx: &mut gpui::Context<Self>) {
        CuaDriverNotice::set(None, cx);
        self.send_cua_driver_command("dismissCuaDriver", READ_TIMEOUT, cx);
    }

    fn send_cua_driver_command(
        &mut self,
        action: &'static str,
        timeout: Duration,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut params = client_params();
        if let Some(params) = params.as_object_mut() {
            params.insert("action".into(), Value::from(action));
        }
        self.read_cua_driver("/api/freefallCommand", params, timeout, cx);
    }

    fn read_cua_driver(
        &mut self,
        endpoint: &'static str,
        params: Value,
        timeout: Duration,
        cx: &mut gpui::Context<Self>,
    ) {
        let background = cx.background_executor().clone();
        cx.spawn(async move |app, cx| {
            let answer = background
                .spawn(async move { gpui_gxserver_rpc_result(endpoint, &params, timeout) })
                .await;
            let updating = app
                .update(cx, |_, cx| {
                    if let Ok(state) = answer {
                        CuaDriverNotice::set(FreefallCuaDriver::from_state(&state), cx);
                    }
                    CuaDriverNotice::get(cx).is_some_and(FreefallCuaDriver::updating)
                })
                .unwrap_or(false);
            if updating {
                cx.background_executor().timer(UPDATE_POLL).await;
                let _ = app.update(cx, |app, cx| {
                    app.read_cua_driver("/api/readFreefall", client_params(), READ_TIMEOUT, cx)
                });
            }
        })
        .detach();
    }
}
