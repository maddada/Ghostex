use crate::*;
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) fn resolve_staged_agent_row(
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
    // Neon Hub keeps its own default model, never OpenCode's (server agent_model_pins.rs).
    let default_key = if ghostex_gx_protocol::agent_presets::is_neon_hub(&agent_id) {
        agent_id.as_str()
    } else {
        family
    };
    // `hud["agents"]` belongs to the local gxserver; only trust its per-computer `nonCliMode` and
    // `defaultModel` pins on local launches. Remote launches wait for their own server.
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
    let mut default_effort_label = is_local
        .then(|| {
            row.get("defaultEffortLabel")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .flatten();

    // A saved command wins even over Settings. The catalog supplies labels only.
    if row["fixedLaunchModel"] != true {
        if let Some(settings) = local_settings {
            if let Some(explicit) = settings
                .get("agentDefaultModels")
                .and_then(Value::as_object)
                .and_then(|map| map.get(default_key).or_else(|| map.get(&agent_id)))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| {
                    !v.is_empty()
                        && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(v)
                        && ghostex_gx_protocol::agent_presets::agent_offers_model(&agent_id, v)
                })
            {
                if default_model.as_deref() != Some(explicit) {
                    default_model = Some(explicit.to_string());
                    default_model_label = None;
                    default_effort_label = None;
                    default_effort = settings
                        .get("agentDefaultEfforts")
                        .and_then(Value::as_object)
                        .and_then(|map| map.get(default_key).or_else(|| map.get(&agent_id)))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_string);
                }
            }
        }
    }
    if default_model_label.is_none() {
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

/// One HUD agent entry kept by [`StagedLaunchState`] so switching agent tabs while
/// `/api/createAgentSession` is still in flight updates the welcome title, icon, Native mode and
/// default model immediately.
#[cfg_attr(ghostex_web, allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct StagedLaunchAgentRow {
    pub(crate) agent_id: String,
    pub(crate) name: String,
    pub(crate) icon: Option<String>,
    pub(crate) non_cli_mode: bool,
    pub(crate) default_model: Option<String>,
    pub(crate) default_model_label: Option<String>,
    pub(crate) default_effort: Option<String>,
    pub(crate) default_effort_label: Option<String>,
}

/// Canonical chat agent name for a HUD launcher icon/id (matches `stage_native_chat_launch`).
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn canonical_staged_agent(icon: Option<&str>, agent_id: &str) -> String {
    match icon {
        Some("cursor-cli") => "cursor",
        Some("antigravity-cli") => "antigravity",
        Some("hermes-agent") => "hermes",
        Some("grok-build") => "grok",
        // Neon Hub's logo: its chats are OpenCode's.
        Some("neon") => "opencode",
        Some(icon) => icon,
        None => agent_id,
    }
    .to_string()
}

/// Local in-memory `ChatCore` backing a brand-new staged chat tab BEFORE `/api/createAgentSession`
/// returns and `bind_launched_session` attaches the live runtime worker.
///
/// Running `gx-chat-core` directly here keeps 100% of model-picker rules (tabs, search, stars,
/// legacy fold, side lists, 1M/200K variants, Reasoning/Fast/Plan traits, cross-agent draft switch)
/// in the single chat brain while making the model pill visible and interactive at T=0ms.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) struct StagedLaunchState {
    core: ghostex_gx_chat_core::ChatCore,
    original_agent: String,
    original_agent_id: String,
    original_non_cli_mode: bool,
    available_agents: Value,
    enabled_agent_icons: Vec<String>,
    agent_rows: Vec<StagedLaunchAgentRow>,
    model_catalog: Value,
    chat_settings: Value,
    /// `(agentId, model, effort)` when the user switched to another agent tab while staged.
    switched_agent: Option<(String, Option<String>, Option<String>)>,
    last_pick_secondary: bool,
    welcome_agent_name: String,
    welcome_icon: Option<String>,
    random_seq: u64,
}

#[cfg_attr(ghostex_web, allow(dead_code))]
impl StagedLaunchState {
    fn context_at(&mut self) -> ghostex_gx_chat_core::ChatContext {
        self.random_seq = self.random_seq.wrapping_add(1);
        let now_ms = crate::app::gx_chat::now_millis() as f64;
        ghostex_gx_chat_core::ChatContext {
            now_ms,
            random_ids: [self.random_seq as u128, 0],
            ..Default::default()
        }
    }

    pub(super) fn build_selected_options(
        model: Option<&str>,
        model_label: Option<&str>,
        effort: Option<&str>,
        effort_label: Option<&str>,
    ) -> Option<Value> {
        let mut selection = serde_json::Map::new();
        if let Some(model) = model.map(str::trim).filter(|s| !s.is_empty()) {
            let label = model_label
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| ghostex_gx_chat_core::menus::catalog::humanize_raw_model_slug(model))
                .unwrap_or_else(|| model.to_string());
            selection.insert(
                "model".to_string(),
                json!({ "value": model, "label": label, "source": "launch" }),
            );
        }
        if let Some(effort) = effort.map(str::trim).filter(|s| !s.is_empty()) {
            let label = effort_label
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(effort);
            selection.insert(
                "effort".to_string(),
                json!({ "value": effort, "label": label, "source": "launch" }),
            );
        }
        (!selection.is_empty()).then_some(Value::Object(selection))
    }

    #[allow(clippy::too_many_arguments)]
    fn boot_core(
        agent: &str,
        agent_id: &str,
        non_cli_mode: bool,
        selected_options: Option<Value>,
        available_agents: &Value,
        enabled_agent_icons: &[String],
        model_catalog: &Value,
        chat_settings: &Value,
        favorites: &[String],
        ctx: ghostex_gx_chat_core::ChatContext,
    ) -> ghostex_gx_chat_core::ChatCore {
        let mut presentation = json!({
            "agent": agent,
            "sessionAgentId": agent_id,
            "nonCliMode": non_cli_mode,
        });
        if available_agents
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
        {
            presentation["availableAgents"] = available_agents.clone();
        }
        if !enabled_agent_icons.is_empty() {
            presentation["enabledAgentIcons"] = json!(enabled_agent_icons);
        }
        if let Some(selected) = selected_options {
            presentation["selectedOptions"] = selected;
        }
        let mut core = ghostex_gx_chat_core::ChatCore::new();
        let _ = core.handle(
            ghostex_gx_chat_core::Event::Start(Box::new(ghostex_gx_chat_core::StartConfig {
                client_id: "staged".to_string(),
                project_id: "staged".to_string(),
                session_id: "staged".to_string(),
                initial_presentation: Some(presentation),
                ..Default::default()
            })),
            ctx.clone(),
        );
        let _ = core.handle(
            ghostex_gx_chat_core::Event::ComposerBootRead(Box::new(
                ghostex_gx_chat_core::ComposerBootRead {
                    session_key: "staged".to_string(),
                    client_id: "staged".to_string(),
                    model_catalog: model_catalog.clone(),
                    chat_settings: chat_settings.clone(),
                    ..Default::default()
                },
            )),
            ctx.clone(),
        );
        let serialized_favs =
            ghostex_gx_chat_core::menus::picker::favorites::serialize_model_favorites(favorites);
        let _ = core.handle(
            ghostex_gx_chat_core::Event::StorageLoaded {
                key: ghostex_gx_chat_core::menus::picker::favorites::model_favorites_key(),
                value: Some(serialized_favs),
            },
            ctx,
        );
        core
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        agent: String,
        agent_id: String,
        agent_name: String,
        icon: Option<String>,
        non_cli_mode: bool,
        selected_options: Option<Value>,
        available_agents: Value,
        enabled_agent_icons: Vec<String>,
        agent_rows: Vec<StagedLaunchAgentRow>,
        model_catalog: Value,
        chat_settings: Value,
        favorites: Vec<String>,
    ) -> Self {
        let mut ctx = ghostex_gx_chat_core::ChatContext {
            now_ms: crate::app::gx_chat::now_millis() as f64,
            random_ids: [1, 0],
            ..Default::default()
        };
        let core = Self::boot_core(
            &agent,
            &agent_id,
            non_cli_mode,
            selected_options,
            &available_agents,
            &enabled_agent_icons,
            &model_catalog,
            &chat_settings,
            &favorites,
            std::mem::take(&mut ctx),
        );
        Self {
            core,
            original_agent: agent,
            original_agent_id: agent_id,
            original_non_cli_mode: non_cli_mode,
            available_agents,
            enabled_agent_icons,
            agent_rows,
            model_catalog,
            chat_settings,
            switched_agent: None,
            last_pick_secondary: false,
            welcome_agent_name: agent_name,
            welcome_icon: icon,
            random_seq: 1,
        }
    }

    pub(crate) fn snapshot(&self, status_line_reserved: bool) -> Arc<Value> {
        let mut snap = serde_json::to_value(self.core.document()).unwrap_or_else(|_| json!({}));
        snap["status"] = json!("starting");
        snap["loadingStage"] = Value::Null;
        snap["agent"] = json!(self.core.state().session.agent);
        snap["sessionAgentId"] = json!(self.core.state().session.session_agent_id);
        snap["composerPlaceholder"] =
            json!(ghostex_gx_chat_core::composer::policy::DESKTOP_COMPOSER_PLACEHOLDER);
        snap["composerActions"] = json!({"summary": true, "note": false, "stash": true, "attach": true, "terminal": true});
        if snap["optionLabels"].is_object() {
            snap["optionLabels"]["showModel"] = json!(true);
            if snap["optionLabels"]["agentIcon"].is_null() {
                snap["optionLabels"]["agentIcon"] = json!(self.welcome_icon);
            }
            if self.welcome_icon.as_deref() == Some("zcode")
                && snap["optionLabels"]["model"].is_null()
            {
                snap["optionLabels"]["model"] = json!(self.welcome_agent_name);
                snap["optionLabels"]["modelDisplay"] = json!(self.welcome_agent_name);
            }
        }
        if snap["contextMeter"].is_null()
            && matches!(self.welcome_icon.as_deref(), Some("codex" | "claude"))
        {
            snap["contextMeter"] = json!({
                "tooltip": "Context usage not yet reported",
                "statusLineReserved": status_line_reserved,
                "starred": []
            });
        }
        snap["newSessionWelcome"] = json!({
            "agentName": self.welcome_agent_name,
            "icon": self.welcome_icon,
            "showTitle": true,
            "title": format!("What should we build with {}?", self.welcome_agent_name)
        });
        Arc::new(snap)
    }

    fn resolve_label_for_model(&self, agent: &str, model: &str) -> String {
        if let Some(catalog) =
            ghostex_gx_chat_core::menus::catalog::parse_agent_model_catalog(&self.model_catalog)
                .or_else(ghostex_gx_chat_core::menus::catalog::bundled_agent_model_catalog)
        {
            let family = ghostex_gx_chat_core::menus::catalog::canonical_model_family(agent);
            if let Some(found) = catalog.agents.get(family).and_then(|a| {
                a.models
                    .iter()
                    .find(|m| m.value == model)
                    .map(|m| m.label.clone())
            }) {
                return found;
            }
        }
        ghostex_gx_chat_core::menus::catalog::humanize_raw_model_slug(model)
            .unwrap_or_else(|| model.to_string())
    }

    fn apply_staged_agent_switch(
        &mut self,
        target_agent_id: String,
        agent_model: Option<String>,
        agent_effort: Option<String>,
    ) {
        let row = self
            .agent_rows
            .iter()
            .find(|row| row.agent_id == target_agent_id)
            .cloned();
        let target_icon = row.as_ref().and_then(|r| r.icon.clone());
        let target_agent = canonical_staged_agent(target_icon.as_deref(), &target_agent_id);
        let target_name = row
            .as_ref()
            .map(|r| r.name.clone())
            .unwrap_or_else(|| target_agent_id.clone());
        let target_non_cli = row.as_ref().is_some_and(|r| r.non_cli_mode);
        let effective_model = agent_model
            .clone()
            .or_else(|| row.as_ref().and_then(|r| r.default_model.clone()));
        let effective_model_label = agent_model
            .as_deref()
            .map(|m| self.resolve_label_for_model(&target_agent, m))
            .or_else(|| row.as_ref().and_then(|r| r.default_model_label.clone()));
        let effective_effort = agent_effort
            .clone()
            .or_else(|| row.as_ref().and_then(|r| r.default_effort.clone()));
        let effective_effort_label = if agent_effort.is_some() {
            None
        } else {
            row.as_ref().and_then(|r| r.default_effort_label.clone())
        };
        let selected_options = Self::build_selected_options(
            effective_model.as_deref(),
            effective_model_label.as_deref(),
            effective_effort.as_deref(),
            effective_effort_label.as_deref(),
        );
        let favorites = crate::app::gx_chat::model_favorites();
        let ctx = self.context_at();
        self.core = Self::boot_core(
            &target_agent,
            &target_agent_id,
            target_non_cli,
            selected_options,
            &self.available_agents,
            &self.enabled_agent_icons,
            &self.model_catalog,
            &self.chat_settings,
            &favorites,
            ctx,
        );
        self.welcome_agent_name = target_name;
        self.welcome_icon = target_icon;
        if target_agent_id == self.original_agent_id {
            self.switched_agent = None;
            // Re-record any explicit model/effort pick on the original agent inside `self.core`'s
            // outbox so `into_bind_handoff` replays it onto the live runtime.
            if let Some(model) = agent_model.filter(|m| !m.is_empty()) {
                let model_id = ghostex_gx_chat_core::menus::option_catalog::session_option_catalog(
                    &self.core.state().menus.model_catalog,
                    Some(&target_agent),
                )
                .map(|c| c.model.id)
                .unwrap_or_else(|| "model".to_string());
                let _ = self.drive_action(json!({
                    "type": "selectOption",
                    "descriptorId": model_id,
                    "value": model,
                    "secondary": self.last_pick_secondary,
                    "force": true,
                }));
                if let Some(effort) = agent_effort.filter(|e| !e.is_empty()) {
                    let _ = self.drive_action(json!({
                        "type": "selectOption",
                        "descriptorId": "effort",
                        "value": effort,
                        "secondary": self.last_pick_secondary,
                        "force": true,
                    }));
                }
            }
        } else {
            self.switched_agent = Some((target_agent_id, agent_model, agent_effort));
        }
    }

    fn drive_action(&mut self, action: Value) -> Option<Value> {
        let Ok(user_action) = serde_json::from_value::<ghostex_gx_chat_core::UserAction>(action)
        else {
            return None;
        };
        let favorites_key = ghostex_gx_chat_core::menus::picker::favorites::model_favorites_key();
        let mut queue: std::collections::VecDeque<ghostex_gx_chat_core::Event> =
            std::collections::VecDeque::from([ghostex_gx_chat_core::Event::Action(Box::new(
                user_action,
            ))]);
        let mut host_event: Option<Value> = None;
        let mut rounds = 0;
        while let Some(event) = queue.pop_front() {
            rounds += 1;
            if rounds > 8 {
                break;
            }
            let ctx = self.context_at();
            let effects = self.core.handle(event, ctx);
            for effect in effects {
                match effect {
                    ghostex_gx_chat_core::Effect::HostAction { action, params } => {
                        if action == "selectOption" {
                            if let Ok(replayed) =
                                serde_json::from_value::<ghostex_gx_chat_core::UserAction>(*params)
                            {
                                queue.push_back(ghostex_gx_chat_core::Event::Action(Box::new(
                                    replayed,
                                )));
                            }
                        } else if action == "openSettingsPage" {
                            host_event = Some(json!({
                                "action": action,
                                "params": *params,
                            }));
                        }
                    }
                    ghostex_gx_chat_core::Effect::ReadStorage { key } if key == favorites_key => {
                        let current =
                            ghostex_gx_chat_core::menus::picker::favorites::serialize_model_favorites(
                                &crate::app::gx_chat::model_favorites(),
                            );
                        queue.push_back(ghostex_gx_chat_core::Event::StorageLoaded {
                            key,
                            value: Some(current),
                        });
                    }
                    ghostex_gx_chat_core::Effect::WriteStorage { key, value, .. }
                        if key == favorites_key =>
                    {
                        crate::app::gx_chat::write_model_favorites(value.as_deref());
                    }
                    ghostex_gx_chat_core::Effect::FlushStorage { store } => {
                        queue.push_back(ghostex_gx_chat_core::Event::StorageWritten {
                            key: ghostex_gx_chat_core::StorageKey {
                                store,
                                suffix: String::new(),
                            },
                            error: None,
                        });
                    }
                    ghostex_gx_chat_core::Effect::SendRpc {
                        method: ghostex_gx_chat_core::ChatRpcMethod::SwitchDraftAgent,
                        params,
                        ..
                    } => {
                        if let Some(target_id) = params
                            .get("agentId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                        {
                            let model = params
                                .get("agentModel")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                            let effort = params
                                .get("agentEffort")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string);
                            self.apply_staged_agent_switch(target_id, model, effort);
                            return host_event;
                        }
                    }
                    _ => {}
                }
            }
        }
        host_event
    }

    pub(crate) fn handle_action(
        &mut self,
        action: Value,
        status_line_reserved: bool,
    ) -> (Option<Arc<Value>>, Option<Value>) {
        let Some(kind) = action.get("type").and_then(Value::as_str) else {
            return (None, None);
        };
        if !matches!(
            kind,
            "modelMenuView"
                | "modelMenuFavorite"
                | "modelMenuPick"
                | "modelMenuTrait"
                | "selectOption"
                | "switchDraftAgent"
                | "setDraftCoordinator"
                | "openAgentSettings"
        ) {
            return (None, None);
        }
        if matches!(kind, "modelMenuPick" | "modelMenuTrait" | "selectOption") {
            self.last_pick_secondary = action
                .get("secondary")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        }
        let host_event = self.drive_action(action);
        (Some(self.snapshot(status_line_reserved)), host_event)
    }

    fn selected_options_from_core(&self) -> Option<Value> {
        let state = self.core.state();
        let values = state.menus.options.state();
        let catalog = ghostex_gx_chat_core::menus::option_catalog::session_option_catalog(
            &state.menus.model_catalog,
            state.session.agent.as_deref(),
        );
        let model_id = catalog
            .as_ref()
            .map(|c| c.model.id.as_str())
            .unwrap_or("model");
        let mut selected = serde_json::Map::new();
        if let Some(entry) = values.get(model_id) {
            let label = entry
                .label
                .clone()
                .or_else(|| {
                    catalog.as_ref().and_then(|c| {
                        ghostex_gx_chat_core::menus::option_values::option_value_label(
                            &state.menus.model_catalog,
                            &c.model,
                            values,
                        )
                    })
                })
                .unwrap_or_else(|| entry.value.clone());
            selected.insert(
                "model".to_string(),
                json!({ "value": entry.value, "label": label, "source": "launch" }),
            );
        }
        if let Some(entry) = values.get("effort") {
            let label = entry
                .label
                .clone()
                .unwrap_or_else(|| state.menus.model_catalog.effort_label(&entry.value));
            selected.insert(
                "effort".to_string(),
                json!({ "value": entry.value, "label": label, "source": "launch" }),
            );
        }
        if let Some(entry) = values.get("mode") {
            selected.insert(
                "mode".to_string(),
                json!({
                    "value": entry.value,
                    "label": entry.label.as_deref().unwrap_or(entry.value.as_str()),
                    "source": "launch",
                }),
            );
        }
        if let Some(entry) = values.get("fastMode") {
            selected.insert("fast".to_string(), json!(entry.value == "on"));
        }
        if let Some(entry) =
            values.get(ghostex_gx_chat_core::menus::option_menu::NATIVE_PLAN_MODE_ID)
        {
            selected.insert("plan".to_string(), json!(entry.value == "plan"));
        }
        if selected.is_empty() {
            state.session.selected_options.clone()
        } else {
            Some(Value::Object(selected))
        }
    }

    /// Transfers staged launch metadata into `presentation` (so the live `ChatCore` starts on the
    /// exact same model/tabs/mode with zero flicker) and returns any user picks made while staged
    /// to replay as soon as `composerInit` lands.
    pub(crate) fn into_bind_handoff(self, presentation: &mut Value) -> Vec<Value> {
        presentation["agent"] = json!(self.original_agent);
        presentation["sessionAgentId"] = json!(self.original_agent_id);
        if self
            .available_agents
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
        {
            presentation["availableAgents"] = self.available_agents.clone();
        }
        if !self.enabled_agent_icons.is_empty() {
            presentation["enabledAgentIcons"] = json!(self.enabled_agent_icons);
        }
        presentation["nonCliMode"] = json!(self.original_non_cli_mode);

        if let Some((target_agent_id, target_model, target_effort)) = self.switched_agent {
            let mut switch = json!({
                "type": "switchDraftAgent",
                "agentId": target_agent_id,
            });
            if let Some(model) = target_model.filter(|m| !m.is_empty()) {
                switch["model"] = json!(model);
            }
            if let Some(effort) = target_effort.filter(|e| !e.is_empty()) {
                switch["effort"] = json!(effort);
            }
            return vec![switch];
        }

        if let Some(selected) = self.selected_options_from_core() {
            presentation["selectedOptions"] = selected;
        }

        let Some(intent) = self.core.state().pickers.model_selection.outbox.clone() else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        let model_id = ghostex_gx_chat_core::menus::option_catalog::session_option_catalog(
            &self.core.state().menus.model_catalog,
            Some(&self.original_agent),
        )
        .map(|c| c.model.id)
        .unwrap_or_else(|| "model".to_string());
        if !intent.model.is_empty() {
            actions.push(json!({
                "type": "selectOption",
                "descriptorId": model_id,
                "value": intent.model,
                "secondary": self.last_pick_secondary,
                "force": true,
            }));
        }
        if !intent.effort.is_empty() {
            actions.push(json!({
                "type": "selectOption",
                "descriptorId": "effort",
                "value": intent.effort,
                "secondary": self.last_pick_secondary,
                "force": true,
            }));
        }
        let native_codex = self.original_non_cli_mode && self.original_agent == "codex";
        for (key, value) in intent.options {
            let Some(val) = value.as_str() else {
                continue;
            };
            let descriptor_id =
                if native_codex && key == "mode" && matches!(val, "plan" | "default") {
                    ghostex_gx_chat_core::menus::option_menu::NATIVE_PLAN_MODE_ID
                } else {
                    key.as_str()
                };
            actions.push(json!({
                "type": "selectOption",
                "descriptorId": descriptor_id,
                "value": val,
                "force": true,
            }));
        }
        actions
    }
}

impl StagedLaunchAgentRow {
    pub(super) fn selected_options(&self) -> Option<Value> {
        StagedLaunchState::build_selected_options(
            self.default_model.as_deref(),
            self.default_model_label.as_deref(),
            self.default_effort.as_deref(),
            self.default_effort_label.as_deref(),
        )
    }
}
