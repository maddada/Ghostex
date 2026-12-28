use gpui::ClipboardItem;

use crate::app::core::*;
use crate::app::helpers::board_gxserver::projects_and_previous_sessions::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::helpers::project::project_settings::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::sidebar_bridge::request_allowlist::*;
use crate::app::helpers::sidebar::native_action_exec::*;
use crate::app::helpers::sidebar::native_action_types::*;
use crate::app::model::runtime_state::*;
use crate::app::model::sidebar_bridge_messages::*;

impl GhostexGpuiApp {
    /// The way to a computer. For a saved one that is its own connection only, so terminals,
    /// Actions, files, approvals, updates and settings never start over a link that can't carry them.
    pub(crate) fn gpui_remote_gxserver_request_target(
        &self,
        remote_machine_id: &str,
    ) -> Option<GpuiRemoteGxserverRequestTarget> {
        self.remote_gxserver_connections
            .get(remote_machine_id)
            .map(GpuiRemoteGxserverConnection::request_target)
            // A Cloud Box's hidden machine (gx_store/cloud_boxes.rs).
            .or_else(|| crate::app::gx_store::cloud_box_request_target(remote_machine_id))
            .or_else(|| {
                crate::app::gx_store::linked::link_only(remote_machine_id)?;
                crate::app::gx_store::linked::target(remote_machine_id)
            })
    }

    /// [`Self::gpui_remote_gxserver_request_target`] for a chat, which also goes over a saved
    /// computer's link while its own connection is down (gx_store/linked.rs).
    pub(crate) fn gpui_remote_gxserver_chat_target(
        &self,
        remote_machine_id: &str,
    ) -> Option<GpuiRemoteGxserverRequestTarget> {
        self.gpui_remote_gxserver_request_target(remote_machine_id)
            .or_else(|| crate::app::gx_store::linked::target(remote_machine_id))
    }

    pub(crate) fn handle_gpui_app_modal_recent_project_path_action(
        &mut self,
        command_type: &str,
        command: &serde_json::Map<String, serde_json::Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(project_id) = command
            .get("projectId")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|project_id| !project_id.is_empty())
            .map(str::to_string)
        else {
            return;
        };
        if gpui_remote_project_reference_from_project_id(project_id.as_str()).is_some() {
            let action = match command_type {
                "copyRecentProjectPath" => {
                    GpuiSidebarNativeProjectPathAction::CopyRemoteProjectPath
                }
                "openRecentProjectInFinder" => {
                    GpuiSidebarNativeProjectPathAction::OpenRemoteProjectTerminal
                }
                "openRecentProjectTerminal" => {
                    GpuiSidebarNativeProjectPathAction::OpenRemoteProjectTerminal
                }
                _ => return,
            };
            self.handle_gpui_remote_project_native_action(
                GpuiSidebarNativeProjectPathActionMessage {
                    action,
                    file_path: None,
                    preferred_interface: GpuiPreferredAgentInterface::Terminal,
                    project_id,
                    keep_view: false,
                    created: false,
                    target_id: None,
                },
                cx,
            );
            return;
        }
        if !gpui_remote_sidebar_project_id_allowed(project_id.as_str()) {
            return;
        }
        let action = match command_type {
            "copyRecentProjectPath" => GpuiSidebarNativeProjectPathAction::CopyRecentProjectPath,
            "openRecentProjectInFinder" => {
                GpuiSidebarNativeProjectPathAction::OpenRecentProjectInFinder
            }
            _ => return,
        };
        let message = GpuiSidebarNativeProjectPathActionMessage {
            action,
            file_path: None,
            preferred_interface: GpuiPreferredAgentInterface::Terminal,
            project_id,
            keep_view: false,
            created: false,
            target_id: None,
        };
        let failure_title = message.action.failure_toast_title();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = background
                .spawn(async move { execute_gpui_sidebar_native_project_path_action(message) })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(GpuiSidebarNativeProjectPathActionResult::Copied(path)) => {
                    gpui_copy_to_clipboard(ClipboardItem::new_string(path), cx);
                }
                Ok(GpuiSidebarNativeProjectPathActionResult::Opened) => {}
                Err(message) => {
                    this.dispatch_gpui_app_modal_toast("warning", failure_title, &message, cx)
                }
            });
        })
        .detach();
    }

    pub(crate) fn handle_gpui_app_modal_recent_project_mutation(
        &mut self,
        mutation: GpuiRecentProjectMutation,
        command: &serde_json::Map<String, serde_json::Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(scoped_project_id) = command
            .get("projectId")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|project_id| !project_id.is_empty())
        else {
            return;
        };
        let (machine_id, machine_name, project_id, remote_target) = if let Some(reference) =
            gpui_remote_project_reference_from_project_id(scoped_project_id)
        {
            let machine_name =
                gpui_remote_machine_name_from_settings(reference.remote_machine_id.as_str());
            let remote_target =
                self.gpui_remote_gxserver_request_target(reference.remote_machine_id.as_str());
            (
                Some(reference.remote_machine_id),
                machine_name,
                reference.project_id,
                remote_target,
            )
        } else {
            if !gpui_remote_sidebar_project_id_allowed(scoped_project_id) {
                return;
            }
            (None, None, scoped_project_id.to_string(), None)
        };
        let activation_project_id = scoped_project_id.to_string();
        let request = GpuiRecentProjectsRequest {
            machine_id: machine_id.clone(),
            machine_name,
            remote_target,
        };
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let (mutated, result_message) = background
                .spawn(async move {
                    gpui_recent_project_mutation_and_result(mutation, project_id, request)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.dispatch_open_gpui_app_modal_sidebar_state_payload(result_message, cx);
                if mutated {
                    if mutation == GpuiRecentProjectMutation::Restore {
                        this.dispatch_gpui_menu_bar_project_activation(&activation_project_id, cx);
                    }
                    if matches!(
                        mutation,
                        GpuiRecentProjectMutation::Close | GpuiRecentProjectMutation::Restore
                    ) && let Some(machine_id) = machine_id
                    {
                        this.refresh_gpui_remote_gxserver_presentation_in_background(&machine_id);
                    }
                    return;
                }
                this.dispatch_gpui_app_modal_toast(
                    "warning",
                    "Recent Projects unavailable",
                    "Try again in a moment.",
                    cx,
                );
            });
        })
        .detach();
    }
}
