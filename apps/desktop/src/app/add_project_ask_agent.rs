//! Ask an agent in Add Project: starts the chat on the picked computer (`/api/startProjectChat`,
//! server/src/project_chat/) and opens it, or says in the dialog why it did not start.
use ghostex_gx_core::{MachineId, SessionKey};
use serde_json::{Value, json};

use crate::app::gx_store::gx_rpc;
use crate::app::helpers::*;
use crate::app::window::*;
use crate::*;

impl GhostexGpuiApp {
    pub(crate) fn ask_agent_for_project(
        &mut self,
        machine_id: String,
        text: String,
        request_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let remote = (machine_id != GPUI_ADD_PROJECT_DIALOG_LOCAL_MACHINE_ID).then_some(machine_id);
        let target = match remote.as_deref() {
            None => None,
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(target) => Some(target),
                None => {
                    let name = gpui_remote_machine_name_from_settings(machine_id);
                    let name = name.unwrap_or_else(|| "That computer".to_string());
                    let message =
                        format!("{name} is not connected. Turn it on or pick another one.");
                    self.ask_agent_failed(message, cx);
                    return;
                }
            },
        };
        let params = json!({
            "text": text,
            "requestId": request_id,
            "computers": self.computers_beside(remote.as_deref()),
        });
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(target, "/api/startProjectChat", params).await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(answer) => this.open_project_chat(remote, &answer, cx),
                Err(error) => {
                    let older =
                        matches!(error.code.as_deref(), Some("notFound" | "unknownEndpoint"))
                            && error.message.contains("/api/");
                    let message = match older {
                        true => "Update Ghostex on that computer first.".to_string(),
                        false => error.message,
                    };
                    this.ask_agent_failed(message, cx);
                }
            });
        })
        .detach();
    }

    /// The user's computers beside the picked one: the name they know, whether it is connected, and
    /// its server id where that is known. Agents list computers by their system's name.
    fn computers_beside(&self, picked: Option<&str>) -> Vec<Value> {
        let server_id = |machine: MachineId| {
            let loaded = self.gx_store.core.presentation().loaded(&machine);
            loaded.map(|loaded| loaded.server_id.clone())
        };
        let machines = self.gpui_add_project_dialog_machine_options();
        let ids = machines.as_array().into_iter().flatten();
        let ids = ids.filter_map(|machine| machine["machineId"].as_str());
        ids.filter(|id| *id != picked.unwrap_or(GPUI_ADD_PROJECT_DIALOG_LOCAL_MACHINE_ID))
            .filter_map(|id| match id == GPUI_ADD_PROJECT_DIALOG_LOCAL_MACHINE_ID {
                true => Some(json!({
                    "name": crate::app::gx_store::machine_short_names::local_computer_name(),
                    "connected": true,
                    "serverId": server_id(MachineId::Local),
                })),
                false => Some(json!({
                    "name": gpui_remote_machine_name_from_settings(id)?,
                    "connected": self.gpui_remote_gxserver_request_target(id).is_some(),
                    "serverId": server_id(MachineId::Remote(id.to_string())),
                })),
            })
            .chain(self.linked_computers().map(|(id, name, allowed)| {
                json!({
                    "name": name,
                    "connected": allowed,
                    "serverId": server_id(MachineId::Remote(id.to_string())),
                })
            }))
            .collect()
    }

    fn open_project_chat(
        &mut self,
        remote: Option<String>,
        answer: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let text = |key: &str| answer[key].as_str().unwrap_or_default().to_string();
        let (project_id, session_id) = (text("projectId"), text("sessionId"));
        let interface = self.gx_store_preferred_interface(&text("agentId"));
        self.remove_native_app_modal_window(cx);
        let Some(machine_id) = remote else {
            self.gx_store_focus_created_session(
                &project_id,
                &session_id,
                true,
                Some(&interface),
                cx,
            );
            return;
        };
        // As a new agent session on a remote project opens (gx_store/create/agent.rs).
        let session = SessionKey::remote(machine_id, project_id, session_id);
        let payload = ghostex_gx_core::open_created_remote_session_terminal(
            &session.to_sidebar_session_id(),
            true,
            (interface == "chat").then_some("chat"),
        );
        self.receive_sidebar_native_project_path_action_payload(&payload.to_string(), cx);
    }

    fn ask_agent_failed(&mut self, message: String, cx: &mut gpui::Context<Self>) {
        self.update_native_app_modal(
            GpuiAppModalKind::AddProject,
            cx,
            |modal: &mut GpuiAddProjectModalWindow, _, cx| modal.ask_failed(message, cx),
        );
    }
}
