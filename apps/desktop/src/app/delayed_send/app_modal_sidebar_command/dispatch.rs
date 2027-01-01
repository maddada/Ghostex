//! `handle_gpui_app_modal_sidebar_command`: the switch over every `sidebarCommand` message the app's own modal windows send, routing each command type to its per-family handler.

use gpui::Window;

use crate::app::core::*;
use crate::app::helpers::agents_hub::open_targets::*;
use crate::app::helpers::titlebar::urls_and_sessions::*;
use crate::shared_settings;

impl GhostexGpuiApp {
    pub(crate) fn handle_gpui_app_modal_sidebar_command(
        &mut self,
        message: serde_json::Value,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(command) = message
            .get("message")
            .and_then(serde_json::Value::as_object)
        else {
            return;
        };
        let Some(command_type) = command.get("type").and_then(serde_json::Value::as_str) else {
            return;
        };

        match command_type {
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
            "updateSettings"
            | "updateSettingsPatch"
            | "openExternalUrl"
            | "sendDictationTo"
            | "setAppIcon"
            | "pickTerminalBackgroundImageFile"
            | "pickWindowGlassImageFile"
            | "pickWindowArtImageFile"
            | "pickWindowGlassVideoFile"
            | "pickFirstLaunchProjectFolder"
            | "firstLaunchCreateProjectSession"
            | "openGhosttySettingsDocs"
            | "openAccessibilityPreferences"
            | "openScreenRecordingPreferences"
            | "openMacOSNotificationSettings"
            | "openWindowsDeveloperSettings"
            | "requestMacOSNotificationPermission"
            | "playCompletionSoundPreview"
            | "testAgentTaskCompletion"
            | "resetNewChatTips"
            | "applyRecommendedGhosttySettings"
            | "resetGhosttySettingsToDefault"
            | "openGhosttyConfigFile"
            | "openGhostexTerminalConfigFile"
            | "importGhosttyConfig"
            | "saveSidebarAgent"
            | "deleteSidebarAgent"
            | "syncSidebarAgentOrder"
            | "setSidebarAgentsEnabled"
            | "saveSidebarCommand"
            | "deleteSidebarCommand"
            | "syncSidebarCommandOrder"
            | "saveGlobalSidebarCommand"
            | "deleteGlobalSidebarCommand"
            | "syncGlobalSidebarCommandOrder"
            | "setProjectWorktreeCommand"
            | "setProjectBeadsDisplayKey"
            | "setProjectBeadsDirectory"
            | "setProjectDocsDirectory" => {
                self.handle_gpui_app_modal_settings_command(command_type, command, cx);
            }
            "requestMacPermissions"
            | "allowMacPermission"
            | "allowAllMacPermissions"
            | "stopMacPermissions"
            | "restartForMacPermission"
            | "showMacPermissionList"
            | "openMacPermissions" => {
                self.handle_mac_permissions_message(command_type, command, cx);
            }
            "refreshDaemonSessions"
            | "killDaemonSession"
            | "killTerminalDaemon"
            | "requestGhostexCliStatus"
            | "installGhostexCli"
            | "installBrowserControl"
            | "installBrowserUseSkill"
            | "installComputerUseSkill"
            | "installCliSkill"
            | "installAgentsOrchestrationSkill"
            | "installManageBeadsSkill"
            | "installGenerateTitleSkill"
            | "installMoveCodexSessionSkill"
            | "installHelpSkill"
            | "installAgentGuideSkill"
            | "installVisualsSkill"
            | "installSecretsSkill"
            | "installCuaDriverSkill"
            | "installCuaDriver"
            | "reinstallCuaDriver"
            | "uninstallCuaDriver"
            | "checkCuaDriverUpdate"
            | "installSpaceoSkill"
            | "installSpaceo"
            | "reinstallSpaceo"
            | "uninstallSpaceo"
            | "checkSpaceoUpdate"
            | "repairSpaceo"
            | "runManagedToolTerminalCommand"
            | "openLinuxAppImageUpdate"
            | "openShownCommandTerminal"
            | "runAgentboxTerminalCommand"
            | "setUpAgentboxWithAgent"
            | "setUpCloudBox"
            | "uninstallBundledAgentSkills"
            | "uninstallBundledAgentSkill"
            | "requestAgentHookStatus"
            | "installAgentHooks"
            | "uninstallAgentHooks"
            | "requestOSIntegrationStatus"
            | "requestPluginSettingsStatus"
            | "reinstallPlugin"
            | "uninstallPlugin"
            | "cancelPluginChange"
            | "setOSIntegrationDefaults"
            | "requestGhostexFolderStats"
            | "openGhostexFolder" => {
                self.handle_gpui_app_modal_settings_tools_command(
                    command_type,
                    command,
                    window,
                    cx,
                );
            }
            "saveRemoteMachinePassword"
            | "reconnectRemoteMachine"
            | "probeRemoteGxserverInstall"
            | "remoteAppUpdate"
            | "computerIcon"
            | "updates"
            | "requestRemoteMachineConnectStates"
            | "requestDictateDevices"
            | "hexOpen"
            | "addProjectDialogRequest"
            | "pickReplacementProjectFolder"
            | "setSessionNote"
            | "sidebarSpaceEditorResult"
            | "updateCustomSessionTags"
            | "confirmAgentHookLaunch"
            | "removeProject"
            | "requestProjectWorktrees"
            | "createProjectWorktree"
            | "confirmDeleteWorktree"
            | "confirmRenameWorktree"
            | "commitWorktreeBeforeDelete"
            | "revealExportedTranscript"
            | "cancelExportSessionTranscript"
            | "runExportSessionTranscript"
            | "savePinnedPrompt"
            | "renameSession"
            | "scheduleDelayedSend"
            | "postponeDelayedSend"
            | "cancelDelayedSend"
            | "toggleCloseAfterDone" => {
                self.handle_gpui_app_modal_dialog_command(command_type, command, cx);
            }
            // Settings > Themes' "Ask an agent" and "Make it your own" (settings_modal/tabs/theme/prompt_gallery.rs).
            "askGhostexHelp" => {
                let question = command
                    .get("question")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                self.ask_ghostex_help(question, cx);
            }
            // Settings > Themes' AI card, Design a theme (settings_modal/tabs/theme/ai_card.rs):
            // gxserver writes the request for the agent this computer has (server/src/chief/theme_design.rs).
            "designThemeWithChief" => {
                self.open_chief_design_theme(cx);
            }
            "openWorkspaceWelcome" | "runGhostexHotkeyAction" => {
                self.handle_gpui_app_modal_hotkey_action_command(command_type, command, window, cx);
            }
            "requestAgentsHubCatalog"
            | "requestAgentsHubFileContent"
            | "saveAgentsHubFile"
            | "requestAgentSyncReport"
            | "requestAgentSyncPlan"
            | "applyAgentSyncPlan"
            | "openAgentsHubPathInFinder"
            | "openAgentsHubFileInBuiltInEditor" => {
                self.handle_gpui_app_modal_agents_hub_command(command_type, command, window, cx);
            }
            "requestPreviousSessions"
            | "requestSessionTranscriptSizes"
            | "restorePreviousSession"
            | "deletePreviousSession" => {
                self.handle_gpui_app_modal_previous_sessions_command(command_type, command, cx);
            }
            "requestStashedPrompts"
            | "saveStashedPrompt"
            | "saveStashedPromptTag"
            | "deleteStashedPromptTag"
            | "setStashedPromptTags"
            | "deleteStashedPrompt"
            | "insertStashedPrompt"
            | "jumpToStashedPromptSession" => {
                self.handle_gpui_app_modal_saved_prompts_command(command_type, command, cx);
            }
            "requestRecentProjects"
            | "restoreRecentProject"
            | "closeProjectFromProjects"
            | "focusRecentProject"
            | "removeRecentProject"
            | "copyRecentProjectPath"
            | "openRecentProjectInFinder"
            | "openRecentProjectTerminal"
            | "focusSession"
            | "runSidebarCommand" => {
                self.handle_gpui_app_modal_projects_command(command_type, command, cx);
            }
            "requestProjectFiles" | "openProjectFile" => {
                self.handle_gpui_app_modal_project_files_command(command_type, command, window, cx);
            }
            command_type
                if crate::app::gx_store::QUICK_ACCESS_SEARCH_TYPES.contains(&command_type) =>
            {
                self.gx_store_answer_quick_access_search(command_type, command, cx);
            }
            command_type
                if crate::app::quick_access::open_found::QUICK_ACCESS_FOUND_TYPES
                    .contains(&command_type) =>
            {
                self.open_quick_access_found(command_type, command, window, cx);
            }
            command_type
                if crate::app::quick_access::commands::QUICK_ACCESS_COMMAND_ROW_TYPES
                    .contains(&command_type) =>
            {
                self.run_quick_access_command_row(command_type, command, window, cx);
            }
            // Settings > Devices > Apps's Connect an app (tabs/remote/outside_apps.rs).
            "openConnectApp" => self.open_gpui_connect_app_modal(cx),
            // Settings > Devices's Connect a phone and Connect a computer (tabs/remote/).
            "openConnectDevice" => {
                let device = command
                    .get("device")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("phone")
                    .to_string();
                self.open_app_modal_from_bridge(
                    serde_json::json!({ "type": "open", "modal": "remoteSetup", "device": device, "returnTo":command.get("returnTo").and_then(serde_json::Value::as_str) }),
                    cx,
                );
            }
            // Settings > Devices's Open screen on a connected computer's dialog
            // (tabs/remote/remote_screen.rs).
            "openRemoteScreen" => {
                if let Some(machine_id) =
                    command.get("machineId").and_then(serde_json::Value::as_str)
                {
                    self.remote_screen_open(machine_id.to_string(), cx);
                }
            }
            // Turn on in a connected computer's dialog in Settings > Devices, while its Remote screen
            // is off (tabs/remote/remote_screen.rs, app/remote_screen_state.rs).
            "turnOnRemoteScreen" => {
                if let Some(machine_id) =
                    command.get("machineId").and_then(serde_json::Value::as_str)
                {
                    self.remote_screen_turn_on(machine_id.to_string(), cx);
                }
            }
            // Settings > Devices's Pair again line (tabs/remote/pair_again.rs).
            "openSecurityUpgradeNotice" => {
                self.reopen_gpui_security_upgrade_modal(cx);
            }
            "searchPreviousSessionsByText" => {
                self.handle_gpui_app_modal_previous_sessions_command(command_type, command, cx);
            }
            // Settings > Browser > Browser Profiles (app/browser_profile_settings.rs).
            "browserProfiles" => {
                self.handle_browser_profiles_command(command, cx);
            }
            // The Workspaces settings page's "Sign out of all sites" (workspace_browser.rs).
            "clearWorkspaceBrowserSignins" => {
                if let Some(workspace_id) = command
                    .get("workspaceId")
                    .and_then(serde_json::Value::as_str)
                {
                    match crate::app::workspace_browser::clear_workspace_browser_signins(
                        workspace_id,
                    ) {
                        Ok(()) => self.dispatch_gpui_workspace_action_toast(
                            "success",
                            "Signed out",
                            "This workspace's Browser is signed out of every site.",
                            cx,
                        ),
                        Err(error) => self.dispatch_gpui_workspace_action_toast(
                            "error",
                            "Couldn't sign out",
                            &error,
                            cx,
                        ),
                    }
                }
            }
            // Settings > Accounts' "claude.ai in Ghostex" (app/claude_cloud_page.rs).
            "openCodexAccountWebsite" => {
                let place = crate::app::claude_web::WebPlace::Codex;
                if place.enabled()
                    && let Some(id) = command.get("accountId").and_then(serde_json::Value::as_str)
                {
                    self.select_codex_web_account(id, cx);
                    if !self.show_web_place(place, cx) {
                        self.dispatch_gpui_workspace_action_toast(
                            "warning",
                            "Could not open ChatGPT",
                            "Open a project first.",
                            cx,
                        );
                    }
                }
            }
            "openGrokWebLogin" => {
                let place = crate::app::claude_web::WebPlace::Grok;
                if place.enabled()
                    && let Some(id) = command.get("loginId").and_then(serde_json::Value::as_str)
                {
                    self.select_grok_web_login(id, cx);
                    if !self.show_web_place(place, cx) {
                        self.dispatch_gpui_workspace_action_toast(
                            "warning",
                            "Could not open Grok Bot",
                            "Open a project first.",
                            cx,
                        );
                    }
                }
            }
            "signInClaudeAccountToClaudeAi" => {
                let text = |key: &str| command.get(key).and_then(serde_json::Value::as_str);
                if let Some(account_id) = text("accountId") {
                    let (account_id, name) = (
                        account_id.to_string(),
                        text("name").unwrap_or("this account").to_string(),
                    );
                    let email = text("email")
                        .filter(|email| email.contains('@'))
                        .map(str::to_string);
                    let machine = text("machineId").map(str::to_string);
                    self.step_settings_aside_for_claude_sign_in(&account_id, machine, cx);
                    self.open_claude_account_sign_in(
                        &account_id,
                        &name,
                        email.as_deref(),
                        window,
                        cx,
                    );
                }
            }
            // Settings > Workspaces' "Connect on claude.ai" / "Manage" (app/claude_cloud_page.rs).
            "openClaudeAccountConnectors" => {
                let text = |key: &str| command.get(key).and_then(serde_json::Value::as_str);
                if let Some(account_id) = text("accountId") {
                    let (account_id, name) = (
                        account_id.to_string(),
                        text("name").unwrap_or("this account").to_string(),
                    );
                    let email = text("email")
                        .filter(|email| email.contains('@'))
                        .map(str::to_string);
                    // Settings > Connectors' Claude logins helper comes back to its own tab.
                    let return_tab = match text("returnTab") {
                        Some("connectors") => "connectors",
                        _ => "workspaces",
                    };
                    self.step_settings_aside_for_claude_return(&account_id, return_tab, None, cx);
                    self.open_claude_account_connectors(
                        &account_id,
                        &name,
                        email.as_deref(),
                        window,
                        cx,
                    );
                }
            }
            // Settings > Connectors' "Sign in with a Claude chat": a pop-up Claude chat on the
            // login that signs in the server Ghostex just added (connectors_sign_in_chat.rs).
            "openConnectorsSignInChat" => {
                let text = |key: &str| command.get(key).and_then(serde_json::Value::as_str);
                if let (Some(account_id), Some(prompt)) = (text("accountId"), text("prompt")) {
                    self.open_connectors_sign_in_chat(
                        account_id.to_string(),
                        prompt.to_string(),
                        cx,
                    );
                }
            }
            // Settings > Agents' Skills button: the Agents Hub on that agent's Agent Sync card
            // (window/settings_modal/tabs/agents/skills.rs). Settings stays open beside it.
            "openAgentSyncAgent" => {
                if let Some(agent) = command
                    .get("agentId")
                    .and_then(serde_json::Value::as_str)
                    .filter(|agent| !agent.is_empty())
                {
                    self.open_gpui_agents_hub_modal(
                        &serde_json::json!({ "initialTab": "sync", "initialAgent": agent }),
                        cx,
                    );
                }
            }
            // Settings > Workspaces' "Open file" for per-workspace instructions Markdown files.
            "openWorkspaceInstructionsFile" => {
                if let Some(raw_path) = command.get("path").and_then(serde_json::Value::as_str) {
                    let base_dir = shared_settings::ghostex_storage_paths()
                        .config_dir
                        .join("workspace-instructions");
                    let candidate = std::path::PathBuf::from(raw_path);
                    let is_md = candidate
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
                    let allowed = is_md
                        && std::fs::canonicalize(&base_dir)
                            .ok()
                            .zip(std::fs::canonicalize(&candidate).ok())
                            .is_some_and(|(base, target)| target.starts_with(&base));
                    if !allowed {
                        self.dispatch_gpui_app_modal_toast(
                            "warning",
                            "Couldn't open instructions file",
                            "The instructions file path was outside Ghostex's workspace-instructions folder.",
                            cx,
                        );
                    } else if let Err(error) = gpui_open_path(&candidate) {
                        self.dispatch_gpui_app_modal_toast(
                            "warning",
                            "Couldn't open instructions file",
                            &error,
                            cx,
                        );
                    }
                }
            }
            "signOutClaudeAccountFromClaudeAi" => {
                if let Some(account_id) =
                    command.get("accountId").and_then(serde_json::Value::as_str)
                {
                    match self.sign_claude_account_out(account_id) {
                        Ok(()) => self.dispatch_gpui_workspace_action_toast(
                            "success",
                            "Signed out of claude.ai",
                            "This account's cloud sessions will ask you to sign in again.",
                            cx,
                        ),
                        Err(error) => self.dispatch_gpui_workspace_action_toast(
                            "error",
                            "Couldn't sign out of claude.ai",
                            &error,
                            cx,
                        ),
                    }
                }
            }
            // The Workspaces settings page's "Forget all answers" (browser_site_requests.rs).
            "forgetWorkspaceBrowserSiteAnswers" => {
                let workspace_id = command
                    .get("workspaceId")
                    .and_then(serde_json::Value::as_str);
                let profile =
                    crate::app::workspace_browser::workspace_browser_profile(workspace_id);
                use crate::app::browser_site_requests::{
                    ForgetSiteAnswers, browser_site_answers_forget_pending,
                    forget_browser_site_answers,
                };
                match forget_browser_site_answers(&profile) {
                    ForgetSiteAnswers::Forgotten(0) => self.dispatch_gpui_workspace_action_toast(
                        "success",
                        "Nothing to forget",
                        "No site in this workspace's Browser has an answer kept.",
                        cx,
                    ),
                    ForgetSiteAnswers::Forgotten(count) => {
                        self.toast_forgot_site_answers(count, cx)
                    }
                    // The context's start forgets them before anything else uses it.
                    ForgetSiteAnswers::Pending(count) => {
                        let started =
                            crate::app::workspace_browser::start_workspace_browser_context(
                                &profile, cx,
                            );
                        cx.spawn(async move |this, cx| {
                            let forgotten =
                                started.await && !browser_site_answers_forget_pending(&profile);
                            let _ = this.update(cx, |app, cx| {
                                if forgotten {
                                    app.toast_forgot_site_answers(count, cx);
                                } else {
                                    app.dispatch_gpui_workspace_action_toast(
                                        "info",
                                        "Forget all answers",
                                        "Will apply when this workspace's browser starts.",
                                        cx,
                                    );
                                }
                            });
                        })
                        .detach();
                    }
                }
            }
            // Settings › Accounts' Start chatting: a new chat of that agent on that account.
            "runSidebarAgent" => {
                self.gx_store_run_sidebar_agent_message(
                    &serde_json::Value::Object(command.clone()),
                    cx,
                );
            }
            command_type if gpui_app_modal_unsupported_settings_command_noop(command_type) => {}
            command_type if self.gx_store_run_app_modal_create_command(command_type, cx) => {}
            _ => {}
        }
    }
}
