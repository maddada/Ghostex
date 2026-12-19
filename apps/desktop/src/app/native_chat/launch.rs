use super::state::{
    NativeChatConfig, NativeChatView, StagedLaunchAgentRow, StagedLaunchState,
    canonical_staged_agent,
};
use crate::*;
use serde_json::{Value, json};

fn resolve_staged_agent_row(
    row: &Value,
    is_local: bool,
    local_settings: Option<&serde_json::Map<String, Value>>,
    catalog: Option<&ghostex_gx_chat_core::menus::catalog::AgentModelCatalog>,
) -> Option<StagedLaunchAgentRow> {
    let agent_id = row
        .get("agentId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let name = row
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&agent_id)
        .to_string();
    let icon = gpui_sidebar_agent_icon(
        row.get("icon")
            .and_then(Value::as_str)
            .or(Some(agent_id.as_str())),
    )
    .map(str::to_string);
    let agent = canonical_staged_agent(icon.as_deref(), &agent_id);
    let family = ghostex_gx_chat_core::menus::catalog::canonical_model_family(&agent);
    // `hud["agents"]` belongs to the local gxserver; only trust its per-computer `nonCliMode` and
    // `defaultModel` pins on local launches. Remote launches fall back cleanly to the catalog.
    let non_cli_mode = is_local
        && row
            .get("nonCliMode")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                local_settings.is_some_and(|settings| {
                    let explicit = settings
                        .get("agentSessionMode")
                        .and_then(Value::as_object)
                        .and_then(|modes| modes.get(family).or_else(|| modes.get(&agent_id)))
                        .and_then(Value::as_str);
                    match explicit {
                        Some(mode) => mode.eq_ignore_ascii_case("non-cli"),
                        None => {
                            settings
                                .get("agentAcpMode")
                                .and_then(Value::as_object)
                                .and_then(|modes| {
                                    modes.get(family).or_else(|| modes.get(&agent_id))
                                })
                                .and_then(Value::as_bool)
                                == Some(true)
                        }
                    }
                })
            });
    let mut default_model = is_local
        .then(|| {
            row.get("defaultModel")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .flatten();
    let mut default_model_label = is_local
        .then(|| {
            row.get("defaultModelLabel")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .flatten();
    let mut default_effort = is_local
        .then(|| {
            row.get("defaultEffort")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .flatten();
    let default_effort_label = is_local
        .then(|| {
            row.get("defaultEffortLabel")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .flatten();

    // Fallback when HUD came from an older gxserver without per-agent `defaultModel`:
    // check explicit local Settings > Agents overrides, then the catalog's concrete default.
    if default_model.is_none() {
        if let Some(settings) = local_settings {
            if let Some(explicit) = settings
                .get("agentDefaultModels")
                .and_then(Value::as_object)
                .and_then(|map| map.get(family).or_else(|| map.get(&agent_id)))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| {
                    !v.is_empty()
                        && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(v)
                })
            {
                default_model = Some(explicit.to_string());
                if default_effort.is_none() {
                    default_effort = settings
                        .get("agentDefaultEfforts")
                        .and_then(Value::as_object)
                        .and_then(|map| map.get(family).or_else(|| map.get(&agent_id)))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_string);
                }
            }
        }
    }
    if default_model.is_none() {
        if let Some((model, label, effort)) = catalog.and_then(|cat| {
            ghostex_gx_chat_core::menus::catalog::resolved_default_model(cat, family)
        }) {
            default_model = Some(model);
            default_model_label = Some(label);
            if default_effort.is_none() {
                default_effort = effort;
            }
        }
    } else if default_model_label.is_none() {
        if let (Some(cat), Some(model)) = (catalog, default_model.as_deref()) {
            default_model_label = cat
                .agents
                .get(family)
                .and_then(|a| a.models.iter().find(|m| m.value == model))
                .map(|m| m.label.clone())
                .or_else(|| ghostex_gx_chat_core::menus::catalog::humanize_raw_model_slug(model));
        }
    }
    if default_effort.is_none() {
        if let (Some(cat), Some(model)) = (catalog, default_model.as_deref()) {
            default_effort = cat.agents.get(family).and_then(|a| {
                a.models
                    .iter()
                    .find(|m| m.value == model)
                    .and_then(|m| m.default_effort.clone())
                    .or_else(|| a.default_effort.clone())
            });
        }
    }
    Some(StagedLaunchAgentRow {
        agent_id,
        name,
        icon,
        non_cli_mode,
        default_model,
        default_model_label,
        default_effort,
        default_effort_label,
    })
}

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
            .then(|| self.gpui_remote_gxserver_request_target(machine_id))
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

        let mut available_agents: Vec<Value> = Vec::new();
        let mut enabled_agent_icons: Vec<String> = Vec::new();
        let mut agent_rows: Vec<StagedLaunchAgentRow> = Vec::new();
        for raw_row in &hud_agents {
            if raw_row.get("cliMissing").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let Some(resolved) = resolve_staged_agent_row(
                raw_row,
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
        let selected_options = current_row.as_ref().and_then(|row| {
            let mut sel = serde_json::Map::new();
            if let Some(model) = row.default_model.as_deref() {
                let label = row.default_model_label.as_deref().unwrap_or(model);
                sel.insert(
                    "model".to_string(),
                    json!({ "value": model, "label": label, "source": "launch" }),
                );
            }
            if let Some(effort) = row.default_effort.as_deref() {
                let label = row.default_effort_label.as_deref().unwrap_or(effort);
                sel.insert(
                    "effort".to_string(),
                    json!({ "value": effort, "label": label, "source": "launch" }),
                );
            }
            (!sel.is_empty()).then_some(Value::Object(sel))
        });

        let settings_obj = settings_snapshot.object();
        let chat_settings = json!({
            "hideAccountEmails": crate::app::screenshot_mode::account_emails_hidden(),
            "screenshotMode": crate::app::screenshot_mode::screenshot_mode_on(),
            "modelPicksSessionOnly": settings_obj
                .get("chatModelPickScope")
                .and_then(Value::as_str)
                .map(|scope| scope == "session"),
            "allOrchestratorEfforts": settings_obj
                .get("orchestratorAllEfforts")
                .and_then(Value::as_bool),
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
        self.runtime = Some(runtime);
        self.reset_announcements();
        // The new session's chat core has heard none of this view's folds, which the working card
        // reads (search.rs, `sync_search_folds`): send them again on the next frame.
        self.search_folds_sent = None;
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
