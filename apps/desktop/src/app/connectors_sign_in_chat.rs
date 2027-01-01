//! Settings > Connectors' "Sign in with a Claude chat" (the Claude logins helper, decision 5 B):
//! after gxserver added a service's own MCP server to a saved Claude login
//! (`/api/addServerToClaudeLogin`), a Native Claude chat on that login opens in a popup, in No
//! project, and starts on the prompt gxserver wrote, which signs the server in.
//!
//! SEE-ALSO: server/src/connectors/claude_logins/add_server.rs (the prompt),
//! apps/desktop/src/app/window/settings_modal/tabs/connectors/claude_steps.rs (the steps).
use std::time::Duration;

use ghostex_gx_core::{
    MachineId, SessionKey, check_startup_prompt_receipt, created_session,
    queue_startup_prompt_params, start_provider_params,
};
use serde_json::json;

use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;

/// How long the new chat's tab gets in this window before it moves to its popup.
const POPUP_DELAY: Duration = Duration::from_millis(800);

impl GhostexGpuiApp {
    pub(crate) fn open_connectors_sign_in_chat(
        &mut self,
        account_id: String,
        prompt: String,
        cx: &mut gpui::Context<Self>,
    ) {
        // The user picked this login in Settings, so a manual-only login may start it.
        let create = json!({
            "agentId": "claude",
            "projectId": "no-project",
            "account": account_id,
            "accountUserNamed": true,
            "draft": true,
            "surface": "workspace",
            "title": "Connector sign-in",
        });
        let asked = self.gx_store_asked_from();
        cx.spawn(async move |this, cx| {
            let created = match gx_rpc(None, "/api/createAgentSession", create).await {
                Ok(response) => created_session(&response, None),
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.connectors_sign_in_chat_failed(&error.message, cx)
                    });
                    return;
                }
            };
            let Some((Some(project_id), session_id)) = created else {
                let _ = this.update(cx, |this, cx| {
                    this.connectors_sign_in_chat_failed("Ghostex could not start the chat.", cx)
                });
                return;
            };
            // In Flow it goes to its popup right away (app/islands/popouts.rs).
            let _ = this.update(cx, |this, cx| {
                if !this.islands_on() {
                    this.gx_store_open_created_session(
                        &asked,
                        &ghostex_gx_core::SessionKey::local(&project_id, &session_id),
                        false,
                        Some("chat"),
                        cx,
                    );
                }
            });
            let delivered: Result<(), String> = async {
                gx_rpc(
                    None,
                    "/api/startSessionProvider",
                    start_provider_params(&project_id, &session_id),
                )
                .await
                .map_err(|error| error.message)?;
                let receipt = gx_rpc(
                    None,
                    "/api/queueSessionChatPrompt",
                    queue_startup_prompt_params(&project_id, &session_id, &prompt),
                )
                .await
                .map_err(|error| error.message)?;
                check_startup_prompt_receipt(&receipt).map_err(str::to_string)
            }
            .await;
            if let Err(message) = delivered {
                let _ = this.update(cx, |this, cx| {
                    this.connectors_sign_in_chat_failed(&message, cx)
                });
                return;
            }
            cx.background_executor().timer(POPUP_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.open_session_popup(
                    SessionKey {
                        machine: MachineId::Local,
                        project_id,
                        session_id,
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    fn connectors_sign_in_chat_failed(&mut self, message: &str, cx: &mut gpui::Context<Self>) {
        self.gx_store_create_toast("error", "Couldn't open the sign-in chat", Some(message), cx);
    }
}
