use std::time::Duration;

use crate::app::core::*;
use crate::app::helpers::agents_hub::open_targets::*;
use crate::app::helpers::agents_hub::workspace_agent_actions::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::cloud_box_attach::*;
use crate::app::helpers::remote::command_action::*;
use crate::app::helpers::remote::config::*;
use crate::app::helpers::remote::ide_open::*;
use crate::app::helpers::remote::ports::*;
use crate::app::helpers::remote::previous_sessions::*;
use crate::app::helpers::remote::tunnel_and_auth::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::helpers::sidebar::native_action_types::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::shared_settings;

impl GhostexGpuiApp {
    pub(crate) fn connected_gpui_remote_previous_session_sources(
        &self,
    ) -> Vec<GpuiRemotePreviousSessionSource> {
        let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
        let Some(machines) = settings_snapshot
            .object()
            .get("remoteMachines")
            .and_then(serde_json::Value::as_array)
        else {
            return Vec::new();
        };
        machines
            .iter()
            .filter_map(|machine| {
                let remote_machine_id = gpui_remote_machine_id_from_value(machine)?;
                let target =
                    self.gpui_remote_gxserver_request_target(remote_machine_id.as_str())?;
                Some(GpuiRemotePreviousSessionSource {
                    remote_machine_id,
                    target,
                })
            })
            .collect()
    }

    pub(crate) fn handle_gpui_remote_session_native_action(
        &mut self,
        message: GpuiSidebarNativeProjectPathActionMessage,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(reference) =
            gpui_remote_attach_session_reference_from_project_id(message.project_id.as_str())
        else {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote action unavailable",
                "Ghostex couldn't identify the remote terminal.",
                cx,
            );
            return;
        };
        if message.action == GpuiSidebarNativeProjectPathAction::OpenRemoteSessionTerminal
            && self.islands_take_remote_session(&reference, message.preferred_interface, cx)
        {
            return;
        }
        let Some(target) = self.gpui_remote_gxserver_chat_target(&reference.remote_machine_id)
        else {
            if message.action == GpuiSidebarNativeProjectPathAction::OpenRemoteSessionTerminal
                && (self.open_remote_chat_while_away(&reference, &message, cx)
                    || self.keep_open_until_connected(&reference, &message, cx))
            {
                return;
            }
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote action unavailable",
                "Reconnect that computer from the sidebar, then try again.",
                cx,
            );
            return;
        };
        if crate::app::gx_store::linked::server(&reference.remote_machine_id).is_some() {
            self.open_linked_chat(&reference, message.keep_view, cx);
            return;
        }
        let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
        // A Cloud Box is no saved machine; its pane attaches through its gxserver
        // (helpers/remote/cloud_box_attach.rs).
        let Some(config) = gpui_remote_attach_machine_config(
            settings_snapshot.object(),
            reference.remote_machine_id.as_str(),
        ) else {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote action unavailable",
                "This computer's connection details are missing. Add them in Settings > Devices, then try again.",
                cx,
            );
            return;
        };

        if message.action == GpuiSidebarNativeProjectPathAction::OpenRemoteSessionTerminal {
            let key = self.arm_remote_session_open(&reference, &message, cx);
            let beside = self.remote_opens_beside(&key);
            let chat = message.preferred_interface == GpuiPreferredAgentInterface::Chat
                && self.remote_chat_metadata(&key).is_some();
            // A terminal gets its pane once it is attached, a chat has it right away.
            let placement = if beside.is_some() && !chat {
                AgentsWorkspaceNewTerminalPlacement::SplitRight
            } else {
                AgentsWorkspaceNewTerminalPlacement::Tab
            };
            self.begin_gpui_remote_attach_terminal_open(
                reference,
                config,
                target,
                super::attach_terminal::RemoteOpen {
                    pane: None,
                    placement,
                    workspace_restore: false,
                },
                cx,
            );
            if let Some(front) = beside {
                self.split_remote_beside(&key, front, cx);
            }
        }
    }

    /// Puts a remote session's own project on screen and records how its tab is to open.
    pub(super) fn arm_remote_session_open(
        &mut self,
        reference: &GpuiRemoteAttachSessionReference,
        message: &GpuiSidebarNativeProjectPathActionMessage,
        cx: &mut gpui::Context<Self>,
    ) -> GpuiRemoteAttachSessionKey {
        let remote_key = GpuiRemoteAttachSessionKey::from(reference);
        // CDXC:Drafts 2026-12-22 WHY:
        // GitHub #2073: a project switch drops every pending Chat intent, so one armed before the switch was gone when the chat opened, its first message was never claimed and a handoff to another computer opened an empty chat. The switch comes first, and an intent the caller armed for this session is carried across it. The tab check below also needs the session's own project on screen: tab numbers are per project. The previous selection's follow-up is finished before the switch: left waiting, the open below runs it in the middle, and it publishes the old project, which switches back and drops the intent again (seen from one project of a connected computer to another).
        let workspace_key = GpuiWorkspaceTerminalSessionKey::Remote(remote_key.clone());
        let armed = self
            .pending_agents_chat_launch_intents
            .contains(&workspace_key);
        let follow_view = self
            .pending_agents_chat_launch_follow_view
            .contains(&workspace_key);
        self.gx_store_flush_local_selection(cx);
        self.swap_agents_workspace_to_project_id(
            Some(gpui_remote_scoped_project_id(
                remote_key.remote_machine_id.as_str(),
                remote_key.project_id.as_str(),
            )),
            cx,
        );
        if armed {
            self.pending_agents_chat_launch_intents
                .insert(workspace_key.clone());
        }
        if follow_view {
            self.pending_agents_chat_launch_follow_view
                .insert(workspace_key.clone());
        }
        // CDXC:SessionChat 2026-09-20 WHY:
        // A remote session click now carries the agent's Default Agent View like a local one, so the same rule
        // applies: a session that already has a tab owns its recorded view, and only one without a tab yet
        // takes the launch intent (see `focus_local_workspace_terminal_from_message`). A session this app just
        // created takes it either way: its tab came from the new row, not from a view the user chose
        // (see `arm_created_session_chat_launch_intent`).
        let session_has_tab = self
            .remote_attach_sessions
            .get(&remote_key)
            .copied()
            .is_some_and(|shell_session_id| {
                self.agents_workspace
                    .pane_id_for_session(shell_session_id)
                    .is_some()
            });
        if message.preferred_interface == GpuiPreferredAgentInterface::Chat
            && (message.created || !session_has_tab)
        {
            self.pending_agents_chat_launch_intents
                .insert(workspace_key);
        }
        // Every open re-decides the intent, so a stale keep-view left by
        // a failed plan cannot silence a later plain click.
        if message.keep_view {
            self.pending_keep_view_remote_focus
                .insert(remote_key.clone());
        } else {
            self.pending_keep_view_remote_focus.remove(&remote_key);
        }
        remote_key
    }

    pub(crate) fn handle_gpui_remote_project_native_action(
        &mut self,
        message: GpuiSidebarNativeProjectPathActionMessage,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(reference) =
            gpui_remote_project_reference_from_project_id(message.project_id.as_str())
        else {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote action unavailable",
                "Ghostex couldn't identify the remote project.",
                cx,
            );
            return;
        };
        let Some(target) = self.gpui_remote_gxserver_request_target(&reference.remote_machine_id)
        else {
            if message.action == GpuiSidebarNativeProjectPathAction::OpenRemoteProjectTerminal {
                let start = crate::app::gx_store::Start::remote_terminal(
                    &reference.remote_machine_id,
                    &reference.project_id,
                )
                .asked_from(self.gx_store_asked_from());
                // It says that the computer isn't connected.
                self.gx_store_native_start_failed(start, &String::new().into(), cx);
                return;
            }
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote action unavailable",
                "Reconnect the remote machine before using that project.",
                cx,
            );
            return;
        };

        match message.action {
            GpuiSidebarNativeProjectPathAction::CopyRemoteProjectPath => {
                let background = cx.background_executor().clone();
                let reference_machine_id = reference.remote_machine_id.clone();
                cx.spawn(async move |this, cx| {
                    let result = background
                        .spawn(async move {
                            gpui_remote_gxserver_project_path_by_id(
                                &target,
                                reference.project_id.as_str(),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| match result {
                        Ok(path) => {
                            let computer = this.coordinator_remote_computer_name(
                                &ghostex_gx_core::MachineId::Remote(reference_machine_id.clone()),
                            );
                            gpui_copy_path_to_clipboard(path, computer.as_deref(), cx);
                        }
                        Err(message) => this.dispatch_gpui_sidebar_toast(
                            "warning",
                            "Remote path unavailable",
                            message.as_str(),
                            cx,
                        ),
                    });
                })
                .detach();
            }
            GpuiSidebarNativeProjectPathAction::OpenRemoteProjectTerminal => {
                let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
                let Some(config) = gpui_remote_machine_config_from_settings(
                    settings_snapshot.object(),
                    reference.remote_machine_id.as_str(),
                ) else {
                    self.dispatch_gpui_sidebar_toast(
                        "warning",
                        "Remote terminal unavailable",
                        "This computer's connection details are missing. Add them in Settings > Devices, then try again.",
                        cx,
                    );
                    return;
                };
                let start = crate::app::gx_store::Start::remote_terminal(
                    &reference.remote_machine_id,
                    &reference.project_id,
                )
                .asked_from(self.gx_store_asked_from());
                let remote_machine_id = reference.remote_machine_id.clone();
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let result = background
                        .spawn(async move {
                            gpui_remote_gxserver_rpc_result(
                                &target,
                                "/api/restoreRecentProject",
                                &serde_json::json!({ "projectId": reference.project_id.as_str() }),
                                Duration::from_secs(10),
                            )?;
                            gpui_create_remote_project_workspace_terminal(
                                &config, &target, &reference,
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| match result {
                        Ok((reference, plan)) => {
                            let key = GpuiRemoteAttachSessionKey::from(&reference);
                            this.set_sidebar_gxserver_remote_attach_focus_state(&key, cx);
                            if !this.islands_take_remote_session(
                                &reference,
                                message.preferred_interface,
                                cx,
                            ) {
                                this.open_gpui_remote_attach_terminal(
                                    reference,
                                    plan,
                                    None,
                                    AgentsWorkspaceNewTerminalPlacement::Tab,
                                    GpuiRemoteAttachOpenIntent::CreatedByThisAction,
                                    cx,
                                );
                            }
                            this.refresh_gpui_remote_gxserver_presentation_in_background(
                                &remote_machine_id,
                            );
                        }
                        Err(message) => {
                            this.gx_store_native_start_failed(start, &message.into(), cx);
                        }
                    });
                })
                .detach();
            }
            GpuiSidebarNativeProjectPathAction::OpenRemoteWorkspaceProjectInIde
            | GpuiSidebarNativeProjectPathAction::OpenRemoteWorkspaceProjectInVscode
            | GpuiSidebarNativeProjectPathAction::OpenRemoteWorkspaceProjectInZed => {
                let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
                let Some(config) = gpui_remote_machine_config_from_settings(
                    settings_snapshot.object(),
                    reference.remote_machine_id.as_str(),
                ) else {
                    self.dispatch_gpui_sidebar_toast(
                        "warning",
                        "Remote IDE open unavailable",
                        "This computer's connection details are missing. Add them in Settings > Devices, then try again.",
                        cx,
                    );
                    return;
                };
                let action = message.action;
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let result = background
                        .spawn(async move {
                            gpui_open_remote_project_in_ide(
                                &config,
                                &target,
                                action,
                                reference.project_id.as_str(),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Err(message) = result {
                            this.dispatch_gpui_sidebar_toast(
                                "warning",
                                "Remote IDE open unavailable",
                                message.as_str(),
                                cx,
                            );
                        }
                    });
                })
                .detach();
            }
            GpuiSidebarNativeProjectPathAction::OpenRemoteProjectInFiles => {
                self.open_remote_project_in_files_view(message.project_id.as_str(), cx);
            }
            GpuiSidebarNativeProjectPathAction::OpenRemoteWorkspaceProjectInTarget => {
                let Some(target_id) = message.target_id else {
                    return;
                };
                let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
                let Some(config) = gpui_remote_machine_config_from_settings(
                    settings_snapshot.object(),
                    reference.remote_machine_id.as_str(),
                ) else {
                    self.dispatch_gpui_sidebar_toast(
                        "warning",
                        "Remote open unavailable",
                        "This computer's connection details are missing. Add them in Settings > Devices, then try again.",
                        cx,
                    );
                    return;
                };
                let resolved_command = gpui_installed_editor_open_target(target_id.as_str())
                    .and_then(|target| match target.launch {
                        GpuiOpenTargetLaunch::BuiltIn {
                            resolved_command, ..
                        } => resolved_command,
                        _ => None,
                    });
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let result = background
                        .spawn(async move {
                            gpui_open_remote_project_in_open_target(
                                &config,
                                &target,
                                reference.project_id.as_str(),
                                target_id.as_str(),
                                resolved_command.as_deref(),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Err(message) = result {
                            this.dispatch_gpui_sidebar_toast(
                                "warning",
                                "Remote open unavailable",
                                message.as_str(),
                                cx,
                            );
                        }
                    });
                })
                .detach();
            }
            GpuiSidebarNativeProjectPathAction::OpenRemoteExistingPullRequestInBrowser => {
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let result = background
                        .spawn(async move {
                            gpui_open_remote_existing_project_pull_request_in_browser(
                                &target,
                                reference.project_id.as_str(),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Err(message) = result {
                            this.dispatch_gpui_sidebar_toast(
                                "warning",
                                "Remote pull request unavailable",
                                message.as_str(),
                                cx,
                            );
                        }
                    });
                })
                .detach();
            }
            GpuiSidebarNativeProjectPathAction::OpenRemoteSidebarGitChangedFileInIde => {
                let Some(file_path) = message.file_path else {
                    self.dispatch_gpui_sidebar_toast(
                        "warning",
                        "Remote file open unavailable",
                        "Choose a changed file from the current remote Git review.",
                        cx,
                    );
                    return;
                };
                let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
                let Some(config) = gpui_remote_machine_config_from_settings(
                    settings_snapshot.object(),
                    reference.remote_machine_id.as_str(),
                ) else {
                    self.dispatch_gpui_sidebar_toast(
                        "warning",
                        "Remote file open unavailable",
                        "This computer's connection details are missing. Add them in Settings > Devices, then try again.",
                        cx,
                    );
                    return;
                };
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let result = background
                        .spawn(async move {
                            gpui_open_remote_sidebar_git_changed_file_in_ide(
                                &config,
                                &target,
                                reference.project_id.as_str(),
                                file_path.as_str(),
                            )
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Err(message) = result {
                            this.dispatch_gpui_sidebar_toast(
                                "warning",
                                "Remote file open unavailable",
                                message.as_str(),
                                cx,
                            );
                        }
                    });
                })
                .detach();
            }
            GpuiSidebarNativeProjectPathAction::OpenRemoteProjectPortsBrowser => {
                /*
                CDXC:RemoteMachines 2026-07-30:
                A remote project's Browser pane opens on the machine's
                listening-ports page: Rust lists the sockets over the saved
                SSH configuration, renders a local HTML page whose rows link
                to `http://<ssh host>:<port>`, and opens it in the remote
                project's own browser tab model. The renderer contributed only
                the fixed action plus the machine-scoped project id; hosts,
                ports, and process names never cross back through CEF.
                */
                let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
                let Some(config) = gpui_remote_machine_config_from_settings(
                    settings_snapshot.object(),
                    reference.remote_machine_id.as_str(),
                ) else {
                    self.dispatch_gpui_sidebar_toast(
                        "warning",
                        "Remote browser unavailable",
                        "This computer's connection details are missing. Add them in Settings > Devices, then try again.",
                        cx,
                    );
                    return;
                };
                let scoped_project_id = gpui_remote_scoped_project_id(
                    reference.remote_machine_id.as_str(),
                    reference.project_id.as_str(),
                );
                let execution_target = target.execution_target.clone();
                let background = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let result = background
                        .spawn(async move {
                            gpui_prepare_remote_ports_browser_page(&config, &execution_target)
                        })
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| match result {
                        Ok(page_url) => {
                            this.open_browser_url_from_renderer_command(
                                GpuiSidebarOpenBrowserUrlMessage {
                                    url: page_url,
                                    reuse: GpuiBrowserRendererOpenReuse::Similar,
                                    from_quick_header: false,
                                    project_id: Some(scoped_project_id),
                                },
                                window,
                                cx,
                            );
                        }
                        Err(message) => this.dispatch_gpui_sidebar_toast(
                            "warning",
                            "Remote ports unavailable",
                            message.as_str(),
                            cx,
                        ),
                    });
                })
                .detach();
            }
            _ => {}
        }
    }
}
