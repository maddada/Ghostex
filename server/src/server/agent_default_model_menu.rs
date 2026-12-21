//! Settings > Agents' per-agent Default model rows: the new session's model picker (gx-chat-core
//! `menus/picker/standalone.rs`) with only that agent's tab, as Settings > Agents' Title
//! Generation Agent draws it (title_agent_menu.rs). Nothing is saved here: the pick lives in the
//! settings file (`agentDefaultModels.<family>`, `agentDefaultEfforts.<family>`), which the client
//! writes, so every call carries the agent and its current model and effort.
//!
//! - `op: "menu"`: `agent` (the agent's icon or id), `model`, `effort`, the view the client keeps
//!   (`tab`, `query`, `legacyOpen`) and its starred models (`favorites`); answers `{ menu }`.
//! - `op: "pick"`: the same, plus `key` (a row of the tab, with `effort` when the keyboard or the
//!   Reasoning list moved one) or `trait: { id, value }` (Reasoning or Context Window); answers
//!   `{ pick: { model, effort }, menu }`.
//!
//! CDXC:AgentProviders 2026-12-08 DECISION:
//! User (Q919, after Settings > Coordinators' Thread models moved to the shared picker): "Use the picker there too". Each agent's Default model row in Settings > Agents opens the shared model picker limited to that agent and saves its model and effort (`agentDefaultEfforts` for every agent, which `resolve_launch_default` in agent_model_pins.rs already reads), replacing the Default model select and OpenCode's separate Default effort row.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/agents/default_model_picker.rs (the rows).

use ghostex_gx_chat_core::menus::picker::model_picker::{
    model_picker_provider, ModelPickerProvider,
};
use ghostex_gx_chat_core::menus::picker::standalone::{
    standalone_model_menu, standalone_pick_row, standalone_pick_trait, StandalonePick,
};
use serde_json::{json, Map, Value};

use super::autopilot_supervisor_menu::{catalog, favorites, view};
use super::*;

pub(crate) const AGENT_DEFAULT_MODEL_MENU_ENDPOINT: &str = "/api/agentDefaultModelMenu";

fn text(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// The agent's tab, and its current pick as the picker reads it.
fn provider_and_pick(
    params: &Map<String, Value>,
) -> Result<(ModelPickerProvider, StandalonePick), DomainStateError> {
    let agent = text(params, "agent");
    let provider = model_picker_provider(Some(agent.as_str())).ok_or_else(|| {
        DomainStateError::bad_request(format!("\"{agent}\" has no model picker."))
    })?;
    Ok((
        provider,
        StandalonePick {
            agent: provider.as_str().to_string(),
            model: text(params, "model"),
            effort: text(params, "effort"),
        },
    ))
}

fn menu_for(
    provider: ModelPickerProvider,
    pick: &StandalonePick,
    params: &Map<String, Value>,
) -> Option<Value> {
    catalog().map(|catalog| {
        standalone_model_menu(
            &catalog,
            &[provider],
            Some(pick),
            &view(params),
            &favorites(params),
        )
    })
}

pub(crate) fn handle_agent_default_model_menu(
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (provider, current) = provider_and_pick(params)?;
    match text(params, "op").as_str() {
        "menu" => Ok(json!({ "menu": menu_for(provider, &current, params) })),
        "pick" => {
            let next = if let Some(change) = params.get("trait").and_then(Value::as_object) {
                standalone_pick_trait(
                    &current,
                    change.get("id").and_then(Value::as_str).unwrap_or_default(),
                    change
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                )
            } else {
                let key = params
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or_else(|| DomainStateError::bad_request("key or trait is required."))?;
                let catalog = catalog().ok_or_else(|| {
                    DomainStateError::bad_request("Ghostex has no model lineup yet.")
                })?;
                standalone_pick_row(
                    &catalog,
                    &[provider],
                    Some(&current),
                    &view(params),
                    &favorites(params),
                    key,
                    params.get("effort").and_then(Value::as_str),
                )
                .ok_or_else(|| DomainStateError::bad_request("That model isn't in the picker."))?
            };
            Ok(json!({
                "pick": { "model": next.model, "effort": next.effort },
                "menu": menu_for(provider, &next, params),
            }))
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown op \"{other}\": use menu or pick."
        ))),
    }
}

pub(crate) async fn handle_agent_default_model_menu_http(
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    match read_domain_rpc_params(body).and_then(|params| handle_agent_default_model_menu(&params)) {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => routed_json(
            Some(endpoint_path),
            StatusCode::BAD_REQUEST,
            rpc_error(error.code, error.message, Some(request_id)),
        ),
    }
}
