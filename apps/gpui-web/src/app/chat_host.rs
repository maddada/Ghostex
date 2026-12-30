//! What the page does for a chat view's app-shell requests. The chat itself (its socket, storage and timers) is the desktop's Rust chat host in `app/gx_chat/`, run on the page's thread; a view only hands the app its presentation cache and the host actions a shell performs.
use ghostex_gx_core::SessionKey;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// A chat view's `broker` request, which is only ever the presentation cache the next view of the session opens from.
    pub(crate) fn web_relay_chat_broker(&mut self, session: &SessionKey, message: &Value) {
        if message["method"] == "presentation" {
            self.chat_presentations
                .insert(session.clone(), message["params"]["state"].clone());
        }
    }

    /// The desktop's `receive_session_chat_host_action` (`app/session_chat/host_actions.rs`) for a page: every action it answers is answered here, by the same store handler where the page has one and by a toast where it needs the desktop (a pane, a native panel, a Code or Docs view, a CEF dialog).
    pub(crate) fn web_chat_host_action(
        &mut self,
        session: &SessionKey,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) {
        match message["type"].as_str() {
            Some("toast") => {
                // A chat's Undo toast (native_chat/work_cards/header.rs `sync_inbox_undo_toast`): its
                // Undo runs in this session's chat view.
                if message.get("chatUndo").is_some_and(Value::is_object) {
                    if let Some((_, chat)) = self.native_chats.get(session).cloned() {
                        self.receive_chat_undo_toast(message, chat.downgrade(), cx);
                    }
                    return;
                }
                self.receive_gpui_app_toast_bridge_message(message, cx);
                return;
            }
            // Settings, a diagram, a table or an agent's page: the page's modal door opens what it
            // can and says which it cannot.
            Some("open") => {
                self.open_app_modal_from_bridge(message.clone(), cx);
                return;
            }
            // A shared row of the chat box ⋯ (Copy, Tag As, Close, …): the sidebar menu's own row
            // for this session, run as the sidebar runs it (gx-core sidebar_menu/layout.rs).
            Some("sidebarMenuCommand") => {
                if let Some(command) = message.get("command") {
                    self.dispatch_native_sidebar_ui(command.clone(), cx);
                }
                return;
            }
            _ => {}
        }
        if self.web_chat_session_control(session, message, cx) {
            return;
        }
        match message["action"]
            .as_str()
            .or_else(|| message["method"].as_str())
        {
            // The composer's terminal button: the same session, as a terminal. For Native
            // sessions, ask for confirmation (warning if a turn is active) before switching the
            // host into interactive Terminal mode, matching desktop.
            Some(action @ ("terminalView" | "switchToTerminal")) => {
                // The chat's own Switch to Terminal-based stays in the chat; the core's
                // `switchToTerminal` asks for the terminal to work there (desktop's `stay_in_chat`).
                let stay_in_chat = action == "terminalView";
                let non_cli_info = self
                    .gx_store
                    .core
                    .presentation()
                    .loaded(&session.machine)
                    .and_then(|loaded| {
                        loaded.server_session(&session.project_id, &session.session_id)
                    })
                    .filter(|row| row.non_cli_mode)
                    .map(|row| row.activity.as_str() == "working");
                if let Some(is_working) = non_cli_info {
                    // Not offered while agents in the terminal are hidden (CDXC:Experience 2026-12-27
                    // in packages/settings-catalog/src/agents_in_terminal.rs), as on the desktop.
                    if !ghostex_settings_catalog::agents_in_terminal::shown(
                        crate::shared_settings::shared_sidebar_settings_snapshot().object(),
                    ) {
                        self.dispatch_gpui_app_modal_toast(
                            "info",
                            ghostex_settings_catalog::agents_in_terminal::SWITCH_NOT_OFFERED_TITLE,
                            ghostex_settings_catalog::agents_in_terminal::SWITCH_NOT_OFFERED_DETAIL,
                            cx,
                        );
                        return;
                    }
                    let remote_target = match &session.machine {
                        ghostex_gx_core::MachineId::Local => Ok(None),
                        ghostex_gx_core::MachineId::Remote(machine_id) => self
                            .gpui_remote_gxserver_request_target(machine_id)
                            .map(Some)
                            .ok_or_else(|| {
                                "Switching a remote Native session to Terminal-based is not available in the web build yet."
                                    .to_string()
                            }),
                    };
                    let target = match remote_target {
                        Ok(target) => target,
                        Err(message) => {
                            self.dispatch_gpui_app_modal_toast(
                                "warning",
                                "Could not switch to Terminal-based",
                                &message,
                                cx,
                            );
                            return;
                        }
                    };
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
                    let params = json!({
                        "projectId": session.project_id,
                        "sessionId": session.session_id,
                        "interrupt": true,
                    });
                    self.gx_store_confirm_in_app(
                        confirmation,
                        Box::new(move |app, cx| {
                            app.web_confirm_switch_non_cli_to_terminal(
                                target,
                                params,
                                stay_in_chat,
                                cx,
                            );
                        }),
                        cx,
                    );
                } else {
                    self.web_show_terminal(true, cx);
                }
            }
            // Copy Report's last step: Send Bug / Feedback with its agent switch on.
            Some("sendFeedback") => {
                let collect_with_agent = message["collectWithAgent"] == true
                    || message["params"]["collectWithAgent"] == true;
                self.open_gpui_feedback_modal(collect_with_agent, cx);
            }
            // A row of a coordinator's Threads panel: that thread's chat, on the same machine.
            // gxserver resumed it first when it was closed (`openCoordinatorThread`). An agent
            // message card's session-name pill opens the other session's chat the same way.
            Some("openCoordinatorThread" | "openAgentSession") => {
                let text = |key: &str| {
                    message[key]
                        .as_str()
                        .or_else(|| message["params"][key].as_str())
                        .map(str::to_string)
                };
                if let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId"))
                {
                    // A coordinator's worker on another computer names that computer's gxserver;
                    // this build streams only its own computer (and Cloud Boxes), so a worker
                    // elsewhere is not opened as a session of the same ids here.
                    let on_server = match text("serverId").filter(|id| !id.is_empty()) {
                        Some(server_id) => {
                            let machine = self
                                .gx_store
                                .core
                                .presentation()
                                .machine_for_server_session(&server_id, &project_id, &session_id);
                            if machine.is_none() {
                                self.dispatch_gpui_app_modal_toast(
                                    "warning",
                                    "Could not open that worker",
                                    "It runs on another computer this browser can't reach. Open it in the Ghostex app.",
                                    cx,
                                );
                                return;
                            }
                            machine
                        }
                        None => None,
                    };
                    // A Cloud Box start names the box's machine (`cloudbox:<boxId>`) the session is on.
                    let machine = on_server.unwrap_or_else(|| {
                        text("machineId")
                            .map(ghostex_gx_core::MachineId::Remote)
                            .unwrap_or_else(|| session.machine.clone())
                    });
                    // A relayed card's Open terminal opens the thread on its terminal
                    // (CDXC:Coordinators 2026-12-05 in gx-chat-core extras/relayed_approvals.rs).
                    let terminal =
                        message["view"] == "terminal" || message["params"]["view"] == "terminal";
                    // A new chat that goes on in its worktree opens for a user who is still on it
                    // (CDXC:FocusRouting 2026-12-28 in gx_store/create/asked_from.rs).
                    let in_place =
                        message["inPlace"] == true || message["params"]["inPlace"] == true;
                    let shown = self.gx_store.core.focus().focused_session.as_ref();
                    if in_place && shown.is_some_and(|shown| shown != session) {
                        return;
                    }
                    let opened = SessionKey {
                        machine,
                        project_id,
                        session_id,
                    };
                    // Opened for an Inbox item it sent: where that was, and the way back.
                    let visit = if message["params"].is_object() {
                        &message["params"]
                    } else {
                        message
                    };
                    let back = crate::app::native_chat::item_sender::WayBack::of(
                        visit,
                        Some(session.clone()),
                    );
                    self.show_moment_once_open(opened.clone(), visit["at"].as_i64(), back, cx);
                    self.web_open_session_in_work_area(opened, terminal, cx);
                }
            }
            Some("backToInboxItem") => self.back_to_inbox_item(message, cx),
            // Sign in again on the card of a coordinator's thread on another computer: this page
            // reaches only its own computer's Accounts, so it says where the sign-in is.
            Some("openAccountsSettings") => {
                let computer = message["computer"]
                    .as_str()
                    .or_else(|| message["params"]["computer"].as_str())
                    .unwrap_or_default();
                let (title, detail) =
                    ghostex_gx_chat_core::extras::relayed_approvals::sign_in_there(computer);
                self.dispatch_gpui_app_modal_toast("warning", &title, &detail, cx);
            }
            // A link to a project (gx_store/chat_follow.rs).
            Some("openProject") => {
                let id = |key: &str| {
                    let id = message[key].as_str().or(message["params"][key].as_str());
                    id.unwrap_or_default()
                };
                self.gx_store_open_linked_project(id("serverId"), id("projectId"), cx);
            }
            // A side chat opens in the panel beside the chat (`web_host/side_chat.rs`), the
            // desktop's side panel tab; a deleted one's panel closes.
            Some(action @ ("openSideChat" | "sideChatDeleted")) => {
                let text = |key: &str| {
                    message[key]
                        .as_str()
                        .or_else(|| message["params"][key].as_str())
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string)
                };
                if let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId"))
                {
                    let side_chat = SessionKey {
                        machine: session.machine.clone(),
                        project_id,
                        session_id,
                    };
                    if action == "openSideChat" {
                        self.web_open_side_chat(side_chat, cx);
                    } else {
                        self.web_close_side_chat(Some(&side_chat), cx);
                    }
                }
            }
            // A "GBot added" card's Open settings (native_chat/gbot_card.rs): the bot's GBot
            // Settings window on the chat's own computer, as the desktop's host_actions.rs does.
            Some("openGbotSettings") => {
                let bot_id = message["botId"]
                    .as_str()
                    .or_else(|| message["params"]["botId"].as_str())
                    .unwrap_or_default()
                    .to_string();
                if !bot_id.is_empty() {
                    let machine = session
                        .machine
                        .remote_id()
                        .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID)
                        .to_string();
                    self.open_gpui_gbot_settings_modal(bot_id, machine, cx);
                }
            }
            // A "Routine set" card's Edit: the GBot's settings on its Routines tab (the web build
            // has no Automate view to open, unlike the desktop's host_actions.rs).
            Some("editGbotRoutine") => {
                let bot_id = message["botId"]
                    .as_str()
                    .or_else(|| message["params"]["botId"].as_str())
                    .unwrap_or_default()
                    .to_string();
                if !bot_id.is_empty() {
                    let machine = session
                        .machine
                        .remote_id()
                        .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID)
                        .to_string();
                    self.open_gpui_gbot_settings_modal_on(
                        bot_id,
                        machine,
                        crate::app::window::GbotSettingsTab::Routines,
                        cx,
                    );
                }
            }
            // A command in a reply: a new terminal in the session's folder that runs it (or only
            // types it, for Paste), the desktop's `run_session_chat_command_in_terminal`.
            Some(action @ ("runInTerminal" | "pasteInTerminal")) => {
                let command = message["command"]
                    .as_str()
                    .or_else(|| message["params"]["command"].as_str())
                    .unwrap_or_default()
                    .to_string();
                if !command.trim().is_empty() {
                    let cwd = self
                        .gx_store
                        .core
                        .presentation()
                        .session(session)
                        .and_then(|row| row.cwd.clone());
                    self.gx_store_create_command_terminal(
                        ghostex_gx_core::ProjectKey {
                            machine: session.machine.clone(),
                            project_id: session.project_id.clone(),
                        },
                        cwd,
                        command,
                        action == "runInTerminal",
                        cx,
                    )
                    .detach();
                }
            }
            // A fork picker branch: that branch's chat, woken first when it is stopped, as the
            // desktop's `select_session_chat_fork_branch` does.
            Some("selectForkBranch") => {
                let text = |key: &str| {
                    message[key]
                        .as_str()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string)
                };
                let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId"))
                else {
                    return;
                };
                let branch = SessionKey {
                    machine: session.machine.clone(),
                    project_id,
                    session_id,
                };
                if text("lifecycleState").as_deref() != Some("stopped") {
                    self.web_open_session_in_work_area(branch, false, cx);
                    return;
                }
                let params =
                    json!({ "projectId": branch.project_id, "sessionId": branch.session_id });
                cx.spawn(async move |this, cx| {
                    let woken =
                        crate::app::gx_store::gx_rpc(None, "/api/wakeSession", params).await;
                    let _ = this.update(cx, |this, cx| match woken {
                        Ok(_) => this.web_open_session_in_work_area(branch, false, cx),
                        Err(_) => this.dispatch_gpui_app_modal_toast(
                            "warning",
                            "Could not open that branch",
                            "The session could not be resumed. Try again from the sidebar.",
                            cx,
                        ),
                    });
                })
                .detach();
            }
            // A chat's zoom chord while Interface scale keeps the areas together: it steps Scale
            // (the desktop's app/interface_scale_zoom.rs). The page cannot save Settings, so it
            // holds until the page reloads.
            Some("stepInterfaceScale") => {
                use ghostex_settings_catalog::interface_scale::{
                    INTERFACE_SCALE_SETTING, interface_scale_percent,
                };
                if let Some(step) = message["step"]
                    .as_str()
                    .and_then(crate::app::native_chat::zoom::ZoomStep::from_name)
                {
                    let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                        .object()
                        .clone();
                    let next = crate::app::native_chat::zoom::step_zoom_percent(
                        interface_scale_percent(&settings) as f32,
                        step,
                    );
                    settings.insert(INTERFACE_SCALE_SETTING.into(), f64::from(next).into());
                    crate::shared_settings::install(settings);
                    crate::shared_settings::sync_app_zoom(cx);
                    cx.refresh_windows();
                }
            }
            // The new chat tips card's Got it and Hide tips (native_chat/new_chat_tips.rs). The page
            // cannot save Settings, so they hold on this page until it reloads.
            Some("setNewChatTipsRead") => {
                if let Some(read_ids) = message["readIds"].as_array() {
                    let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                        .object()
                        .clone();
                    settings.insert(
                        crate::app::native_chat::new_chat_tips::NEW_CHAT_TIPS_READ_SETTINGS_KEY
                            .into(),
                        serde_json::Value::Array(read_ids.clone()),
                    );
                    crate::shared_settings::install(settings);
                    cx.refresh_windows();
                }
            }
            // Opening or folding the tip: here at once, and in Settings through the app.
            Some("setNewChatTipsOpen") => {
                if let Some(open) = message["open"].as_bool() {
                    let key =
                        crate::app::native_chat::new_chat_tips::NEW_CHAT_TIPS_OPEN_SETTINGS_KEY;
                    let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                        .object()
                        .clone();
                    settings.insert(key.into(), open.into());
                    crate::shared_settings::install(settings);
                    cx.refresh_windows();
                    cx.spawn(async move |_, _| {
                        let _ = crate::app::gx_store::gx_rpc(
                            None,
                            "/api/dispatchRendererCommand",
                            json!({
                                "action": "updateSettingsPatch",
                                "payload": {
                                    "patch": { key: open },
                                    "source": "chat:newChatTips",
                                },
                            }),
                        )
                        .await;
                    })
                    .detach();
                }
            }
            Some("hideNewChatTips") => {
                let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                    .object()
                    .clone();
                settings.insert(
                    crate::app::native_chat::new_chat_tips::NEW_CHAT_TIPS_SETTINGS_KEY.into(),
                    false.into(),
                );
                crate::shared_settings::install(settings);
                cx.refresh_windows();
            }
            // "Turn off Unsend" in the three dots beside a waiting message (native_chat/unsend.rs).
            Some(crate::app::native_chat::unsend::TURN_OFF_HOST_ACTION) => {
                let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                    .object()
                    .clone();
                settings.insert("chatUnsend".into(), false.into());
                crate::shared_settings::install(settings);
                cx.refresh_windows();
                cx.spawn(async move |_, _| {
                    let _ = crate::app::gx_store::gx_rpc(
                        None,
                        "/api/dispatchRendererCommand",
                        json!({
                            "action": "updateSettingsPatch",
                            "payload": {
                                "patch": { "chatUnsend": false },
                                "source": "chat:unsend",
                            },
                        }),
                    )
                    .await;
                })
                .detach();
            }
            // "Always use this view" in the chat's View menu (native_chat/actions.rs).
            Some(crate::app::native_chat::actions::ALWAYS_USE_VIEW) => {
                use ghostex_settings_catalog::new_chats_open_in::{SETTING_KEY, saved};
                if let Some(view) = message["opensIn"].as_str() {
                    let value = saved(view);
                    let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                        .object()
                        .clone();
                    settings.insert(SETTING_KEY.into(), value.clone());
                    crate::shared_settings::install(settings);
                    cx.refresh_windows();
                    cx.spawn(async move |_, _| {
                        let _ = crate::app::gx_store::gx_rpc(
                            None,
                            "/api/dispatchRendererCommand",
                            json!({
                                "action": "updateSettingsPatch",
                                "payload": {
                                    "patch": { SETTING_KEY: value },
                                    "source": "chat:view",
                                },
                            }),
                        )
                        .await;
                    })
                    .detach();
                }
            }
            Some("disableOfferCompactBeforeSending") => {
                let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                    .object()
                    .clone();
                settings.insert("offerCompactBeforeSending".into(), false.into());
                crate::shared_settings::install(settings);
                cx.refresh_windows();
                cx.spawn(async move |_, _| {
                    let _ = crate::app::gx_store::gx_rpc(
                        None,
                        "/api/dispatchRendererCommand",
                        json!({
                            "action": "updateSettingsPatch",
                            "payload": {
                                "patch": { "offerCompactBeforeSending": false },
                                "source": "chat:compactBeforeSend",
                            },
                        }),
                    )
                    .await;
                })
                .detach();
            }
            // The compact card's pick, kept app-wide for its countdown (CDXC:SessionChat
            // 2026-12-07 in packages/gx-chat-core/src/composer/compact_prompt.rs).
            Some(ghostex_gx_chat_core::composer::compact_prompt::REMEMBER_CHOICE_HOST_ACTION) => {
                let choice = message["choice"]
                    .as_str()
                    .or_else(|| message["params"]["choice"].as_str())
                    .filter(|choice| {
                        ghostex_gx_chat_core::composer::compact_prompt::is_saved_pick(choice)
                    })
                    .map(str::to_string);
                if let Some(choice) = choice {
                    let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                        .object()
                        .clone();
                    settings.insert(
                        ghostex_gx_chat_core::composer::compact_prompt::CHOICE_SETTING.into(),
                        choice.clone().into(),
                    );
                    crate::shared_settings::install(settings);
                    cx.refresh_windows();
                    cx.spawn(async move |_, _| {
                        let _ = crate::app::gx_store::gx_rpc(
                            None,
                            "/api/dispatchRendererCommand",
                            json!({
                                "action": "updateSettingsPatch",
                                "payload": {
                                    "patch": { "compactBeforeSendingChoice": choice },
                                    "source": "chat:compactBeforeSend",
                                },
                            }),
                        )
                        .await;
                    })
                    .detach();
                }
            }
            // The "Coordinator v2 is out!" chip: the v2 modal with its migrate button
            // (web_host/coordinator_v2_offer.rs).
            Some("openCoordinatorV2Intro") => {
                let busy_note = message["busyNote"].as_str().map(str::to_string);
                self.web_open_coordinator_v2_upgrade_modal(session.clone(), busy_note, cx);
            }
            // The v2 modal's "Migrate to Coordinator v2" and the "Queued for v2" chip's cancel.
            Some("convertCoordinatorToV2") => {
                let cancel = message["cancel"] == true || message["params"]["cancel"] == true;
                let target = match &session.machine {
                    ghostex_gx_core::MachineId::Local => None,
                    ghostex_gx_core::MachineId::Remote(machine_id) => {
                        match self.gpui_remote_gxserver_request_target(machine_id) {
                            Some(target) => Some(target),
                            None => {
                                self.dispatch_gpui_app_modal_toast(
                                    "warning",
                                    "Could not upgrade to v2",
                                    "That coordinator runs on a computer this browser cannot reach.",
                                    cx,
                                );
                                return;
                            }
                        }
                    }
                };
                let session = session.clone();
                cx.spawn(async move |this, cx| {
                    let result = crate::app::gx_store::gx_rpc(
                        target,
                        "/api/convertCoordinatorToV2",
                        json!({
                            "projectId": session.project_id,
                            "sessionId": session.session_id,
                            "cancel": cancel,
                        }),
                    )
                    .await;
                    let _ = this.update(cx, |app, cx| match result {
                        Ok(value) => match value["status"].as_str() {
                            Some("converted") | Some("alreadyConverted") => {
                                app.dispatch_gpui_app_modal_toast(
                                    "info",
                                    "Coordinator v2 ready",
                                    "Open work moved without v1 instructions. Your old v1 stays open as a silenced backup and forwards new work here.",
                                    cx,
                                );
                                if let (Some(pid), Some(sid)) = (
                                    value["newProjectId"].as_str().filter(|s| !s.is_empty()),
                                    value["newSessionId"].as_str().filter(|s| !s.is_empty()),
                                ) {
                                    app.web_open_session_in_work_area(
                                        SessionKey {
                                            machine: session.machine.clone(),
                                            project_id: pid.to_string(),
                                            session_id: sid.to_string(),
                                        },
                                        false,
                                        cx,
                                    );
                                }
                            }
                            Some("queued") => {
                                let busy_threads = value["busyThreadCount"].as_u64().unwrap_or(0);
                                let busy_coord = value["busyCoordinator"] == true;
                                let detail = match (busy_coord, busy_threads) {
                                    (true, 0) => "Will upgrade to v2 as soon as this coordinator goes idle. Click Queued for v2 to cancel.".to_string(),
                                    (false, 1) => "Waiting for 1 active helper to go idle before upgrading to v2. Click Queued for v2 to cancel.".to_string(),
                                    (false, n) => format!("Waiting for {n} active helpers to go idle before upgrading to v2. Click Queued for v2 to cancel."),
                                    (true, 1) => "Waiting for this coordinator and 1 active helper to go idle. Click Queued for v2 to cancel.".to_string(),
                                    (true, n) => format!("Waiting for this coordinator and {n} active helpers to go idle. Click Queued for v2 to cancel."),
                                };
                                app.dispatch_gpui_app_modal_toast(
                                    "info",
                                    "Upgrade to v2 queued",
                                    &detail,
                                    cx,
                                );
                            }
                            Some("cancelled") => {
                                app.dispatch_gpui_app_modal_toast(
                                    "info",
                                    "Upgrade to v2 cancelled",
                                    "This coordinator stays on v1.",
                                    cx,
                                );
                            }
                            _ => {}
                        },
                        Err(err) => {
                            app.dispatch_gpui_app_modal_toast(
                                "error",
                                "Could not upgrade to v2",
                                &err.message,
                                cx,
                            );
                        }
                    });
                })
                .detach();
            }
            // "Switch to Native" strip chip & `•••` menu actions (`Q4768`–`Q4772`).
            Some("switchToNative") => {
                let family = message["family"]
                    .as_str()
                    .or_else(|| message["params"]["family"].as_str())
                    .unwrap_or_default()
                    .to_string();
                let agent_name = message["agentName"]
                    .as_str()
                    .or_else(|| message["params"]["agentName"].as_str())
                    .unwrap_or("this agent")
                    .to_string();
                let native_default =
                    message["nativeDefault"] == true || message["params"]["nativeDefault"] == true;
                let row_working = self
                    .gx_store
                    .core
                    .presentation()
                    .loaded(&session.machine)
                    .and_then(|loaded| {
                        loaded.server_session(&session.project_id, &session.session_id)
                    })
                    .is_some_and(|row| row.activity.as_str() == "working");
                let is_working = row_working
                    || message["working"] == true
                    || message["params"]["working"] == true;
                let body = if is_working {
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
                    message: body,
                    confirm_label: "Switch to Native".to_string(),
                };
                let checkbox = (!native_default)
                    .then(|| (format!("Use Native for new chats with {agent_name}"), true));
                let session = session.clone();
                self.gx_store_confirm_with_checkbox(
                    confirmation,
                    checkbox,
                    true,
                    Box::new(move |app, use_as_default, cx| {
                        let target = match &session.machine {
                            ghostex_gx_core::MachineId::Local => Ok(None),
                            ghostex_gx_core::MachineId::Remote(machine_id) => app
                                .gpui_remote_gxserver_request_target(machine_id)
                                .map(Some)
                                .ok_or_else(|| {
                                    "Switching a remote session to Native is not available in the web build yet."
                                        .to_string()
                                }),
                        };
                        let target = match target {
                            Ok(target) => target,
                            Err(err) => {
                                app.dispatch_gpui_app_modal_toast(
                                    "warning",
                                    "Could not switch to Native",
                                    &err,
                                    cx,
                                );
                                return;
                            }
                        };
                        if use_as_default && !family.is_empty() && target.is_none() {
                            let mut settings =
                                crate::shared_settings::shared_sidebar_settings_snapshot()
                                    .object()
                                    .clone();
                            let mut modes = settings
                                .get("agentSessionMode")
                                .and_then(Value::as_object)
                                .cloned()
                                .unwrap_or_default();
                            modes.insert(family.clone(), json!("non-cli"));
                            settings.insert("agentSessionMode".into(), Value::Object(modes.clone()));
                            crate::shared_settings::install(settings);
                            cx.refresh_windows();
                            cx.spawn(async move |_, _| {
                                let _ = crate::app::gx_store::gx_rpc(
                                    None,
                                    "/api/dispatchRendererCommand",
                                    json!({
                                        "action": "updateSettingsPatch",
                                        "payload": {
                                            "patch": { "agentSessionMode": modes },
                                            "source": "chat:switchToNative",
                                        },
                                    }),
                                )
                                .await;
                            })
                            .detach();
                        }
                        let params = json!({
                            "projectId": session.project_id,
                            "sessionId": session.session_id,
                        });
                        cx.spawn(async move |this, cx| {
                            let res = crate::app::gx_store::gx_rpc(
                                target,
                                "/api/switchSessionCliToAcp",
                                params,
                            )
                            .await;
                            let _ = this.update(cx, |this, cx| match res {
                                Ok(value) => {
                                    if value.get("queued").and_then(Value::as_bool) == Some(true) {
                                        this.dispatch_gpui_app_modal_toast(
                                            "info",
                                            "Switch to Native",
                                            ghostex_gx_chat_core::extras::native_switch::queued_reason(
                                                value.get("wait").and_then(Value::as_str),
                                            ),
                                            cx,
                                        );
                                    } else if value.get("switched").and_then(Value::as_bool)
                                        != Some(true)
                                    {
                                        let reason = value
                                            .get("reason")
                                            .and_then(Value::as_str)
                                            .unwrap_or(
                                                "This chat could not switch to Native right now.",
                                            );
                                        this.dispatch_gpui_app_modal_toast(
                                            "warning",
                                            "Could not switch to Native",
                                            reason,
                                            cx,
                                        );
                                    }
                                }
                                Err(err) => {
                                    this.dispatch_gpui_app_modal_toast(
                                        "warning",
                                        "Could not switch to Native",
                                        &err.message,
                                        cx,
                                    );
                                }
                            });
                        })
                        .detach();
                    }),
                    cx,
                );
            }
            Some("cancelSwitchToNative") => {
                let target = match &session.machine {
                    ghostex_gx_core::MachineId::Local => Some(None),
                    ghostex_gx_core::MachineId::Remote(machine_id) => self
                        .gpui_remote_gxserver_request_target(machine_id)
                        .map(Some),
                };
                if let Some(target) = target {
                    let params = json!({
                        "projectId": session.project_id,
                        "sessionId": session.session_id,
                        "cancel": true,
                    });
                    cx.spawn(async move |this, cx| {
                        if let Err(err) = crate::app::gx_store::gx_rpc(
                            target,
                            "/api/switchSessionCliToAcp",
                            params,
                        )
                        .await
                        {
                            let _ = this.update(cx, |this, cx| {
                                this.dispatch_gpui_app_modal_toast(
                                    "warning",
                                    "Could not cancel switch",
                                    &err.message,
                                    cx,
                                );
                            });
                        }
                    })
                    .detach();
                }
            }
            Some("dismissNativeSwitchOffer") => {
                let raw_family = message["family"]
                    .as_str()
                    .or_else(|| message["params"]["family"].as_str())
                    .unwrap_or_default();
                if let Some((canonical, _)) =
                    ghostex_gx_chat_core::extras::native_switch::canonical_native_agent(raw_family)
                {
                    if matches!(session.machine, ghostex_gx_core::MachineId::Local) {
                        let mut settings =
                            crate::shared_settings::shared_sidebar_settings_snapshot()
                                .object()
                                .clone();
                        let mut families: Vec<String> = settings
                            .get("nativeSwitchOfferDismissedAgents")
                            .and_then(Value::as_str)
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
                        let joined = families.join(",");
                        settings.insert(
                            "nativeSwitchOfferDismissedAgents".into(),
                            Value::String(joined.clone()),
                        );
                        crate::shared_settings::install(settings);
                        cx.refresh_windows();
                        cx.spawn(async move |_, _| {
                            let _ = crate::app::gx_store::gx_rpc(
                                None,
                                "/api/dispatchRendererCommand",
                                json!({
                                    "action": "updateSettingsPatch",
                                    "payload": {
                                        "patch": { "nativeSwitchOfferDismissedAgents": joined },
                                        "source": "chat:nativeSwitchOfferDismiss",
                                    },
                                }),
                            )
                            .await;
                        })
                        .detach();
                    }
                }
            }
            // A chat's zoom chords. The page cannot save Settings, so the zoom changes every chat
            // on this page until it reloads.
            Some("setChatZoomPercent") => {
                if let Some(percent) = message["percent"].as_f64() {
                    let mut settings = crate::shared_settings::shared_sidebar_settings_snapshot()
                        .object()
                        .clone();
                    settings.insert("sessionChatZoomPercent".into(), percent.into());
                    crate::shared_settings::install(settings);
                    cx.refresh_windows();
                }
            }
            // A web link or a page card's Open (the page cannot float an agent's page,
            // `visual_popup.rs`): a new tab of this browser. A remote session's Live page (such as
            // a Cloud Box's) resolves onto that machine's endpoint (`resolve_remote_visual_page_url`),
            // matching Catch up and the desktop's tunnel resolution.
            // On a Ghostex Collab guest's page, a page card's Open reads the page through the
            // share's tunnel instead (collab_guest.rs), since the owner's address is not the guest's.
            Some("openLink") => {
                if let Some(url) = message["url"]
                    .as_str()
                    .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
                    && !crate::app::collab_guest::open_page_for_guest(url)
                {
                    let machine_id = session
                        .machine
                        .remote_id()
                        .unwrap_or(crate::app::gx_chat::LOCAL_MACHINE_ID);
                    match crate::app::gx_store::resolve_remote_visual_page_url(machine_id, url) {
                        Ok(resolved) => {
                            if let Some(window) = web_sys::window() {
                                let _ = window.open_with_url_and_target(&resolved, "_blank");
                            }
                        }
                        Err(reason) => {
                            self.dispatch_gpui_app_modal_toast(
                                "warning",
                                "This page is on another computer",
                                &reason,
                                cx,
                            );
                        }
                    }
                }
            }
            // A guest opens the chat's HTML files in its page viewer; any other file stays on the
            // owner's computer.
            Some("openFile") if crate::app::collab_guest::guest().is_some() => {
                let opened = message["path"]
                    .as_str()
                    .is_some_and(crate::app::collab_guest::open_file_for_guest);
                if !opened && let Some(guest) = crate::app::collab_guest::guest() {
                    self.web_chat_needs_app_toast(
                        &format!("This file is on {}\u{2019}s computer", guest.owner),
                        "A shared chat opens its pictures and HTML pages here; other files stay with the chat\u{2019}s owner.",
                        cx,
                    );
                }
            }
            // The model picker's "pick it in the CLI": the terminal, with the desktop's hint.
            Some("agentPickerTerminalView") => {
                self.web_show_terminal(true, cx);
                self.dispatch_gpui_app_modal_toast(
                    "info",
                    "Please pick the model and effort in the CLI then switch back to the chat view",
                    "",
                    cx,
                );
            }
            Some("stashedPrompts") => self.open_app_modal_from_bridge(
                json!({
                    "type": "open",
                    "modal": "stashedPrompts",
                    "projectId": session.project_id,
                    "sessionId": session.to_sidebar_session_id(),
                }),
                cx,
            ),
            // The chat's own notices (a failed copy or read), as `{message, level}`.
            Some("toast") => {
                if let Some(text) = message["message"].as_str() {
                    let level = message["level"].as_str().unwrap_or("info");
                    self.dispatch_gpui_app_modal_toast(level, text, "", cx);
                }
            }
            Some("pickAttachments" | "attachPath") => {
                if let Some((_, view)) = self.native_chats.get(session) {
                    super::web_host::browser_files::pick(view.downgrade(), cx);
                }
            }
            Some("promptEditor") => self.web_chat_needs_app_toast(
                "The prompt editor is not available in the browser",
                "Open it from the Ghostex app.",
                cx,
            ),
            Some("saveImageStart") => self.web_chat_needs_app_toast(
                "Saving images is not available in the browser",
                "Save it from the Ghostex app.",
                cx,
            ),
            // The chat's Tasks pill: this chat's panel, which lists the tasks.
            Some("showSessionDetails") => {
                self.session_details_choices
                    .set(&session.to_sidebar_session_id(), true);
                // One panel at a time beside the chat: the Work panel makes way.
                if let Some((_, view)) = self.native_chats.get(&session).cloned() {
                    view.update(cx, |view, cx| view.close_work_panel(cx));
                }
                cx.notify();
            }
            // The chat's Work panel took the spot beside it (native_chat/work_topic.rs).
            Some("closeSessionDetails") => {
                self.session_details_choices
                    .set(&session.to_sidebar_session_id(), false);
                cx.notify();
            }
            // The Session details panel's card was dismissed (shell.rs): it goes off for this chat
            // once the press that did it has landed, if the chat is still the one on screen
            // (`SessionDetailsChoices::settle`).
            Some("sessionDetailsDismissed") => {
                let key = session.to_sidebar_session_id();
                self.session_details_dismissed_at =
                    Some(crate::app::window::menu_press::MenuClosed::now());
                self.session_details_choices
                    .dismissed(&key, web_time::Instant::now());
                cx.notify();
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(crate::app::native_chat::session_details::DISMISS_SETTLE)
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        let shown = this
                            .open_session
                            .as_ref()
                            .filter(|session| !this.web_shows_terminal(session))
                            .map(|session| session.to_sidebar_session_id());
                        this.session_details_choices
                            .settle(shown.as_deref(), web_time::Instant::now());
                        cx.notify();
                    });
                })
                .detach();
            }
            Some("openAgentsHubSkill") => self.web_chat_needs_app_toast(
                "Agents Hub is in the Ghostex app",
                "Open the skill from the Ghostex app's Agents Hub.",
                cx,
            ),
            // The picker's "+" names the Agents page; Session details' Manage, Connectors.
            Some("openSettingsPage") => self.web_chat_needs_app_toast(
                "Settings are in the Ghostex app",
                match message["page"].as_str() {
                    // An automatic compaction's row names its setting; the compact card, only the
                    // row that says when it asks.
                    Some("extensions") => {
                        "Quick Compact is in Settings > Extensions in the Ghostex app."
                    }
                    Some("agents")
                        if message["setting"].is_string()
                            && message["setting"] != "offerCompactBeforeSending" =>
                    {
                        "Search for compact in Settings > Agents in the Ghostex app."
                    }
                    Some("agents") if message["search"].is_string() => {
                        "Choose when it asks in Settings > Agents > Defaults in the Ghostex app."
                    }
                    Some("agents") => {
                        "Install or turn on agents in Settings > Agents in the Ghostex app."
                    }
                    Some("cloudBoxes") => "Open Settings > Cloud Boxes in the Ghostex app.",
                    _ => "Open Settings > Connectors in the Ghostex app.",
                },
                cx,
            ),
            Some("gitAction") => self.web_chat_needs_app_toast(
                "Use the Commit button above",
                "The header's Commit menu commits and opens pull requests here.",
                cx,
            ),
            // Review all and Session details' Changes card open the Changes panel beside the chat
            // on their first file; the page has no VS Code view for `fileChangesOpenTarget`.
            Some("reviewChanges") => self.open_changes_view(
                Some(crate::app::native_changes::ChangesPreset {
                    scope: crate::app::native_changes::ChangesScope::AgainstMain,
                    action: None,
                    project_key: None,
                    reveal: message["paths"]
                        .as_array()
                        .and_then(|paths| paths.first())
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string),
                }),
                cx,
            ),
            Some("openInBrowser") => {
                if let Some(path) = message["path"].as_str() {
                    self.web_open_chat_file_in_browser(session, path, cx);
                }
            }
            // HTML, SVG and PDF open in a tab of this browser while Settings > File opening says
            // Browser (CDXC:SessionChat 2026-12-05 in server/src/project_docs/browser_link.rs).
            Some("openFile")
                if message.get("view").is_none()
                    && message["path"]
                        .as_str()
                        .is_some_and(web_file_opens_in_browser) =>
            {
                if let Some(path) = message["path"].as_str() {
                    self.web_open_chat_file_in_browser(session, path, cx);
                }
            }
            Some("openFile" | "locateFile" | "annotateReply") => self.web_chat_needs_app_toast(
                "Files open in the Ghostex app",
                "The browser has no VS Code or Files view.",
                cx,
            ),
            // The desktop's own bookkeeping for its panes, support logs and draft handoffs, which
            // the page does not have: nothing to do.
            Some(
                "composerReady"
                | "composerDraftState"
                | "composerRequest"
                | "recordSendFailure"
                | "diagnosticLog"
                | "draftHandoffToChatComplete"
                | "draftHandoffToChatRetry"
                | "draftHandoffToTerminalComplete"
                | "draftHandoffToTerminalFailed",
            ) => {}
            other => log::info!("chat host action not handled on web yet: {other:?}"),
        }
    }

    /// A chat's file in a new tab of this browser, through the link gxserver hands out for it
    /// (`browserLink`, server/src/project_docs/browser_link.rs). The tab opens at once, while the
    /// click still counts as the reader's, so the browser does not block it as a pop-up, and
    /// goes to the file when the link arrives.
    fn web_open_chat_file_in_browser(
        &mut self,
        session: &SessionKey,
        path: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(guest) = crate::app::collab_guest::guest() {
            if crate::app::collab_guest::open_file_for_guest(path) {
                return;
            }
            self.web_chat_needs_app_toast(
                &format!("This file is on {}\u{2019}s computer", guest.owner),
                "A shared chat opens its pictures and HTML pages here; other files stay with the chat\u{2019}s owner.",
                cx,
            );
            return;
        }
        let Some(tab) = web_sys::window()
            .and_then(|window| {
                window
                    .open_with_url_and_target("about:blank", "_blank")
                    .ok()
            })
            .flatten()
        else {
            return;
        };
        let params = json!({
            "action": "browserLink",
            "projectId": session.project_id,
            "sessionId": session.session_id,
            "path": path,
        });
        cx.spawn(async move |this, cx| {
            let answer =
                crate::app::gx_store::gx_rpc(None, "/api/runProjectDocsAction", params).await;
            let base = crate::app::gx_store::web_transport::current_endpoint()
                .map(|endpoint| endpoint.base_url);
            let failure = match (&answer, base) {
                (Ok(value), Some(base)) => match value["linkPath"].as_str() {
                    Some(link) if link.starts_with('/') => {
                        let _ = tab.location().set_href(&format!("{base}{link}"));
                        return;
                    }
                    _ => value["error"]
                        .as_str()
                        .unwrap_or("Ghostex couldn't make a browser link for this file.")
                        .to_string(),
                },
                (Err(error), _) => error.message.clone(),
                (Ok(_), None) => "Ghostex is not connected yet.".to_string(),
            };
            let _ = tab.close();
            let _ = this.update(cx, |this, cx| {
                this.dispatch_gpui_app_modal_toast(
                    "warning",
                    "Could not open the file",
                    &failure,
                    cx,
                );
            });
        })
        .detach();
    }

    fn web_chat_needs_app_toast(
        &mut self,
        title: &str,
        description: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_gpui_app_modal_toast("info", title, description, cx);
    }

    /// A session's own controls in the chat's More actions menu (Rename, Sleep, Delayed actions,
    /// Close After Done, Fork, Full Reload, Export, Switch Account): the commands the sidebar row's menu sends for the same session, through
    /// the same store handlers, as the desktop's terminal bar does
    /// (`gx_store/terminal_lifecycle/runtime_actions.rs`).
    pub(super) fn web_chat_session_control(
        &mut self,
        session: &SessionKey,
        message: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let row = session.to_sidebar_session_id();
        let command = |message: Value| json!({ "type": "command", "message": message });
        let sidebar_command = match message["action"].as_str() {
            Some("rename") => {
                self.web_open_chat_rename(session, &row, cx);
                return true;
            }
            Some("delayedActions") => {
                self.web_open_chat_delayed_send(session, &row, cx);
                return true;
            }
            // A coordinator's View playbook: the page its sidebar menu row opens.
            Some("viewPlaybook") => {
                self.gx_store_run_coordinator_action(
                    &json!({ "type": "coordinatorSessionAction", "sessionId": row, "action": "viewPlaybook" }),
                    cx,
                );
                return true;
            }
            // The working card's Links pill: the page's links card, as the sidebar row opens it.
            Some("sessionLinks") => {
                let anchor = &message["anchor"];
                match (anchor["x"].as_f64(), anchor["y"].as_f64()) {
                    (Some(x), Some(y)) => self.toggle_session_links_card_at(
                        row.clone(),
                        gpui::point(gpui::px(x as f32), gpui::px(y as f32)),
                        cx,
                    ),
                    _ => self.open_session_links_card(row.clone(), cx),
                }
                return true;
            }
            Some("sleep") => {
                command(json!({ "type": "setSessionSleeping", "sessionId": row, "sleeping": true }))
            }
            Some("closeAfterDone") => {
                command(json!({ "type": "toggleCloseAfterDone", "sessionId": row }))
            }
            Some("fullReload") => command(json!({ "type": "fullReloadSession", "sessionId": row })),
            Some("fork") => {
                self.gx_store_run_workspace_session_fork(
                    &session.project_id,
                    &session.session_id,
                    cx,
                );
                return true;
            }
            // A prompt's or a reply's Fork from here (#362).
            Some("forkFromMessage") => {
                if let Some(message_id) = message["messageId"].as_str() {
                    self.gx_store_run_workspace_session_fork_at(
                        &session.project_id,
                        &session.session_id,
                        Some(message_id),
                        cx,
                    );
                }
                return true;
            }
            Some("exportTranscript") => {
                self.git_export_session_transcript(&row, cx);
                return true;
            }
            Some("changeChiefAgent") => {
                self.change_chief_agent_from_chat(session, message, cx);
                return true;
            }
            // The where pill's project and computer lists (gx_store/chat_move.rs).
            Some("moveChat") => {
                // Held until the answer: a chat that moved has closed its view by then.
                let held = self.native_chats.get(session).cloned();
                self.gx_store_move_chat(
                    session.clone(),
                    message,
                    move |_, answer, cx| {
                        if let Some((_, chat)) = held {
                            chat.update(cx, |chat, cx| chat.invoke(answer, cx));
                        }
                    },
                    cx,
                );
                return true;
            }
            Some("switchAccount") => {
                if let Some(agent_id) = message["agentId"]
                    .as_str()
                    .map(str::trim)
                    .filter(|agent_id| !agent_id.is_empty())
                {
                    self.web_switch_session_agent(session, agent_id.to_string(), cx);
                }
                return true;
            }
            _ => return false,
        };
        self.web_run_sidebar_command(sidebar_command, cx);
        true
    }

    /// The rename dialog for the chat's own session, seeded from its presentation rather than its
    /// sidebar row (the desktop's `open_gpui_rename_session_modal_for_agents_tab`), so it opens
    /// while the row is folded away or in another Space. A rename the agent never confirmed is
    /// offered again, as the sidebar's Rename does.
    fn web_open_chat_rename(
        &mut self,
        session: &SessionKey,
        row: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(server) = self
            .gx_store
            .core
            .presentation()
            .loaded(&session.machine)
            .and_then(|loaded| loaded.server_session(&session.project_id, &session.session_id))
        else {
            return;
        };
        let title = server
            .rename_failed_title
            .clone()
            .filter(|attempt| !attempt.trim().is_empty())
            .unwrap_or_else(|| {
                ghostex_gx_core::rename_seed_title(
                    server.primary_title.as_deref(),
                    server.terminal_title.as_deref(),
                    &server.title,
                )
            });
        self.close_app_modal_from_bridge(cx);
        self.open_app_modal_from_bridge(
            json!({
                "type": "open",
                "modal": "renameSession",
                "sessionId": row,
                "initialTitle": title,
            }),
            cx,
        );
    }

    /// Delayed actions for the chat's own session, seeded as the desktop seeds it from a session's
    /// own bar (`open_gpui_delayed_send_modal_for_agents_session`): its title and agent, the
    /// daemon's Close After Done and armed send (gx-core `delayed_send_seed`, which reads the row
    /// when it is drawn and the daemon's state when it is not).
    fn web_open_chat_delayed_send(
        &mut self,
        session: &SessionKey,
        row: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(server) = self
            .gx_store
            .core
            .presentation()
            .loaded(&session.machine)
            .and_then(|loaded| loaded.server_session(&session.project_id, &session.session_id))
        else {
            return;
        };
        let mut open = json!({
            "type": "open",
            "modal": "delayedSend",
            "sessionId": row,
            "title": ghostex_gx_core::rename_seed_title(
                server.primary_title.as_deref(),
                server.terminal_title.as_deref(),
                &server.title,
            ),
            "closeAfterDoneActive": server.close_after_done,
            "supportsSendWhenAgentStops": true,
            "supportsSendWhenAllProjectSessionsStop": true,
        });
        if let Some(agent_icon) = &server.agent_icon {
            open["agentIcon"] = json!(agent_icon);
        }
        let seed = ghostex_gx_core::delayed_send_seed(
            self.gx_store.sidebar_list.view(),
            &self.gx_store.core,
            session,
        );
        if let Some(open) = open.as_object_mut() {
            open.extend(seed);
        }
        self.open_app_modal_from_bridge(open, cx);
    }

    /// The desktop's `gx_store_switch_workspace_session_agent`: the daemon moves the conversation
    /// to the picked agent, and a Full Reload resumes it under that agent.
    fn web_switch_session_agent(
        &mut self,
        session: &SessionKey,
        agent_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let project_id = session.project_id.clone();
        let raw_session_id = session.session_id.clone();
        let row = session.to_sidebar_session_id();
        cx.spawn(async move |this, cx| {
            let result =
                crate::app::gx_store::terminal_lifecycle::session_calls::switch_session_agent(
                    project_id,
                    raw_session_id,
                    agent_id,
                )
                .await;
            let _ = this.update(cx, |this, cx| match result {
                // A session with no conversation yet switched inside its pane already.
                Ok(true) => {}
                Ok(false) => this.web_run_sidebar_command(
                    json!({
                        "type": "command",
                        "message": { "type": "fullReloadSession", "sessionId": row },
                    }),
                    cx,
                ),
                Err(error) => this.dispatch_gpui_app_modal_toast(
                    "error",
                    "Could not switch account",
                    &error.message,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Runs `/api/switchSessionAcpToCli` after the user confirms switching a Native session to
    /// Terminal, matching desktop's `confirm_switch_session_non_cli_to_terminal`: the chat's own
    /// switch stays in the chat, now over the Terminal-based agent (CDXC:SessionChat 2026-11-25
    /// in apps/desktop/src/app/session_chat/drafts_and_attachments.rs).
    fn web_confirm_switch_non_cli_to_terminal(
        &mut self,
        target: Option<crate::app::model::GpuiRemoteGxserverRequestTarget>,
        params: Value,
        stay_in_chat: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let res =
                crate::app::gx_store::gx_rpc(target, "/api/switchSessionAcpToCli", params).await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(_) => {
                    if !stay_in_chat {
                        this.web_show_terminal(true, cx);
                    }
                }
                Err(err) => this.dispatch_gpui_app_modal_toast(
                    "warning",
                    "Could not switch to Terminal-based",
                    &err.message,
                    cx,
                ),
            });
        })
        .detach();
    }
}

/// An HTML, SVG or PDF file while Settings > File opening sends them to the browser (the
/// desktop's `browser_file_open_target`, apps/desktop/src/shared_settings/snapshot.rs).
fn web_file_opens_in_browser(path: &str) -> bool {
    let lowered = path.to_ascii_lowercase();
    let lowered = lowered.split(['?', '#']).next().unwrap_or_default();
    [".html", ".htm", ".svg", ".pdf"]
        .iter()
        .any(|extension| lowered.ends_with(extension))
        && crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get("browserFileOpenTarget")
            .and_then(Value::as_str)
            .unwrap_or("browser")
            == "browser"
}
