//! The `sidebarCommand` messages the app's own windows send (the desktop's `handle_gpui_app_modal_sidebar_command`, a switch of about 130 arms in `delayed_send/app_modal_sidebar_command/`, routed by its `dispatch.rs` to one handler per modal family). The page answers the ones its windows can send, which is what Quick Access posts: focus a session or a project, create a terminal or a browser tab, and the Projects and Saved Prompts reads, through `gx_rpc`. What needs the operating system, a CEF page or the desktop's panes answers with a toast.
use std::collections::HashSet;

use ghostex_gx_core::SessionKey;
use gpui::Window;
use serde_json::{Map, Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;

#[allow(dead_code)]
mod projects_lifted {
    use std::collections::HashMap;

    use crate::app::helpers::{gpui_remote_sidebar_project_id_allowed, gpui_sidebar_agent_icon};
    include!(concat!(env!("OUT_DIR"), "/projects_lifted.rs"));
}

impl GhostexGpuiApp {
    pub(crate) fn handle_gpui_app_modal_sidebar_command(
        &mut self,
        message: Value,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(command) = message.get("message").and_then(Value::as_object).cloned() else {
            return;
        };
        let Some(command_type) = command
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return;
        };
        let text = |key: &str| command.get(key).and_then(Value::as_str).map(str::to_string);
        match command_type.as_str() {
            "reviewRemoteRemoval" => {
                if let Some(id) = command.get("machineId").and_then(serde_json::Value::as_str) {
                    self.review_remote_removal(id, cx);
                }
            }
            "openRemoteGraph" => {
                let request =
                    crate::app::window::settings_modal::SettingsOpenRequest::from_open_message(
                        "settings",
                        &serde_json::Value::Object(command.clone()),
                    );
                self.route_remote(request, cx);
            }
            "focusSession" => {
                let Some(session_id) = text("sessionId") else {
                    return;
                };
                let chat_search_query = text("chatSearchQuery")
                    .map(|query| query.trim().to_string())
                    .filter(|query| !query.is_empty());
                let session = self
                    .gx_store
                    .session_key_for_row(&session_id)
                    .or_else(|| SessionKey::parse_sidebar_session_id(&session_id));
                if let Some(session) = session {
                    self.close_gpui_quick_access_window(cx);
                    let preferred = if chat_search_query.is_some() {
                        crate::app::model::GpuiPreferredAgentInterface::Chat
                    } else if self.show_terminal {
                        crate::app::model::GpuiPreferredAgentInterface::Terminal
                    } else {
                        crate::app::model::GpuiPreferredAgentInterface::Chat
                    };
                    let terminal = self.web_surface_is_terminal(&session, preferred);
                    self.web_open_session_in_work_area(session.clone(), terminal, cx);
                    if !terminal
                        && let Some(query) = chat_search_query
                        && let Some((_, view)) = self.native_chats.get(&session).cloned()
                    {
                        let message_id = text("messageId");
                        view.update(cx, |view, cx| {
                            view.open_search_with_query(&query, message_id.as_deref(), cx)
                        });
                    }
                }
            }
            "focusRecentProject" => {
                if let Some(project_id) = text("projectId") {
                    self.close_gpui_quick_access_window(cx);
                    self.gx_store_unified_filter_to_project(&project_id, cx);
                    self.dispatch_gpui_menu_bar_project_activation(&project_id, cx);
                }
            }
            command_type
                if crate::app::gx_store::QUICK_ACCESS_SEARCH_TYPES.contains(&command_type) =>
            {
                self.gx_store_answer_quick_access_search(command_type, &command, cx);
            }
            command_type
                if crate::app::quick_access::open_found::QUICK_ACCESS_FOUND_TYPES
                    .contains(&command_type) =>
            {
                self.open_quick_access_found(command_type, &command, window, cx);
            }
            // Quick Access's Commands rows, as the desktop runs them (`quick_access/commands.rs`).
            command_type
                if crate::app::quick_access::commands::QUICK_ACCESS_COMMAND_ROW_TYPES
                    .contains(&command_type) =>
            {
                self.run_quick_access_command_row(command_type, &command, window, cx);
            }
            // Search by Prompt (the Commands row and the More menu's entry); other hotkey actions need the desktop.
            "runGhostexHotkeyAction" if text("actionId").as_deref() == Some("openSearch") => {
                self.open_app_modal_from_bridge(
                    json!({ "modal": "quickAccess", "type": "open" }),
                    cx,
                );
            }
            "runGhostexHotkeyAction" if text("actionId").as_deref() == Some("openFindPrompts") => {
                self.close_gpui_quick_access_window(cx);
                self.open_app_modal_from_bridge(
                    json!({ "modal": "findPrompts", "type": "open" }),
                    cx,
                );
            }
            "runGhostexHotkeyAction"
                if text("actionId").as_deref() == Some("reopenClosedSession") =>
            {
                self.close_gpui_quick_access_window(cx);
                if let Some(history_id) = self.gx_store_pop_recently_closed_history_id() {
                    self.web_restore_previous_session_from_history(history_id, None, None, cx);
                }
            }
            "runGhostexHotkeyAction"
                if text("actionId")
                    .as_deref()
                    .and_then(ghostex_gx_core::FocusedSessionMenuAction::from_hotkey_action_id)
                    .is_some() =>
            {
                self.close_gpui_quick_access_window(cx);
                if let Some(action) = text("actionId")
                    .as_deref()
                    .and_then(ghostex_gx_core::FocusedSessionMenuAction::from_hotkey_action_id)
                    && let Some(session) = self
                        .open_session
                        .clone()
                        .or_else(|| self.gx_store.core.focus().focused_session.clone())
                {
                    self.gx_store_run_focused_session_menu_action(
                        &session.to_sidebar_session_id(),
                        action,
                        window,
                        cx,
                    );
                }
            }
            // Every other hotkey the page can run (hotkeys.rs), which is also a Commands row.
            "runGhostexHotkeyAction"
                if text("actionId").is_some_and(|action_id| {
                    super::hotkeys::WEB_HOTKEY_ACTION_IDS.contains(&action_id.as_str())
                }) =>
            {
                let action_id = text("actionId").unwrap_or_default();
                self.close_gpui_quick_access_window(cx);
                self.web_run_hotkey_action(&action_id, window, cx);
            }
            "restorePreviousSession" => {
                if let Some(history_id) = text("historyId") {
                    let named = text("title")
                        .filter(|title| !title.trim().is_empty())
                        .map(|title| (title, text("agentIcon")));
                    let found = text("chatSearchQuery").map(|query| (query, text("messageId")));
                    self.web_restore_previous_session_from_history(history_id, named, found, cx);
                }
            }
            "deletePreviousSession" => {
                self.delete_closed_chat(&Value::Object(command.clone()), cx);
            }
            "openBrowserChat" => {
                self.gx_store_run_app_modal_create_command(&command_type, cx);
            }
            // Settings › Accounts' Start chatting, as the desktop runs it.
            "runSidebarAgent" => {
                self.gx_store_run_sidebar_agent_message(&Value::Object(command.clone()), cx);
            }
            "requestRecentProjects" if command.get("machineId").is_none_or(Value::is_null) => {
                self.web_answer_recent_projects(cx);
            }
            "requestStashedPrompts" => self.web_answer_stashed_prompts(&command, cx),
            "requestProjectFiles" => self.gx_store_answer_project_files(&command, cx),
            "requestPreviousSessions" => self.web_answer_previous_sessions(&command, cx),
            "setSessionNote"
            | "renameSession"
            | "scheduleDelayedSend"
            | "postponeDelayedSend"
            | "cancelDelayedSend"
            | "updateCustomSessionTags"
            | "confirmAgentHookLaunch"
            | "removeProject" => {
                self.dispatch_gpui_sidebar_host_message(Value::Object(command), cx);
            }
            "toggleCloseAfterDone" => {
                self.handle_gpui_toggle_close_after_done_command(&command, cx)
            }
            // Run in terminal beside a command Settings shows, and an agent update that asks for the
            // password in a popup, which leaves Settings as it is (the desktop's settings_tools.rs).
            "openShownCommandTerminal" => {
                if let Some(command_id) = text("commandId") {
                    if !command_id.starts_with("agentSystemUpdate:") {
                        self.remove_settings_window(cx);
                    }
                    let args = command.get("args").filter(|args| args.is_object()).cloned();
                    self.gx_store_open_shown_command_terminal(
                        text("machineId"),
                        command_id,
                        args,
                        cx,
                    );
                }
            }
            // Transcript sizes are an optional column; the page leaves them out.
            "openExternalUrl" => {
                if let Some(url) = text("url")
                    .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
                {
                    cx.open_url(&url);
                }
            }
            "requestSessionTranscriptSizes" => {}
            _ => self.dispatch_gpui_workspace_action_toast(
                "info",
                "Not available in the browser",
                "Use this from the Ghostex app.",
                cx,
            ),
        }
    }

    /// Quick Access's Projects: the open projects of this computer's presentation and its parked ones (`/api/listRecentProjects`), in the desktop's `recentProjectsResult` shape.
    fn web_answer_recent_projects(&mut self, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |this, cx| {
            let recent = gx_rpc(None, "/api/listRecentProjects", json!({}))
                .await
                .ok();
            let snapshot = gx_rpc(None, "/api/readPresentationSnapshot", json!({}))
                .await
                .ok()
                .and_then(|result| result.get("snapshot").cloned());
            let mut recent_projects: Vec<Value> = recent
                .as_ref()
                .and_then(|result| result.get("recentProjects"))
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(projects_lifted::gpui_recent_project_from_gxserver)
                        .collect()
                })
                .unwrap_or_default();
            for project in &mut recent_projects {
                project["isOpen"] = Value::Bool(false);
            }
            let recent_ids: HashSet<String> = recent_projects
                .iter()
                .filter_map(|project| project.get("projectId").and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            let mut projects = snapshot
                .as_ref()
                .map(|snapshot| {
                    projects_lifted::gpui_open_projects_from_presentation_snapshot(
                        snapshot, None, None,
                    )
                })
                .unwrap_or_default();
            projects.retain(|project| {
                project
                    .get("projectId")
                    .and_then(Value::as_str)
                    .is_none_or(|project_id| !recent_ids.contains(project_id))
            });
            projects.extend(recent_projects);
            let payload = json!({ "recentProjects": projects, "type": "recentProjectsResult" });
            let _ = this.update(cx, |this, cx| this.quick_access_receive(payload, cx));
        })
        .detach();
    }

    /// Restores one of this computer's closed sessions through `/api/restorePreviousSession`
    /// and opens it in the browser work area (Quick Access > Reopen a Session and Q5426).
    pub(crate) fn web_restore_previous_session_from_history(
        &mut self,
        history_id: String,
        named: Option<(String, Option<String>)>,
        found: Option<(String, Option<String>)>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.gx_store_forget_closed_session_history_id(&history_id);
        let parsed = history_id
            .strip_prefix("gxserver:")
            .and_then(|rest| rest.split_once(':'))
            .filter(|(project_id, session_id)| {
                !project_id.is_empty() && !session_id.is_empty() && !session_id.contains(':')
            })
            .map(|(project_id, session_id)| (project_id.to_string(), session_id.to_string()));
        let Some((project_id, session_id)) = parsed else {
            let notice = ghostex_gx_core::session_link_restore_failed_notice();
            self.dispatch_gpui_workspace_action_toast(
                "warning",
                &notice.title,
                &notice.description,
                cx,
            );
            return;
        };
        let closed = SessionKey::local(project_id.clone(), session_id.clone());
        let reopening = self.gx_store_show_chat_reopening(&closed, named, cx);
        let params = json!({
            "projectId": project_id,
            "reason": "restorePreviousSession",
            "sessionId": session_id,
        });
        cx.spawn(async move |this, cx| {
            let restored = gx_rpc(None, "/api/restorePreviousSession", params)
                .await
                .ok();
            let ids = restored.as_ref().and_then(|result| {
                let new_session_id = result.get("sessionId").and_then(Value::as_str)?;
                let new_project_id = result
                    .get("projectId")
                    .and_then(Value::as_str)
                    .unwrap_or(&project_id);
                Some((new_project_id.to_string(), new_session_id.to_string()))
            });
            let _ = this.update(cx, |this, cx| {
                let Some((restored_project_id, restored_session_id)) = ids else {
                    this.gx_store_chat_was_made(reopening, None, cx);
                    let notice = ghostex_gx_core::session_link_restore_failed_notice();
                    this.dispatch_gpui_workspace_action_toast(
                        "warning",
                        &notice.title,
                        &notice.description,
                        cx,
                    );
                    return;
                };
                let session = SessionKey::local(restored_project_id, restored_session_id);
                if this.gx_store_chat_was_made(reopening, Some(&session), cx) {
                    return;
                }
                let preferred = match this.show_terminal {
                    true => crate::app::model::GpuiPreferredAgentInterface::Terminal,
                    false => crate::app::model::GpuiPreferredAgentInterface::Chat,
                };
                let terminal = this.web_surface_is_terminal(&session, preferred);
                this.web_open_session_in_work_area(session.clone(), terminal, cx);
                if let Some((query, message_id)) = found
                    && let Some((_, view)) = this.native_chats.get(&session).cloned()
                {
                    view.update(cx, |view, cx| {
                        view.open_search_with_query(&query, message_id.as_deref(), cx)
                    });
                }
            });
        })
        .detach();
    }

    /// Quick Access's previous sessions: this computer's `/api/listPreviousSessions` page, in the desktop's `previousSessionsResult` shape (a page reads no remote machine's history).
    fn web_answer_previous_sessions(
        &mut self,
        command: &Map<String, Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let request = projects_lifted::gpui_previous_sessions_request_from_command(command);
        // History of a project the one list merged reads each copy (the desktop's
        // `gpui_project_copies_previous_sessions_result_message`); the page has only this
        // computer, so another computer's copy is one it cannot reach.
        let (local_ids, unreachable): (Vec<String>, Vec<String>) = request
            .project_ids
            .iter()
            .cloned()
            .partition(|id| !id.starts_with("remote:"));
        let unreachable: Vec<String> = unreachable
            .iter()
            .filter_map(|id| id.strip_prefix("remote:")?.split_once(":project:"))
            .map(|(machine, _)| machine.to_string())
            .collect();
        let scoped: Vec<projects_lifted::GpuiPreviousSessionsRequest> =
            if request.project_ids.is_empty() {
                vec![request.clone()]
            } else {
                local_ids
                    .into_iter()
                    .map(|project_id| {
                        let mut scoped = request.clone();
                        scoped.project_id = Some(project_id);
                        scoped
                    })
                    .collect()
            };
        cx.spawn(async move |this, cx| {
            let mut items: Vec<Value> = Vec::new();
            let mut cursor: Option<String> = None;
            let mut projects: Vec<Value> = Vec::new();
            let mut chat_matches: Vec<Value> = Vec::new();
            for scoped in &scoped {
                let params = projects_lifted::gpui_previous_sessions_list_params(scoped);
                let Some(result) = gx_rpc(None, "/api/listPreviousSessions", params).await.ok()
                else {
                    continue;
                };
                items.extend(
                    result
                        .get("results")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(
                            projects_lifted::gpui_gxserver_search_result_to_previous_session_item,
                        ),
                );
                chat_matches.extend(projects_lifted::gpui_chat_matches_from_result(
                    &result, None,
                ));
                if cursor.is_none() {
                    cursor = result
                        .get("cursor")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                }
                projects.extend(
                    result
                        .get("projects")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .cloned(),
                );
            }
            projects_lifted::gpui_sort_previous_session_items_by_closed_time(&mut items);
            let mut payload = projects_lifted::gpui_previous_sessions_result_payload(
                &request.request_id,
                request.query.as_deref(),
                cursor.as_deref(),
                items,
            );
            payload["projects"] = json!(projects);
            if request.chat_search {
                payload["chatMatches"] = json!(chat_matches);
            }
            if !unreachable.is_empty() {
                payload["unreachableMachineIds"] = json!(unreachable);
            }
            let _ = this.update(cx, |this, cx| this.quick_access_receive(payload, cx));
        })
        .detach();
    }

    /// Quick Access's Saved Prompts (`/api/listStashedPrompts`), in the desktop's `stashedPromptsResult` shape.
    fn web_answer_stashed_prompts(
        &mut self,
        command: &Map<String, Value>,
        cx: &mut gpui::Context<Self>,
    ) {
        let request_id = command
            .get("requestId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut params = Map::new();
        if let Some(project_id) = command.get("projectId").and_then(Value::as_str) {
            params.insert("projectId".into(), json!(project_id));
        }
        params.insert(
            "includeRecovery".into(),
            json!(
                command
                    .get("includeRecovery")
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
            ),
        );
        params.insert(
            "includeDelivered".into(),
            json!(
                command
                    .get("includeDelivered")
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
            ),
        );
        cx.spawn(async move |this, cx| {
            let result = gx_rpc(None, "/api/listStashedPrompts", Value::Object(params))
                .await
                .ok();
            let list = |key: &str| {
                result
                    .as_ref()
                    .and_then(|result| result.get(key).cloned())
                    .filter(Value::is_array)
                    .unwrap_or_else(|| Value::Array(Vec::new()))
            };
            let payload = json!({
                "prompts": list("prompts"),
                "requestId": request_id,
                "tags": list("tags"),
                "type": "stashedPromptsResult",
                "deliveredDrafts": result.as_ref().and_then(|result| result.get("deliveredDrafts")),
                "recoveryDrafts": result.as_ref().and_then(|result| result.get("recoveryDrafts")),
                "drafts": result.as_ref().and_then(|result| result.get("drafts")),
            });
            let _ = this.update(cx, |this, cx| this.quick_access_receive(payload, cx));
        })
        .detach();
    }
}
