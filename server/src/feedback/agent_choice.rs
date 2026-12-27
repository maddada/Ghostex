//! Which agent and model Send Bug / Feedback's Start Agent runs, decided here for every client.
//! `POST /api/feedbackAgentOptions` answers what the pop-up's Agent pill offers, and
//! `startFeedbackAgent` (agent.rs) starts what this module resolves.
//!
//! CDXC:Feedback 2026-12-16 DECISION:
//! Issue #1706, user (Q1698 "Default Prompt Agent, shown and changeable on the card", Q1700 "just show this text in an i icon that can be hovered"): Start Agent runs Settings > Agents > Default Prompt Agent on that agent's usual new-session model, never "the agent you picked last" (the desktop sent that by accident since 2026-10-30 while the phone already used Default Prompt Agent). The pop-up shows the agent and model on a pill before Start, the pill picks another agent or model for bug reports (the client keeps that pick), and where the default comes from sits behind an info icon.
//! SEE-ALSO: apps/desktop/src/app/window/feedback_modal/agent_pill.rs, apps/mobile/app/src/screens/FeedbackScreen.tsx.

use axum::http::StatusCode;
use ghostex_gx_chat_core::menus::catalog::{
    is_placeholder_model_value, parse_agent_model_catalog, LEGACY_GROUP_ID,
};
use ghostex_gx_chat_core::menus::option_catalog::session_option_catalog;
use ghostex_gx_chat_core::menus::picker::model_picker::model_picker_provider;
use serde_json::{json, Map, Value};

use crate::agent_model_pins::{model_offers_effort, pin_family, resolve_launch_default};
use crate::agents::read_agent_settings;
use crate::domain::{DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::sidebar_hud::sidebar_agent_buttons_from_projects;
use crate::storage::open_gxserver_database;

pub(crate) const FEEDBACK_AGENT_OPTIONS_ENDPOINT: &str = "/api/feedbackAgentOptions";

/// The agents Start Agent can run: the sidebar's agents that have a launch command.
pub(super) fn feedback_agents(projects: &[Value]) -> Vec<Value> {
    sidebar_agent_buttons_from_projects(projects)
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        // CDXC:Feedback 2026-12-16 DECISION: user, on the finished pill (Q1723): "remove claude cloud from being an option here". A bug report runs on this computer, reading its logs and settings, so Claude (cloud) is never offered or started for one.
        .filter(|agent| {
            field(agent, "agentId") != "claude-cloud" && field(agent, "icon") != "claude-cloud"
        })
        .filter(|agent| {
            agent
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|command| !command.trim().is_empty())
        })
        .collect()
}

/// The asked agent when it can run, else Default Prompt Agent, else the first agent.
pub(super) fn resolve_feedback_agent<'a>(
    agents: &'a [Value],
    settings: &Map<String, Value>,
    asked: &str,
) -> Option<&'a Value> {
    let default = settings
        .get("defaultPromptAgentId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    [asked.trim(), default.trim()]
        .into_iter()
        .filter(|id| !id.is_empty())
        .find_map(|id| {
            agents
                .iter()
                .find(|agent| agent.get("agentId").and_then(Value::as_str) == Some(id))
        })
        .or_else(|| agents.first())
}

fn field<'a>(agent: &'a Value, key: &str) -> &'a str {
    agent
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// The models a bug report can start this agent on, `[{ value, label }]`: its lineup's current
/// models, only for agents whose start takes a model.
fn agent_models(icon: &str) -> Vec<Value> {
    if pin_family(icon).is_none() {
        return Vec::new();
    }
    let Some(provider) = model_picker_provider(Some(icon)) else {
        return Vec::new();
    };
    let Some(catalog) = parse_agent_model_catalog(&crate::agent_model_catalog::current()) else {
        return Vec::new();
    };
    let Some(lineup) = session_option_catalog(&catalog, Some(provider.as_str())) else {
        return Vec::new();
    };
    lineup
        .model
        .choice_list()
        .iter()
        .filter(|choice| choice.group.as_deref() != Some(LEGACY_GROUP_ID))
        .filter(|choice| !is_placeholder_model_value(&choice.value))
        .map(|choice| json!({ "value": choice.value, "label": choice.label }))
        .collect()
}

/// The model a new session of this agent starts on when the report names none, as its label, and
/// its effort as `{ value, label }`; `None` when the agent picks its own.
fn usual_start(
    icon: &str,
    models: &[Value],
    settings: &Map<String, Value>,
) -> Option<(String, Option<Value>)> {
    let family = pin_family(icon)?;
    let pin = resolve_launch_default(family, Some(settings))?;
    let effort = pin
        .effort
        .as_deref()
        .filter(|effort| {
            let entry = crate::agent_model_catalog::catalog_model(family, &pin.model);
            model_offers_effort(family, entry.as_ref(), effort)
        })
        .and_then(|effort| {
            let catalog = parse_agent_model_catalog(&crate::agent_model_catalog::current())?;
            Some(json!({ "value": effort, "label": catalog.effort_label(effort) }))
        });
    let label = pin
        .model_label
        .clone()
        .or_else(|| {
            models
                .iter()
                .find(|row| row["value"] == pin.model.as_str())
                .and_then(|row| row["label"].as_str().map(str::to_string))
        })
        .unwrap_or(pin.model);
    Some((label, effort))
}

/// The model the report asked for, when this agent offers it.
pub(super) fn requested_feedback_model(agent: &Value, asked: &str) -> Option<String> {
    let asked = asked.trim();
    if asked.is_empty() {
        return None;
    }
    agent_models(field(agent, "icon"))
        .iter()
        .any(|row| row["value"] == asked)
        .then(|| asked.to_string())
}

fn feedback_agent_options(state: &AppState) -> Result<Value, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let projects = DomainRepository::new(&db, &state.metadata.server_id).list_projects()?;
    let agents = feedback_agents(&projects);
    let settings = read_agent_settings(&db)?;
    let default_agent_id = resolve_feedback_agent(&agents, &settings, "")
        .map(|agent| field(agent, "agentId").to_string());
    let rows: Vec<Value> = agents
        .iter()
        .map(|agent| {
            let icon = field(agent, "icon");
            let models = agent_models(icon);
            let (usual, effort) = usual_start(icon, &models, &settings).unzip();
            json!({
                "agentId": field(agent, "agentId"),
                "name": agent.get("name").and_then(Value::as_str).map(str::trim).filter(|name| !name.is_empty()).unwrap_or(field(agent, "agentId")),
                "icon": icon,
                "usualModel": usual,
                "usualEffort": effort.flatten(),
                "models": models,
            })
        })
        .collect();
    Ok(json!({ "defaultAgentId": default_agent_id, "agents": rows }))
}

/// `feedbackAgentOptions {}` answers `{ defaultAgentId, agents: [{ agentId, name, icon,
/// usualModel, usualEffort: { value, label }, models: [{ value, label }] }] }`.
pub(crate) async fn handle_feedback_agent_options_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
) -> RoutedResponse {
    let worker_state = state.clone();
    match tokio::task::spawn_blocking(move || feedback_agent_options(&worker_state)).await {
        Ok(Ok(result)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Ok(Err(error)) => domain_error_response(endpoint_path, request_id, error),
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("The agent list could not be read: {error}"),
            },
        ),
    }
}
