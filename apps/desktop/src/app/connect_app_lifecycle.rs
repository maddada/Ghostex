//! Opening "Use Ghostex in Another App" (window/connect_app_modal.rs) and its calls to this
//! computer's gxserver.

use crate::app::gx_store::gx_rpc;
use crate::app::window::*;
use crate::*;
use serde_json::{Value, json};
use std::rc::Rc;

const OUTSIDE_APPS: &str = "/api/outsideApps";

fn refusal(code: Option<String>, message: String) -> ConnectAppRefusal {
    ConnectAppRefusal {
        code: code.unwrap_or_default(),
        message,
    }
}

async fn call(params: Value) -> Result<Value, ConnectAppRefusal> {
    // Blocks until the prompt is answered, on a thread of the background executor.
    if params["op"] == "decide" && params["yes"] == true {
        let reason = || "let another app use Ghostex on this computer".to_string();
        crate::app::owner_security::presence_when_asked_for(reason)
            .map_err(|message| refusal(None, message))?;
    }
    let answer = gx_rpc(None, OUTSIDE_APPS, params).await;
    answer.map_err(|error| refusal(error.code, error.message))
}

impl GhostexGpuiApp {
    /// Opens it from Quick Access or Settings > Devices.
    pub(crate) fn open_gpui_connect_app_modal(&mut self, cx: &mut gpui::Context<Self>) {
        let palette = self.gpui_native_dialog_palette();
        let calls: ConnectAppCalls =
            Rc::new(|params, cx: &mut gpui::App| cx.background_executor().spawn(call(params)));
        let host = self.native_app_modal_host(cx, |app, command, cx| match command {
            ConnectAppCommand::Copied => gpui_copy_feedback(cx),
            ConnectAppCommand::OpenUrl(url) => {
                let message = json!({ "type": "openExternalUrl", "url": url });
                app.receive_gpui_titlebar_resources_open_external_url_message(&message);
            }
            ConnectAppCommand::OpenSettings => {
                app.release_native_app_modal_window(GpuiAppModalKind::ConnectApp, cx);
                app.open_gpui_settings_remote_section(Some("outsideApps"), cx);
            }
            ConnectAppCommand::Closed => {
                app.release_native_app_modal_window(GpuiAppModalKind::ConnectApp, cx);
                cx.notify();
            }
        });
        self.open_native_app_modal(
            GpuiAppModalKind::ConnectApp,
            CONNECT_APP_MODAL_WIDTH,
            CONNECT_APP_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiConnectAppWindow::new(palette, calls, host, window, cx))
            },
            cx,
        );
    }
}
