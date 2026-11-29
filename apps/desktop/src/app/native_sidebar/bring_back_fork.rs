//! Bring back a fork to its parent chat, from the fork's session menu (Q5394).
//!
//! Calls gxserver's `/api/bringBackFork` (server/src/server/fork_bring_back_http.rs), which
//! exports only the fork's new turns and sends them back into the parent conversation.
//! SEE-ALSO: packages/gx-core/src/sidebar_menu/session.rs (`bringBackToParent`).

use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;
use ghostex_gx_core::SessionKey;
use serde_json::{Value, json};

impl GhostexGpuiApp {
    /// `{type: "bringBackFork", sessionId: <sidebar session id>}`.
    pub(crate) fn bring_back_native_sidebar_fork(
        &mut self,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(key) = message["sessionId"]
            .as_str()
            .and_then(SessionKey::parse_sidebar_session_id)
        else {
            return;
        };
        let remote = match key.machine.remote_id() {
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(target) => Some(target),
                None => {
                    self.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Could not bring back to parent",
                        "That computer isn't connected.",
                        cx,
                    );
                    return;
                }
            },
            None => None,
        };
        let params = json!({
            "projectId": key.project_id,
            "sessionId": key.session_id,
        });
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(remote, "/api/bringBackFork", params).await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(answer) => {
                    let body = answer.get("result").unwrap_or(&answer);
                    let parent = body["parentTitle"]
                        .as_str()
                        .map(str::trim)
                        .filter(|title| !title.is_empty());
                    let detail = match parent {
                        Some(title) => format!("Sent new turns to \"{title}\"."),
                        None => "Sent new turns to the parent session.".to_string(),
                    };
                    this.dispatch_gpui_workspace_action_toast(
                        "info",
                        "Brought back to parent",
                        &detail,
                        cx,
                    );
                }
                Err(error) => {
                    let detail = if error.message.trim().is_empty() {
                        "Could not bring back to the parent session."
                    } else {
                        error.message.as_str()
                    };
                    this.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Could not bring back to parent",
                        detail,
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}
