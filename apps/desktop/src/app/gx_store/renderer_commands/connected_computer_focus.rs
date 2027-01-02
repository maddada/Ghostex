//! A `focusSession` that names a connected computer's session by that computer's server id: the
//! tray menu's rows below this computer's sessions (server/src/tray/show.rs). gx-core resolves only
//! this computer's sessions by raw ids, and only the app knows which saved remote machine a server
//! id is, so the app maps it here and shows the session the way a notification click does.

use ghostex_gx_core::{RendererCommandError, SessionKey};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    pub(super) fn gx_store_focus_connected_computer_session(
        &mut self,
        server_id: &str,
        payload: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> Result<Value, RendererCommandError> {
        let text = |key: &str| {
            payload
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
        };
        let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
            return Err(RendererCommandError::NoMatchingSession);
        };
        let machine_id =
            crate::app::remote_conn::connected_computers::gpui_remote_machine_for_server_id(
                server_id,
            )
            .or_else(|| crate::app::gx_store::linked::saved_over_link(server_id))
            .ok_or(RendererCommandError::NoMatchingSession)?;
        let sidebar_session_id =
            SessionKey::remote(machine_id, project_id, session_id).to_sidebar_session_id();
        if !self.dispatch_gpui_status_activation(&sidebar_session_id, cx) {
            return Err(RendererCommandError::BridgeUnavailable);
        }
        Ok(json!({
            "ok": true,
            "session": {
                "ghostexId": sidebar_session_id,
                "projectId": project_id,
                "sessionId": session_id,
            },
            "shown": true,
        }))
    }
}
