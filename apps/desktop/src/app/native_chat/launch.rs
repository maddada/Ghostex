use super::staged::{
    StagedLaunchAgentRow, StagedLaunchState, canonical_staged_agent, resolve_staged_agent_row,
};
use super::state::{NativeChatConfig, NativeChatView};
use crate::app::core::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::shared_settings;
use serde_json::{Value, json};

impl GhostexGpuiApp {
    /// CDXC:AgentLauncher 2026-09-23 WHY:
    /// Closing the picker left the main window's input handoff until its next frame, losing the first characters typed after clicking an agent. The picker has already released its window here, so activate the main window and focus the staged input before returning from the launch command.
    pub(crate) fn focus_staged_chat_after_picker(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(window) = self.main_window_handle else {
            return;
        };
        let Some(session_id) = self.focused_agents_or_companion_shell_session_id() else {
            return;
        };
        let Some(view) = self.native_chat_views.get(&session_id).cloned() else {
            return;
        };
        if !view.read(cx).config.session_id.is_empty() {
            return;
        }
        let _ = window.update(cx, |_, window, cx| {
            crate::app::window_activation::activate_window_if_frontmost(
                window,
                cx,
                "staged chat after picker",
            );
            self.reclaim_gpui_root_for_native_chat_composer(window);
            view.update(cx, |view, cx| {
                view.focus_requested = true;
                view.ensure_input(window, cx);
            });
        });
    }

    /// CDXC:AgentLauncher 2026-09-23 DECISION:
    /// User: sidebar and Cmd+Shift+T launches must accept typing instantly, with preparation in the background, and the initial layout must match the settled chat as closely as possible. This extends the 2026-09-22 instant composer decision: use the normal placeholder, toolbar and agent controls from the first frame, and carry the known identity into the controller so boot cannot briefly erase them.
    pub(crate) fn stage_native_chat_launch(
        &mut self,
        shell_session_id: TerminalSessionId,
        machine_id: &str,
        project_id: &str,
        agent_id: &str,
        name: &str,
        icon: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        let agent = canonical_staged_agent(icon, agent_id);
        let is_local = machine_id == crate::app::gx_chat::LOCAL_MACHINE_ID;
        let remote = (!is_local)
            .then(|| self.gpui_remote_gxserver_chat_target(machine_id))
            .flatten();
        let model_catalog_value = crate::app::gx_chat::current_model_catalog_value();
        let parsed_catalog =
            ghostex_gx_chat_core::menus::catalog::parse_agent_model_catalog(&model_catalog_value)
                .or_else(ghostex_gx_chat_core::menus::catalog::bundled_agent_model_catalog);
        let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
        let local_settings = is_local.then(|| settings_snapshot.object());
        let hud_agents: Vec<Value> = self
            .native_sidebar
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.hud["agents"].as_array().cloned())
            .or_else(|| {
                self.gx_store_launch_hud()
                    .and_then(|hud| hud["agents"].as_array().cloned())
            })
            .or_else(|| self.new_thread_picker_agents.clone())
            .unwrap_or_default();

        // gxserver saves picks atomically before the next HUD refresh. Read once
        // per launch so every agent tab sees the same confirmed generation.
        let pins: ghostex_gx_chat_core::menus::launch_preview::LaunchPins = is_local
            .then(|| {
                std::fs::read(
                    shared_settings::ghostex_storage_paths()
                        .state_dir
                        .join("agent-model-pins.json"),
                )
                .ok()
            })
            .flatten()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();

        let mut available_agents: Vec<Value> = Vec::new();
        let mut enabled_agent_icons: Vec<String> = Vec::new();
        let mut agent_rows: Vec<StagedLaunchAgentRow> = Vec::new();
        for raw_row in &hud_agents {
            if raw_row.get("cliMissing").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let Some(resolved) = resolve_staged_agent_row(
                &pins.preview(raw_row, project_id),
                is_local,
                local_settings,
                parsed_catalog.as_ref(),
            ) else {
                continue;
            };
            if let Some(icon_name) = resolved.icon.as_deref() {
                if !enabled_agent_icons
                    .iter()
                    .any(|existing| existing == icon_name)
                {
                    enabled_agent_icons.push(icon_name.to_string());
                }
            }
            let mut draft_entry = json!({
                "agentId": resolved.agent_id,
                "name": resolved.name,
            });
            if let Some(icon_name) = resolved.icon.as_deref() {
                draft_entry["icon"] = json!(icon_name);
            }
            if let Some(base) = raw_row
                .get("baseAgentId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                draft_entry["baseAgentId"] = json!(base);
            }
            available_agents.push(draft_entry);
            agent_rows.push(resolved);
        }

        let current_row = agent_rows
            .iter()
            .find(|row| row.agent_id == agent_id)
            .cloned()
            .or_else(|| {
                let synthetic = json!({
                    "agentId": agent_id,
                    "name": name,
                    "icon": icon,
                });
                resolve_staged_agent_row(
                    &synthetic,
                    is_local,
                    local_settings,
                    parsed_catalog.as_ref(),
                )
            });
        let non_cli_mode = current_row.as_ref().is_some_and(|row| row.non_cli_mode);
        let selected_options = current_row
            .as_ref()
            .and_then(StagedLaunchAgentRow::selected_options);

        let settings_obj = settings_snapshot.object();
        let chat_settings = json!({
            "hideAccountEmails": crate::app::screenshot_mode::account_emails_hidden(),
            "screenshotMode": crate::app::screenshot_mode::screenshot_mode_on(),
            "modelPicksSessionOnly": settings_obj
                .get("chatModelPickScope")
                .and_then(Value::as_str)
                .map(|scope| scope == "session"),
        });
        let favorites = crate::app::gx_chat::model_favorites();

        let config = NativeChatConfig {
            machine_id: machine_id.into(),
            project_id: project_id.into(),
            session_id: String::new(),
            sidebar_session_id: String::new(),
            shell_session_id,
            client_id: format!("native-desktop-{}", std::process::id()),
            remote,
            app: Some(cx.weak_entity()),
            parent_native_view: self.parent_ns_view,
            initial_snapshot: None,
            initial_presentation: None,
            in_flow: false,
            page_box: None,
        };
        let view = self.insert_native_chat(config, None, cx);
        let staged = StagedLaunchState::new(
            agent,
            agent_id.to_string(),
            name.to_string(),
            icon.map(str::to_string),
            non_cli_mode,
            selected_options,
            Value::Array(available_agents),
            enabled_agent_icons,
            agent_rows,
            model_catalog_value,
            chat_settings,
            favorites,
        );
        view.update(cx, |view, cx| {
            view.snapshot = staged.snapshot(view.status_line_reserved);
            view.staged_launch = Some(staged);
            view.focus_requested = true;
            cx.notify();
        });
    }
}

impl NativeChatView {
    pub(crate) fn bind_launched_session(
        &mut self,
        mut config: NativeChatConfig,
        cx: &mut gpui::Context<Self>,
    ) {
        let presentation = config.initial_presentation.get_or_insert_with(|| json!({}));
        if let Some(staged) = self.staged_launch.take() {
            self.staged_pending_actions = staged.into_bind_handoff(presentation);
        } else {
            for field in ["agent", "sessionAgentId"] {
                if presentation[field].is_null() {
                    presentation[field] = self.snapshot[field].clone();
                }
            }
        }
        self.config = config;
        let runtime = Self::start_runtime(&self.config, cx);
        runtime.set_focused(self.pane_focused);
        #[cfg(not(ghostex_web))]
        runtime.set_window_covered(self.window_covered);
        self.runtime = Some(runtime);
        self.reset_announcements();
        // The new session's chat core has heard none of this view's folds, which the working card
        // reads (search.rs, `sync_search_folds`): send them again on the next frame.
        self.search_folds_sent = None;
        self.draft_coordinator_sent = None;
        cx.notify();
    }

    pub(super) fn retain_launch_welcome(&self, snapshot: &mut serde_json::Value) {
        if self.items.is_empty()
            && self.snapshot["newSessionWelcome"].is_object()
            && (snapshot["status"] == "loading" || snapshot["status"].is_null())
            && snapshot["error"].is_null()
        {
            snapshot["status"] = json!("starting");
            snapshot["loadingStage"] = serde_json::Value::Null;
            snapshot["newSessionWelcome"] = self.snapshot["newSessionWelcome"].clone();
        }
    }
}
