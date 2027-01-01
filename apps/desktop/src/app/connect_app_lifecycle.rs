//! Opening "Use Ghostex in Another App" (window/connect_app_modal.rs) and its calls to this
//! computer's gxserver.

use crate::app::gx_store::gx_rpc;
use crate::app::window::*;
use crate::*;
use serde_json::{Value, json};
use std::rc::Rc;

pub(crate) const OUTSIDE_APPS: &str = "/api/outsideApps";
/// The user passed Touch ID, Windows Hello or the password just now, or this computer doesn't ask.
const CONFIRMED: &str = "confirmed";

fn refusal(code: Option<String>, message: String) -> ConnectAppRefusal {
    ConnectAppRefusal {
        code: code.unwrap_or_default(),
        message,
    }
}

/// Settings > Devices > Apps giving an app more asks for the same as Approve does, and says so in
/// `params`: gxserver refuses it otherwise where the switch is on. BLOCKING.
pub(crate) fn presence_for_more(
    params: &mut Value,
    timeout: std::time::Duration,
) -> Result<(), String> {
    use ghostex_gx_core::outside_apps::gives_more;
    // Without the state every change of an app counts as more; what only takes away never asks.
    if !gives_more(&Value::Null, params) {
        return Ok(());
    }
    let read = json!({ "op": "read" });
    let state = crate::app::helpers::gpui_gxserver_rpc_result(OUTSIDE_APPS, &read, timeout);
    if !gives_more(&state.unwrap_or(Value::Null), params) {
        return Ok(());
    }
    let reason = || "let another app do more in Ghostex on this computer".to_string();
    crate::app::owner_security::presence_when_asked_for(reason)?;
    params[CONFIRMED] = json!(true);
    Ok(())
}

async fn call(mut params: Value) -> Result<Value, ConnectAppRefusal> {
    // Blocks until the prompt is answered, on a thread of the background executor.
    if params["op"] == "decide" && params["yes"] == true {
        let reason = || "let another app use Ghostex on this computer".to_string();
        crate::app::owner_security::presence_when_asked_for(reason)
            .map_err(|message| refusal(None, message))?;
        params[CONFIRMED] = json!(true);
    }
    let opens = params["op"] == "openWindow";
    let mut answer = gx_rpc(None, OUTSIDE_APPS, params.clone()).await;
    // Opening the window lets the apps connected before in again too: gxserver says when that
    // takes the check.
    if opens && matches!(&answer, Err(error) if error.code.as_deref() == Some("presenceRequired")) {
        let reason = || "let your connected apps in again on this computer".to_string();
        crate::app::owner_security::presence_when_asked_for(reason)
            .map_err(|message| refusal(None, message))?;
        params[CONFIRMED] = json!(true);
        answer = gx_rpc(None, OUTSIDE_APPS, params).await;
    }
    answer.map_err(|error| refusal(error.code, error.message))
}

fn calls() -> ConnectAppCalls {
    Rc::new(|params, cx: &mut gpui::App| cx.background_executor().spawn(call(params)))
}

/// Settings > Devices > Apps draws the window's steps in its page and makes the same calls.
pub(crate) fn offer_calls_to_settings(cx: &mut gpui::App) {
    cx.set_global(ConnectAppCallsInSettings(calls()));
}

impl GhostexGpuiApp {
    /// Opens it from Quick Access.
    pub(crate) fn open_gpui_connect_app_modal(&mut self, cx: &mut gpui::Context<Self>) {
        let palette = self.gpui_native_dialog_palette();
        let calls = calls();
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
