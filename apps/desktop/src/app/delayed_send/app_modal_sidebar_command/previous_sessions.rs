//! Previous Sessions commands: the list and transcript sizes, restoring and deleting a previous session, and the retired search-by-text row.

use crate::app::core::*;
use crate::app::helpers::project::attach_terminal::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::command_action::*;
use crate::app::helpers::remote::previous_sessions::*;
use crate::app::helpers::remote::types::*;
use crate::app::helpers::sidebar::native_action_types::*;
use crate::app::model::local_workspace_attach::*;
use crate::app::model::sidebar_bridge_messages::*;

impl GhostexGpuiApp {
    pub(super) fn handle_gpui_app_modal_previous_sessions_command(
        &mut self,
        command_type: &str,
        command: &serde_json::Map<String, serde_json::Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        match command_type {
            "requestPreviousSessions" => {
                let request = gpui_previous_sessions_request_from_command(command);
                let mut remote_sources = self.connected_gpui_remote_previous_session_sources();
                // History across a project's copies also reads a copy on a computer the saved
                // list doesn't hold, such as a Cloud Box.
                for reference in request
                    .project_ids
                    .iter()
                    .filter_map(|id| gpui_remote_project_reference_from_project_id(id))
                {
                    let machine_id = reference.remote_machine_id;
                    if remote_sources
                        .iter()
                        .any(|source| source.remote_machine_id == machine_id)
                    {
                        continue;
                    }
                    if let Some(target) = self.gpui_remote_gxserver_request_target(&machine_id) {
                        remote_sources.push(GpuiRemotePreviousSessionSource {
                            machine_name: None,
                            remote_machine_id: machine_id,
                            target,
                        });
                    }
                }
                self.run_gpui_app_modal_sidebar_status_task(
                    move || gpui_previous_sessions_result_message(request, remote_sources),
                    cx,
                );
            }
            "requestSessionTranscriptSizes" => {
                let request = gpui_session_transcript_sizes_request_from_command(command);
                let remote_sources = self.connected_gpui_remote_previous_session_sources();
                self.run_gpui_app_modal_sidebar_status_task(
                    move || gpui_session_transcript_sizes_result_message(request, remote_sources),
                    cx,
                );
            }
            "restorePreviousSession" => {
                if let Some(history_id) = command
                    .get("historyId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
                {
                    let chat_search_query =
                        crate::app::session_chat_surfaces::ChatSearchJump::from_command(command);
                    let text = |key: &str| {
                        let text = command.get(key)?.as_str()?.trim();
                        (!text.is_empty()).then(|| text.to_string())
                    };
                    self.restore_previous_session_from_history_with_search(
                        history_id,
                        text("title").map(|title| (title, text("agentIcon"))),
                        chat_search_query,
                        false,
                        cx,
                    );
                }
            }
            "deletePreviousSession" => {
                if let Some(history_id) = command
                    .get("historyId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
                {
                    let remote_sources = self.connected_gpui_remote_previous_session_sources();
                    let background = cx.background_executor().clone();
                    cx.spawn(async move |_this, _cx| {
                        background
                            .spawn(async move {
                                gpui_delete_previous_session_from_history_id(
                                    &history_id,
                                    &remote_sources,
                                );
                            })
                            .await;
                    })
                    .detach();
                }
            }
            "searchPreviousSessionsByText" => {
                /*
                CDXC:Sessions 2026-06-24-11:53:
                The shared Previous Sessions modal no longer renders Search by Text launch buttons, and GPUI does not yet have enough current-project launch authority here to recreate macOS's direct text-search terminal honestly. Keep the legacy command harmless and response-free instead of faking a terminal launch or claiming success.
                */
            }
            _ => {}
        }
    }

    /// Restores one previous session, here or on the machine that owns it, and opens it: the
    /// Previous Sessions row's Restore and a session link's prompt.
    pub(crate) fn restore_previous_session_from_history(
        &mut self,
        history_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        self.restore_previous_session_from_history_with_search(history_id, None, None, false, cx);
    }

    /// The same for the Undo of a Close.
    pub(crate) fn undo_session_close(
        &mut self,
        session: &ghostex_gx_core::SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let history_id = ghostex_gx_core::session_history_id(session);
        self.restore_previous_session_from_history_with_search(history_id, None, None, true, cx);
    }

    fn restore_previous_session_from_history_with_search(
        &mut self,
        history_id: String,
        named: Option<(String, Option<String>)>,
        chat_search_query: Option<crate::app::session_chat_surfaces::ChatSearchJump>,
        undone: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_forget_closed_session_history_id(&history_id);
        let closed = gpui_session_key_from_history_id(&history_id);
        let reopening = closed
            .as_ref()
            .and_then(|closed| self.gx_store_show_chat_reopening(closed, named, cx));
        let remote_sources = self.connected_gpui_remote_previous_session_sources();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let restored = background
                .spawn(async move {
                    gpui_restore_previous_session_from_history_id(&history_id, &remote_sources)
                })
                .await;
            let Some(restored) = restored else {
                let notice = ghostex_gx_core::session_link_restore_failed_notice();
                let _ = this.update(cx, |this, cx| {
                    this.gx_store_chat_was_made(reopening, None, cx);
                    this.dispatch_gpui_app_modal_toast(
                        "warning",
                        &notice.title,
                        &notice.description,
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let now = restored.session_key();
                if this.gx_store_chat_was_made(reopening, Some(&now), cx) {
                    return;
                }
                if closed.is_some_and(|closed| this.islands_chat_is_back(&closed, &now, undone, cx))
                {
                    return;
                }
                match restored {
                    GpuiPreviousSessionRestoreResult::Local {
                        project_id,
                        session_id,
                    } => {
                        match gpui_combined_presentation_session_focus_id(&project_id, &session_id)
                        {
                            // In the window that shows the session's workspace
                            // (workspace_windows/session_routing.rs).
                            Some(focus_id) => {
                                let search_focus_id = focus_id.clone();
                                this.run_in_session_window(&focus_id, cx, move |app, cx| {
                                    app.restore_local_previous_session(
                                        project_id,
                                        session_id,
                                        chat_search_query.is_some(),
                                        cx,
                                    );
                                    if let Some(query) = chat_search_query {
                                        app.request_open_chat_search(&search_focus_id, &query, cx);
                                    }
                                })
                            }
                            None => this.restore_local_previous_session(
                                project_id,
                                session_id,
                                chat_search_query.is_some(),
                                cx,
                            ),
                        }
                    }
                    GpuiPreviousSessionRestoreResult::Remote {
                        remote_machine_id,
                        project_id,
                        session_id,
                    } => {
                        this.refresh_gpui_remote_gxserver_presentation_in_background(
                            &remote_machine_id,
                        );
                        let scoped_session_id = gpui_remote_scoped_session_id(
                            remote_machine_id.as_str(),
                            project_id.as_str(),
                            session_id.as_str(),
                        );
                        if let Some(reference) =
                            gpui_remote_attach_session_reference_from_project_id(
                                scoped_session_id.as_str(),
                            )
                        {
                            let key = GpuiWorkspaceTerminalSessionKey::Remote(
                                GpuiRemoteAttachSessionKey::from(&reference),
                            );
                            if chat_search_query.is_some() {
                                this.pending_agents_chat_launch_intents.insert(key);
                            } else {
                                this.arm_default_view_chat_launch_intent(key);
                            }
                        }
                        if let Some(query) = chat_search_query {
                            this.request_open_chat_search(&scoped_session_id, &query, cx);
                        }
                        this.handle_gpui_remote_session_native_action(
                            GpuiSidebarNativeProjectPathActionMessage {
                                action:
                                    GpuiSidebarNativeProjectPathAction::OpenRemoteSessionTerminal,
                                file_path: None,
                                preferred_interface: GpuiPreferredAgentInterface::Terminal,
                                project_id: scoped_session_id,
                                keep_view: false,
                                created: false,
                                target_id: None,
                            },
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    /// Restores one of this computer's previous sessions in this window: its row, then the
    /// normal attach sequence.
    fn restore_local_previous_session(
        &mut self,
        project_id: String,
        session_id: String,
        prefer_chat: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        /*
        CDXC:Sessions 2026-07-11:
        macOS restores a previous terminal by creating its
        replacement row and then running the normal attach
        sequence. A focus-only dispatch lets the presentation
        reconciler create a placeholder, but does not provide
        that placeholder with gxserver's resume/attach payload,
        leaving an empty shell. Start the same local attach path
        directly here, using the currently focused Agents pane
        as the restore placement target.
        */
        // The restored session opens in its agent's Default Agent View
        // (`CDXC:SessionChat 2026-09-30 DECISION` in session_chat_launch.rs), or in Chat when
        // opening a chat-text search result so Find can land on the match.
        let local_key = GpuiLocalWorkspaceSessionKey {
            project_id: project_id.clone(),
            session_id: session_id.clone(),
        };
        if prefer_chat {
            self.arm_created_session_chat_launch_intent(local_key);
        } else {
            self.arm_default_view_chat_launch_intent(GpuiWorkspaceTerminalSessionKey::Local(
                local_key,
            ));
        }
        if let Some(focus_id) =
            gpui_combined_presentation_session_focus_id(&project_id, &session_id)
        {
            let _ = self.dispatch_gpui_command_palette_session_focus(&focus_id, cx);
        }
        let key = GpuiLocalWorkspaceSessionKey {
            project_id,
            session_id,
        };
        self.local_workspace_latest_focus_key = Some(key.clone());
        self.refresh_sidebar_gxserver_bootstrap_if_changed(cx);
        let requested_pane_id = self.agents_workspace.focused_pane;
        if self.focus_existing_gpui_local_workspace_terminal(&key, cx) {
            return;
        }
        let attach_intent = self.local_workspace_attach_intent_for_key(&key);
        if !self.local_workspace_attach_pending.insert(key.clone()) {
            return;
        }
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let prepare_key = key.clone();
            let result = background
                .spawn(async move {
                    gpui_prepare_local_workspace_attach_terminal_plan(&prepare_key, attach_intent)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.local_workspace_attach_pending.remove(&key);
                if this.local_workspace_latest_focus_key.as_ref() != Some(&key) {
                    return;
                }
                match result {
                    Ok(plan) => {
                        let _ = this.open_gpui_local_workspace_terminal(
                            key,
                            plan,
                            requested_pane_id,
                            false,
                            cx,
                        );
                    }
                    Err(message) => this.dispatch_gpui_app_modal_toast(
                        "warning",
                        "Chat not restored",
                        message.as_str(),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }
}
