//! Chat drafts and attachments: attachment picks, image saves, stashes, the draft handoff to the terminal, composer inserts and launch drafts.

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::board_gxserver::project_board_images::*;
use crate::app::helpers::file_dialog::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::prelude::*;
use crate::support_logs;

/// CDXC:Drafts 2026-09-10 DECISION:
/// User: view switches must preserve unsent text with durable identities, acknowledged transfers, and independent recovery history.
/// The composer saves its exact revision before vacating; the server retains recovery after terminal placement, superseding the temporary-stash-only handoff.
#[derive(Clone, Debug)]
pub(crate) struct GpuiSessionChatDraftHandoff {
    /// Exact composer text the terminal must receive.
    pub(crate) content: String,
    pub(crate) handoff_id: String,
    pub(crate) draft_version: Option<serde_json::Value>,
    /// The Saved Prompts row holding the durable copy, when this handoff
    /// created it. `None` means the save matched a prompt the user had already
    /// saved by hand, which must stay in Saved Prompts.
    pub(crate) stashed_prompt_id: Option<String>,
}

/// Next free path in Downloads for `<session>-1.png` without overwriting.
fn session_chat_image_downloads_path(directory: &Path, file_name: &str) -> PathBuf {
    let candidate = directory.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("session");
    let extension = path.extension().and_then(|ext| ext.to_str());
    let (base, mut next) = match stem.rsplit_once('-') {
        Some((base, suffix))
            if !base.is_empty()
                && !suffix.is_empty()
                && suffix.chars().all(|ch| ch.is_ascii_digit()) =>
        {
            (
                base.to_string(),
                suffix.parse::<u32>().unwrap_or(1).saturating_add(1),
            )
        }
        _ => (stem.to_string(), 2),
    };
    loop {
        let numbered = match extension {
            Some(ext) => format!("{base}-{next}.{ext}"),
            None => format!("{base}-{next}"),
        };
        let path = directory.join(&numbered);
        if !path.exists() {
            return path;
        }
        if next == u32::MAX {
            return directory.join(format!("{base}-{next}-{}", next));
        }
        next += 1;
    }
}

impl GhostexGpuiApp {
    pub(crate) fn request_session_chat_attachment_picks(
        &mut self,
        session_id: TerminalSessionId,
        request_id: String,
        directories_only: Option<bool>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(request) = self.begin_session_chat_native_request(session_id) else {
            return;
        };
        let kind = if directories_only == Some(true) {
            FileDialogKind::Folder
        } else {
            FileDialogKind::File
        };
        let receiver =
            cx.prompt_for_paths(Self::attachment_path_prompt_options(true, directories_only));
        cx.spawn(async move |this, cx| {
            let outcome = await_file_dialog(receiver).await;
            let _ = this.update(cx, |this, cx| match outcome {
                FileDialogOutcome::Picked(paths) => {
                    let payload = serde_json::json!({
                        "requestId": request_id,
                        "paths": paths
                            .iter()
                            .map(|path| path.to_string_lossy().to_string())
                            .collect::<Vec<_>>(),
                    });
                    this.deliver_session_chat_native_response(
                        request,
                        "onSessionChatAttachmentsPicked",
                        &payload,
                        cx,
                    );
                }
                FileDialogOutcome::Cancelled => {
                    this.finish_session_chat_native_request(&request);
                }
                FileDialogOutcome::Unavailable(reason) => {
                    this.finish_session_chat_native_request(&request);
                    log_file_dialog_unavailable("sessionChat.pickAttachments", &reason);
                    let instead = if directories_only == Some(true) {
                        "Drag folders onto the chat box instead."
                    } else {
                        "Drag files or folders onto the chat box, or paste them instead."
                    };
                    this.dispatch_gpui_workspace_action_toast_with_details(
                        "warning",
                        kind.title(),
                        instead,
                        &reason,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub(crate) fn request_session_chat_image_save(
        &mut self,
        session_id: TerminalSessionId,
        request_id: String,
        suggested_name: String,
        base64_data: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(request) = self.begin_session_chat_native_request(session_id) else {
            return;
        };
        let bytes = match BASE64_STANDARD.decode(base64_data.as_bytes()) {
            Ok(bytes) => bytes,
            Err(error) => {
                support_logs::append(
                    support_logs::GpuiSupportLog::AppModal,
                    "gpui.sessionChat.imageSaveFailed",
                    serde_json::json!({ "error": error.to_string(), "stage": "decode" }),
                );
                self.dispatch_gpui_workspace_action_toast(
                    "warning",
                    "Image didn't save",
                    "The image couldn't be read.",
                    cx,
                );
                self.deliver_session_chat_native_response(
                    request,
                    "onSessionChatImageSaved",
                    &serde_json::json!({ "requestId": request_id, "error": "The image bytes could not be read." }),
                    cx,
                );
                return;
            }
        };
        // A file name, never a path: the page supplies `<session>-1.png`.
        let file_name = Path::new(&suggested_name)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "session-1.png".to_string());
        let downloads = home_dir().join("Downloads");
        cx.spawn(async move |this, cx| {
            let write_result = (|| -> Result<PathBuf, String> {
                fs::create_dir_all(&downloads).map_err(|error| error.to_string())?;
                let destination = session_chat_image_downloads_path(&downloads, &file_name);
                fs::write(&destination, &bytes).map_err(|error| error.to_string())?;
                Ok(destination)
            })();
            let _ = this.update(cx, |this, cx| match write_result {
                Ok(destination) => {
                    let saved_name = destination
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| file_name.clone());
                    this.dispatch_gpui_workspace_action_toast(
                        "success",
                        "Saved to Downloads",
                        &saved_name,
                        cx,
                    );
                    this.deliver_session_chat_native_response(
                        request,
                        "onSessionChatImageSaved",
                        &serde_json::json!({"requestId": request_id}),
                        cx,
                    );
                }
                Err(error) => {
                    support_logs::append(
                        support_logs::GpuiSupportLog::AppModal,
                        "gpui.sessionChat.imageSaveFailed",
                        serde_json::json!({
                            "error": error,
                            "stage": "write",
                        }),
                    );
                    this.dispatch_gpui_workspace_action_toast_with_details(
                        "warning",
                        "Image didn't save",
                        "The image couldn't be written to Downloads.",
                        &error,
                        cx,
                    );
                    this.deliver_session_chat_native_response(
                        request,
                        "onSessionChatImageSaved",
                        &serde_json::json!({"requestId": request_id, "error": "The image could not be written."}),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub(crate) fn request_session_chat_stash_prompt(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(view) = self.native_chat_view_for_shell_session(session_id) {
            view.update(cx, |view, cx| {
                view.invoke(serde_json::json!({"type":"stash","text":view.draft}), cx)
            });
        }
    }

    /// Returns `(non_cli_mode, is_working)` when the shell session maps to a known presentation row.
    fn session_non_cli_mode_info(&self, session_id: TerminalSessionId) -> Option<(bool, bool)> {
        let presentation = self.gx_store.core.presentation();
        let row = if let Some(key) = self.agents_chat_local_key_for_session(session_id) {
            presentation
                .loaded(&ghostex_gx_core::MachineId::Local)?
                .server_session(&key.project_id, &key.session_id)?
        } else {
            let key = self.agents_chat_remote_key_for_session(session_id)?;
            presentation
                .loaded(&ghostex_gx_core::MachineId::Remote(
                    key.remote_machine_id.clone(),
                ))?
                .server_session(&key.project_id, &key.session_id)?
        };
        Some((row.non_cli_mode, row.activity.as_str() == "working"))
    }

    /// The store's key for the gxserver session behind this tab, on its own machine.
    pub(crate) fn agents_session_store_key(
        &self,
        session_id: TerminalSessionId,
    ) -> Option<ghostex_gx_core::SessionKey> {
        Some(
            match self.workspace_terminal_key_for_shell_session(session_id)? {
                GpuiWorkspaceTerminalSessionKey::Local(key) => {
                    ghostex_gx_core::SessionKey::local(key.project_id, key.session_id)
                }
                GpuiWorkspaceTerminalSessionKey::Remote(key) => key.attention_session_key(),
            },
        )
    }

    /// CDXC:SessionChat 2026-11-25 WHY:
    /// A switch to Native sleeps and wakes the session on gxserver, which kills the attach client
    /// the tab's chat keeps on its terminal. The exit closed the tab, the sidebar's tab list then
    /// opened it again as a plain terminal tab while the row was still asleep, and the user landed
    /// on the sleeping pill and its Resume button instead of the chat. While gxserver says the row
    /// is switching (`switching_host_mode`, server/src/acp/host_mode_switching.rs: any switch,
    /// whoever asked, the bulk "Turn on Native mode" included), a queued switch waits
    /// (`switch_to_native_queued`), or this app's own switch request is out (which also covers a
    /// gxserver from before the flag), the workspace keeps the tab, its chat view and its viewer
    /// recipe (gpui_engine_terminal_sync.rs), the way a Full Reload keeps its row's tab. This
    /// replaces the first version of this fix, which saw only this app's own and queued switches.
    pub(crate) fn agents_session_switching_host_mode(&self, session_id: TerminalSessionId) -> bool {
        let Some(key) = self.agents_session_store_key(session_id) else {
            return false;
        };
        self.gx_store.switching_host_sessions.contains(&key)
            || self
                .gx_store
                .core
                .presentation()
                .session(&key)
                .is_some_and(|row| row.switching_host_mode || row.switch_to_native_queued)
    }

    /// Asks for confirmation before switching a Non-CLI session into Agent CLI (Terminal) view.
    /// Returns `true` if a confirmation dialog was opened and the caller should wait for it.
    /// `stay_in_chat` is the chat's own Switch to Terminal-based (its Terminal View button, the
    /// `•••` row, the view toggle): the session keeps its chat view and the chat box keeps its
    /// draft. Without it (a model picked in the CLI, the core's own `switchToTerminal`) the tab
    /// shows the terminal afterwards, where that work happens.
    pub(crate) fn ask_and_switch_non_cli_session_to_terminal(
        &mut self,
        session_id: TerminalSessionId,
        stay_in_chat: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some((true, is_working)) = self.session_non_cli_mode_info(session_id) else {
            return false;
        };
        // Regular offers no Switch to Terminal-based (CDXC:Experience 2026-12-03 in
        // packages/settings-catalog/src/experience.rs): the chat core already drops its rows and
        // buttons, and a hotkey or menu that still asks is told why.
        if !ghostex_settings_catalog::agents_in_terminal::shown(
            crate::shared_settings::shared_sidebar_settings_snapshot().object(),
        ) {
            self.dispatch_gpui_workspace_action_toast(
                "info",
                ghostex_settings_catalog::agents_in_terminal::SWITCH_NOT_OFFERED_TITLE,
                ghostex_settings_catalog::agents_in_terminal::SWITCH_NOT_OFFERED_DETAIL,
                cx,
            );
            return true;
        }
        let confirmation = if is_working {
            ghostex_gx_core::CloseConfirmation {
                title: "Interrupt and switch to Terminal-based?".to_string(),
                message: "This session is running in Native mode and currently working. Switching to Terminal-based is not instant: Ghostex will interrupt the active turn and reopen the agent in Terminal-based mode.".to_string(),
                confirm_label: "Interrupt & Switch".to_string(),
            }
        } else {
            ghostex_gx_core::CloseConfirmation {
                title: "Switch to Terminal-based?".to_string(),
                message: "This session is running in Native mode. Switching to Terminal-based is not instant: Ghostex will stop the Native host and reopen the agent in Terminal-based mode.".to_string(),
                confirm_label: "Switch to Terminal-based".to_string(),
            }
        };
        // Confirm acts on this tab's session even when another project is shown by then, whose
        // tabs reuse its number; with its project gone from screen there is nothing to switch.
        let chat = self.workspace_terminal_key_for_shell_session(session_id);
        self.gx_store_confirm_in_app(
            confirmation,
            Box::new(move |app, cx| {
                if let Some(session_id) = chat
                    .as_ref()
                    .and_then(|chat| app.shell_session_if_still(session_id, chat))
                {
                    app.confirm_switch_session_non_cli_to_terminal(session_id, stay_in_chat, cx);
                }
            }),
            cx,
        );
        true
    }

    fn start_session_chat_draft_handoff_for_terminal(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(view) = self.native_chat_views.get(&session_id).cloned()
            && !view.read(cx).draft.is_empty()
        {
            if !ghostex_gx_chat_core::composer::secret_like::has_key_fragment(&view.read(cx).draft)
            {
                self.pending_session_chat_draft_handoffs.insert(session_id);
            }
            view.update(cx, |view, cx| {
                view.invoke(
                    serde_json::json!({
                        "type": "handoff",
                        "text": view.draft,
                        "draftVersion": {
                            "draftId": view.draft_id,
                            "revision": view.draft_revision
                        }
                    }),
                    cx,
                )
            });
        }
    }

    fn confirm_switch_session_non_cli_to_terminal(
        &mut self,
        session_id: TerminalSessionId,
        stay_in_chat: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.session_shows_chat(session_id, cx) {
            return;
        }
        let request = if let Some(key) = self.agents_chat_local_key_for_session(session_id) {
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
                "interrupt": true,
                "source": "more_menu",
                "client": "desktop",
            });
            cx.background_executor().spawn(async move {
                gpui_gxserver_rpc_result(
                    "/api/switchSessionAcpToCli",
                    &params,
                    std::time::Duration::from_secs(20),
                )
            })
        } else if let Some(key) = self.agents_chat_remote_key_for_session(session_id)
            && let Some(target) = self.gpui_remote_gxserver_request_target(&key.remote_machine_id)
        {
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
                "interrupt": true,
                "source": "more_menu",
                "client": "desktop",
            });
            cx.background_executor().spawn(async move {
                gpui_remote_gxserver_rpc_result(
                    &target,
                    "/api/switchSessionAcpToCli",
                    &params,
                    std::time::Duration::from_secs(20),
                )
            })
        } else {
            // No gxserver session behind the tab any more, so nothing to switch: the plain view
            // switch the Terminal View button makes, draft and all.
            if stay_in_chat {
                self.start_session_chat_draft_handoff_for_terminal(session_id, cx);
            }
            self.toggle_agents_session_chat_mode(session_id, cx);
            return;
        };
        // The tab by computer, project and session: another project shown meanwhile reuses its
        // number.
        let chat = self.workspace_terminal_key_for_shell_session(session_id);
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |this, cx| match result {
                /*
                CDXC:SessionChat 2026-11-25 DECISION:
                User: switching a chat to Terminal-based "shows the terminal view, but it should show the chat view". The chat's own Switch to Terminal-based keeps the session in its chat view, now over the Terminal-based agent with the same conversation, and the chat box keeps its draft; it used to flip the tab to the terminal and hand the draft to it, which also put up the sleeping pill and its Resume button while the terminal came back. A switch made to work in the CLI (a model picked there, the core's `switchToTerminal`) still shows the terminal.
                */
                Ok(_) => {
                    let shown = chat
                        .as_ref()
                        .and_then(|chat| this.shell_session_if_still(session_id, chat));
                    if !stay_in_chat
                        && let Some(session_id) = shown
                        && this.session_shows_chat(session_id, cx)
                    {
                        this.toggle_agents_session_chat_mode(session_id, cx);
                    }
                }
                Err(error) => {
                    this.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Could not switch to Terminal-based",
                        &error,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Asks for confirmation (with the Q4769 "Use Native for new chats with <agent>" checkbox)
    /// before switching a Terminal session into Native mode.
    pub(crate) fn ask_and_switch_session_to_native(
        &mut self,
        session_id: TerminalSessionId,
        family: String,
        agent_name: String,
        native_default: bool,
        working: bool,
        source: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        let is_working = working
            || self
                .session_non_cli_mode_info(session_id)
                .is_some_and(|(_, busy)| busy);
        let message = if is_working {
            format!(
                "{agent_name} is replying now. Ghostex will switch to Native mode automatically as soon as this reply finishes, keeping your chat history."
            )
        } else {
            format!(
                "Ghostex will reopen {agent_name} in Native mode. Your chat history stays, and you can switch back to Terminal-based anytime."
            )
        };
        let confirmation = ghostex_gx_core::CloseConfirmation {
            title: "Switch to Native?".to_string(),
            message,
            confirm_label: "Switch to Native".to_string(),
        };
        let checkbox = (!native_default)
            .then(|| (format!("Use Native for new chats with {agent_name}"), true));
        // As in `ask_and_switch_non_cli_session_to_terminal`: by the session, not its tab number.
        let chat = self.workspace_terminal_key_for_shell_session(session_id);
        self.gx_store_confirm_with_checkbox(
            confirmation,
            checkbox,
            true,
            Box::new(move |app, use_as_default, cx| {
                let Some(session_id) = chat
                    .as_ref()
                    .and_then(|chat| app.shell_session_if_still(session_id, chat))
                else {
                    return;
                };
                app.confirm_switch_session_to_native(
                    session_id,
                    family,
                    use_as_default,
                    source,
                    cx,
                );
            }),
            cx,
        );
    }

    fn confirm_switch_session_to_native(
        &mut self,
        session_id: TerminalSessionId,
        family: String,
        use_as_default: bool,
        source: &'static str,
        cx: &mut gpui::Context<Self>,
    ) {
        let is_remote = self.agents_chat_local_key_for_session(session_id).is_none();
        if use_as_default && !family.is_empty() {
            if !is_remote {
                let mut modes = crate::shared_settings::shared_sidebar_settings_snapshot()
                    .object()
                    .get("agentSessionMode")
                    .and_then(serde_json::Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                modes.insert(family.clone(), serde_json::json!("non-cli"));
                self.handle_gpui_app_modal_update_settings_patch_message(
                    &serde_json::json!({
                        "patch": { "agentSessionMode": modes },
                        "source": "chat:switchToNative",
                        "type": "updateSettingsPatch",
                    }),
                    cx,
                );
            } else if let Some(key) = self.agents_chat_remote_key_for_session(session_id)
                && let Some(target) =
                    self.gpui_remote_gxserver_request_target(&key.remote_machine_id)
            {
                let family = family.clone();
                cx.background_executor()
                    .spawn(async move {
                        let mut modes = gpui_remote_gxserver_rpc_result(
                            &target,
                            "/api/readSharedSettings",
                            &serde_json::json!({}),
                            std::time::Duration::from_secs(10),
                        )
                        .ok()
                        .and_then(|res| {
                            res.get("settings")
                                .and_then(|s| s.get("agentSessionMode"))
                                .and_then(serde_json::Value::as_object)
                                .cloned()
                        })
                        .unwrap_or_default();
                        modes.insert(family, serde_json::json!("non-cli"));
                        let _ = gpui_remote_gxserver_rpc_result(
                            &target,
                            "/api/dispatchRendererCommand",
                            &serde_json::json!({
                                "action": "updateSettingsPatch",
                                "payload": {
                                    "patch": { "agentSessionMode": modes },
                                    "source": "chat:switchToNative",
                                },
                            }),
                            std::time::Duration::from_secs(10),
                        );
                    })
                    .detach();
            }
        }
        let request = if let Some(key) = self.agents_chat_local_key_for_session(session_id) {
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
                "source": source,
                "client": "desktop",
            });
            cx.background_executor().spawn(async move {
                gpui_gxserver_rpc_result(
                    "/api/switchSessionCliToAcp",
                    &params,
                    std::time::Duration::from_secs(20),
                )
            })
        } else if let Some(key) = self.agents_chat_remote_key_for_session(session_id)
            && let Some(target) = self.gpui_remote_gxserver_request_target(&key.remote_machine_id)
        {
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
                "source": source,
                "client": "desktop",
            });
            cx.background_executor().spawn(async move {
                gpui_remote_gxserver_rpc_result(
                    &target,
                    "/api/switchSessionCliToAcp",
                    &params,
                    std::time::Duration::from_secs(20),
                )
            })
        } else {
            self.dispatch_gpui_workspace_action_toast(
                "error",
                "Could not switch to Native",
                "This chat is not connected right now.",
                cx,
            );
            return;
        };
        // Held until gxserver answers, which is after its sleep and wake, so the tab and its chat
        // view outlive the attach client the sleep kills (`agents_session_switching_host_mode`).
        let switching = self.agents_session_store_key(session_id);
        if let Some(key) = switching.clone() {
            self.gx_store.switching_host_sessions.push(key);
        }
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |this, _| {
                if let Some(key) = switching.as_ref() {
                    let held = &mut this.gx_store.switching_host_sessions;
                    if let Some(index) = held.iter().position(|held| held == key) {
                        held.remove(index);
                    }
                }
            });
            let _ = this.update(cx, |this, cx| match result {
                Ok(value) => {
                    if value.get("queued").and_then(serde_json::Value::as_bool) == Some(true) {
                        this.dispatch_gpui_workspace_action_toast(
                            "info",
                            "Switch to Native",
                            ghostex_gx_chat_core::extras::native_switch::queued_reason(
                                value.get("wait").and_then(serde_json::Value::as_str),
                            ),
                            cx,
                        );
                    } else if value.get("switched").and_then(serde_json::Value::as_bool)
                        != Some(true)
                    {
                        let reason = value
                            .get("reason")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("This chat could not switch to Native right now.");
                        this.dispatch_gpui_workspace_action_toast(
                            "warning",
                            "Could not switch to Native",
                            reason,
                            cx,
                        );
                    }
                }
                Err(error) => {
                    this.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Could not switch to Native",
                        &error,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub(crate) fn cancel_switch_session_to_native(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        let request = if let Some(key) = self.agents_chat_local_key_for_session(session_id) {
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
                "cancel": true,
            });
            cx.background_executor().spawn(async move {
                gpui_gxserver_rpc_result(
                    "/api/switchSessionCliToAcp",
                    &params,
                    std::time::Duration::from_secs(10),
                )
            })
        } else if let Some(key) = self.agents_chat_remote_key_for_session(session_id)
            && let Some(target) = self.gpui_remote_gxserver_request_target(&key.remote_machine_id)
        {
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
                "cancel": true,
            });
            cx.background_executor().spawn(async move {
                gpui_remote_gxserver_rpc_result(
                    &target,
                    "/api/switchSessionCliToAcp",
                    &params,
                    std::time::Duration::from_secs(10),
                )
            })
        } else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Err(error) = request.await {
                let _ = this.update(cx, |this, cx| {
                    this.dispatch_gpui_workspace_action_toast(
                        "error",
                        "Could not cancel switch",
                        &error,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    pub(crate) fn dismiss_native_switch_offer(
        &mut self,
        session_id: TerminalSessionId,
        family: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((canonical, _)) =
            ghostex_gx_chat_core::extras::native_switch::canonical_native_agent(&family)
        else {
            return;
        };
        if self.agents_chat_local_key_for_session(session_id).is_some() {
            let mut families: Vec<String> =
                crate::shared_settings::shared_sidebar_settings_snapshot()
                    .object()
                    .get("nativeSwitchOfferDismissedAgents")
                    .and_then(serde_json::Value::as_str)
                    .map(|raw| {
                        raw.split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
            if !families.iter().any(|existing| existing == canonical) {
                families.push(canonical.to_string());
            }
            self.handle_gpui_app_modal_update_settings_patch_message(
                &serde_json::json!({
                    "patch": { "nativeSwitchOfferDismissedAgents": families.join(",") },
                    "source": "chat:nativeSwitchOfferDismiss",
                    "type": "updateSettingsPatch",
                }),
                cx,
            );
        } else if let Some(key) = self.agents_chat_remote_key_for_session(session_id)
            && let Some(target) = self.gpui_remote_gxserver_request_target(&key.remote_machine_id)
        {
            let canonical = canonical.to_string();
            cx.background_executor()
                .spawn(async move {
                    let mut families: Vec<String> = gpui_remote_gxserver_rpc_result(
                        &target,
                        "/api/readSharedSettings",
                        &serde_json::json!({}),
                        std::time::Duration::from_secs(10),
                    )
                    .ok()
                    .and_then(|res| {
                        res.get("settings")
                            .and_then(|s| s.get("nativeSwitchOfferDismissedAgents"))
                            .and_then(serde_json::Value::as_str)
                            .map(|raw| {
                                raw.split(',')
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                                    .collect()
                            })
                    })
                    .unwrap_or_default();
                    if !families.iter().any(|existing| existing == &canonical) {
                        families.push(canonical);
                    }
                    let _ = gpui_remote_gxserver_rpc_result(
                        &target,
                        "/api/dispatchRendererCommand",
                        &serde_json::json!({
                            "action": "updateSettingsPatch",
                            "payload": {
                                "patch": { "nativeSwitchOfferDismissedAgents": families.join(",") },
                                "source": "chat:nativeSwitchOfferDismiss",
                            },
                        }),
                        std::time::Duration::from_secs(10),
                    );
                })
                .detach();
        }
    }

    pub(crate) fn request_session_chat_handoff_to_terminal(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        // This is the Chat View button's directional command, not the shared
        // toggle hotkey. Its host message crosses an async hop, so it
        // may arrive after a newer native Chat View click has already switched
        // the session back from terminal. Ignore that stale request instead of
        // toggling from whichever state happens to be current when it lands.
        if !self.agents_chat_mode_sessions.contains(&session_id) {
            return;
        }
        #[cfg(not(ghostex_web))]
        if let Some(key) = self.agents_chat_remote_key_for_session(session_id)
            && self.offer_link_access(&key.remote_machine_id, cx)
        {
            return;
        }
        if self.ask_and_switch_non_cli_session_to_terminal(session_id, true, cx) {
            return;
        }
        if let Some(view) = self.native_chat_views.get(&session_id).cloned()
            && !view.read(cx).draft.is_empty()
        {
            // Text holding a key stays in the chat box: the chat core refuses to hand it to the
            // terminal and says so, so no handoff waits here (CDXC:Secrets 2026-11-19 in
            // packages/gx-chat-core/src/composer/draft_sync.rs).
            if !ghostex_gx_chat_core::composer::secret_like::has_key_fragment(&view.read(cx).draft)
            {
                self.pending_session_chat_draft_handoffs.insert(session_id);
            }
            view.update(cx, |view, cx| view.invoke(serde_json::json!({"type":"handoff","text":view.draft,"draftVersion":{"draftId":view.draft_id,"revision":view.draft_revision}}), cx));
        }
        self.toggle_agents_session_chat_mode(session_id, cx);
    }

    /// Release a legacy temporary stash after placement; the independent draft journal remains until submission or explicit discard.
    pub(crate) fn release_session_chat_draft_handoff_stash(
        &self,
        handoff: GpuiSessionChatDraftHandoff,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(prompt_id) = handoff.stashed_prompt_id else {
            return;
        };
        cx.background_executor()
            .spawn(async move {
                let _ = gpui_gxserver_rpc_result(
                    "/api/deleteStashedPrompt",
                    &serde_json::json!({ "promptId": prompt_id }),
                    std::time::Duration::from_secs(5),
                );
            })
            .detach();
    }

    /*
    CDXC:Drafts 2026-08-24:
    Delivery of a handed-off draft, decoupled from the focus-handoff drains:
    those run once per remount and always before the chat page's async
    save-then-clear answers, so a record parked after the drain used to wait,
    invisible, for a second view switch. This follows the pane's CURRENT
    owner: a session already back in chat mode gets the draft returned to the
    composer instead of a paste into a terminal the user is no longer looking
    at. Returns true when nothing is pending any more (delivered, or moved
    back to chat); false means the record stayed parked and a retry may help.
    The remove-after-success shape is load-bearing — the record points at the
    draft's durable Saved Prompts row, and only a confirmed terminal paste may
    delete that row.
    */
    pub(crate) fn deliver_pending_session_terminal_composer_insert(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(handoff) = self
            .pending_session_terminal_composer_insert
            .get(&session_id)
            .cloned()
        else {
            return true;
        };
        if self.agents_chat_mode_sessions.contains(&session_id) {
            // The draft goes back where the user is. The Saved Prompts row
            // stays: reaching the composer is not a confirmed terminal paste.
            self.pending_session_terminal_composer_insert
                .remove(&session_id);
            self.pending_session_chat_draft_handoffs.remove(&session_id);
            self.pending_session_chat_received_drafts.insert(session_id, serde_json::json!({"content":handoff.content,"draftVersion":handoff.draft_version,"handoffId":handoff.handoff_id}));
            self.deliver_pending_session_chat_received_draft(session_id, cx);
            self.schedule_session_chat_received_draft_delivery(session_id, cx);
            return true;
        }
        self.dispatch_session_chat_terminal_draft_handoff(session_id, handoff, cx)
    }

    /*
    A terminal surface can still be remounting when the draft handoff answer
    arrives; surface reconciliation is event-driven, so poll briefly instead
    of waiting for the next unrelated event. Running out of attempts leaves
    the record parked (and the draft in Saved Prompts) for the next focus
    handoff or return to chat — never dropped.
    */
    pub(crate) fn schedule_pending_session_terminal_composer_insert_delivery(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            for _ in 0..PENDING_TERMINAL_COMPOSER_INSERT_MAX_ATTEMPTS {
                cx.background_executor()
                    .timer(PENDING_TERMINAL_COMPOSER_INSERT_RETRY_INTERVAL)
                    .await;
                match this.update(cx, |this, cx| {
                    this.deliver_pending_session_terminal_composer_insert(session_id, cx)
                }) {
                    Ok(false) => {}
                    // Delivered, moved back to chat, or the app is gone.
                    _ => return,
                }
            }
        })
        .detach();
    }

    pub(crate) fn insert_prompt_into_session_chat(
        &mut self,
        session_id: TerminalSessionId,
        content: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(view) = self.native_chat_view_for_shell_session(session_id) else {
            return false;
        };
        if !view.read(cx).composer_ready {
            self.hold_for_session_chat_composer(session_id, content);
            return true;
        }
        view.update(cx, |view, cx| view.insert_prompt(content, cx));
        true
    }

    /// Adds `content` after what is in the session's chat box; before the chat box is ready it
    /// joins whatever is already waiting to go in.
    ///
    /// CDXC:Drafts 2026-10-25 WHY:
    /// The view's own `composer_ready` decides, not `session_chat_composer_ready_sessions`: a
    /// prewarmed view reports ready before its session is in Chat, so that set could miss a
    /// composer the user was typing in, and every comment was held until the next click.
    /// `session_id` may be a side chat's (a Live page opened from one names it), whose view lives
    /// beside the Agents tabs' (`native_chat_view_for_shell_session`).
    pub(crate) fn append_to_session_chat_composer(
        &mut self,
        session_id: TerminalSessionId,
        content: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let view = self
            .native_chat_view_for_shell_session(session_id)
            .filter(|view| view.read(cx).composer_ready);
        match view {
            Some(view) if self.island_out_of_sight(session_id) => {
                view.update(cx, |view, cx| view.append_prompt_without_focus(content, cx));
            }
            Some(view) => view.update(cx, |view, cx| view.append_prompt(content, cx)),
            None => self.hold_for_session_chat_composer(session_id, content),
        }
    }

    /// Puts text held for the session's chat box (`hold_for_session_chat_composer`) after what the
    /// chat box holds, once it is ready; until then the text stays held.
    ///
    /// CDXC:Drafts 2026-10-25 WHY:
    /// Held text is appended, never swapped in for the draft: replacing it wiped every comment
    /// already in the chat box and the text the user had typed.
    pub(crate) fn deliver_held_session_chat_composer_text(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(key) = self
            .workspace_terminal_key_for_shell_session(session_id)
            .filter(|key| {
                self.pending_session_chat_composer_insert.contains_key(key)
                    || self.session_chat_openings.contains_key(key)
            })
        else {
            return;
        };
        let Some(view) = self
            .native_chat_view_for_shell_session(session_id)
            .filter(|view| view.read(cx).composer_ready)
        else {
            return;
        };
        let elsewhere = self.island_without_keyboard(session_id);
        let opening = self.session_chat_openings.remove(&key);
        if let Some(opening) = &opening {
            view.update(cx, |view, cx| {
                view.open_with(&opening.starts, &opening.typed, !elsewhere, cx)
            });
        }
        let held = self.pending_session_chat_composer_insert.remove(&key);
        if let Some(content) = &held {
            view.update(cx, |view, cx| match elsewhere {
                true => view.append_prompt_without_focus(content, cx),
                false => view.append_prompt(content, cx),
            });
        }
        if opening.is_some() || held.is_some() {
            self.help_chat_timing_tab_step(
                session_id,
                "draftInComposer",
                serde_json::json!({ "held": true }),
            );
        }
    }

    /// Keeps `content` for a chat box that cannot take it yet, after whatever already waits there.
    /// A tab with no gxserver session behind it has no chat box to wait for.
    pub(crate) fn hold_for_session_chat_composer(
        &mut self,
        session_id: TerminalSessionId,
        content: &str,
    ) {
        if let Some(key) = self.workspace_terminal_key_for_shell_session(session_id) {
            self.hold_for_chat_composer_of(key, content);
        }
    }

    /// The same for the chat `key` names, which may be in a project that is not shown now.
    pub(crate) fn hold_for_chat_composer_of(
        &mut self,
        key: GpuiWorkspaceTerminalSessionKey,
        content: &str,
    ) {
        hold_composer_text(&mut self.pending_session_chat_composer_insert, key, content);
    }

    /// Keeps the text a chat was made with until its box is ready.
    pub(crate) fn chat_starts_with(&mut self, key: GpuiWorkspaceTerminalSessionKey, content: &str) {
        let opening = self.session_chat_openings.entry(key).or_default();
        opening.starts = ghostex_gx_chat_core::composer::review_comments::append_to_draft(
            &opening.starts,
            content,
        );
    }

    /// `session_id` when it still names the session `key` names. A tab's number restarts in every
    /// project, so after a wait (a gxserver answer, a confirmation) it may name another project's
    /// tab; with the session's own project no longer shown this is `None`.
    pub(crate) fn shell_session_if_still(
        &self,
        session_id: TerminalSessionId,
        key: &GpuiWorkspaceTerminalSessionKey,
    ) -> Option<TerminalSessionId> {
        (self
            .workspace_terminal_key_for_shell_session(session_id)
            .as_ref()
            == Some(key))
        .then_some(session_id)
    }
}

/// What the box of a chat opens with.
#[derive(Default)]
pub(crate) struct ChatOpening {
    /// The text the chat was made with.
    pub(crate) starts: String,
    /// What was typed for it before it had a box.
    pub(crate) typed: String,
}

/// `content` joined after the text already held under `key`.
fn hold_composer_text<K: std::hash::Hash + Eq>(
    held: &mut HashMap<K, String>,
    key: K,
    content: &str,
) {
    let waiting = held.entry(key).or_default();
    *waiting = ghostex_gx_chat_core::composer::review_comments::append_to_draft(waiting, content);
}

#[cfg(test)]
mod held_composer_text_tests {
    use super::hold_composer_text;
    use std::collections::HashMap;

    #[test]
    fn every_held_text_joins_the_one_before() {
        let mut held = HashMap::new();
        hold_composer_text(&mut held, 1, "[README.md L7](ghostex-comment:a)");
        hold_composer_text(&mut held, 1, "[greet.py L18](ghostex-comment:b)");
        hold_composer_text(&mut held, 2, "other chat");
        hold_composer_text(&mut held, 1, "a note");
        assert_eq!(
            held[&1],
            "[README.md L7](ghostex-comment:a) [greet.py L18](ghostex-comment:b)\n\na note"
        );
        assert_eq!(held[&2], "other chat");
    }
}

/*
CDXC:Drafts 2026-09-02:
A session that opens straight in Chat asks the daemon for the first-input
draft it was created with (a continued chat stages its transcript mention this
way) BEFORE that draft is typed into the terminal Chat parks behind it. The
daemon flips the marker so the terminal typing then does nothing, and the text
lands in the chat composer through the same queued insert the terminal → chat
transfer uses, so it survives a composer that is not mounted yet. A daemon
predating the endpoint answers not-found and nothing happens, which is exactly
the previous behaviour.
*/
impl GhostexGpuiApp {
    pub(crate) fn request_session_chat_launch_draft(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        // The chat the answer belongs to, by computer, project and session: the user may move to
        // another project while gxserver answers, and its tabs reuse this tab's number.
        let Some(chat) = self.workspace_terminal_key_for_shell_session(session_id) else {
            return;
        };
        let request = if let Some(key) = self.agents_chat_local_key_for_session(session_id) {
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
            });
            cx.background_executor().spawn(async move {
                gpui_gxserver_rpc_result(
                    "/api/claimSessionChatLaunchDraft",
                    &params,
                    GPUI_SESSION_CHAT_DRAFT_TRANSFER_TIMEOUT,
                )
            })
        } else {
            let Some(key) = self.agents_chat_remote_key_for_session(session_id) else {
                return;
            };
            let Some(target) = self.gpui_remote_gxserver_request_target(&key.remote_machine_id)
            else {
                return;
            };
            let params = serde_json::json!({
                "projectId": key.project_id,
                "sessionId": key.session_id,
            });
            cx.background_executor().spawn(async move {
                gpui_remote_gxserver_rpc_result(
                    &target,
                    "/api/claimSessionChatLaunchDraft",
                    &params,
                    GPUI_SESSION_CHAT_DRAFT_TRANSFER_TIMEOUT,
                )
            })
        };
        cx.spawn(async move |this, cx| {
            let Ok(result) = request.await else {
                let _ = this.update(cx, |this, _| {
                    this.help_chat_timing_tab_step(
                        session_id,
                        "draftClaimUnanswered",
                        serde_json::json!({}),
                    )
                });
                return;
            };
            let content = result
                .get("content")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let _ = this.update(cx, |this, _| {
                this.help_chat_timing_tab_step(
                    session_id,
                    "draftClaimed",
                    serde_json::json!({ "claimed": !content.is_empty() }),
                )
            });
            if content.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                match this.shell_session_if_still(session_id, &chat) {
                    Some(session_id) => {
                        this.deliver_session_chat_composer_insert(session_id, content, cx)
                    }
                    // Its project was left meanwhile. gxserver has handed the draft over, so it
                    // waits for this chat's box when the project is shown again.
                    None => this.chat_starts_with(chat, &content),
                }
            });
        })
        .detach();
    }
}
