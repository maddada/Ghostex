//! Settings > Agents' per-agent Default model rows: the new session's model picker (gx-chat-core
//! `menus/picker/standalone.rs`) with only that agent's tab, as Settings > Agents' Title
//! Generation Agent draws it (title_agent_menu.rs). The pick lives in the settings file
//! (`agentDefaultModels.<family>`, `agentDefaultEfforts.<family>`), so every call carries the
//! agent and its current model and effort. The desktop saves the answer itself; the phone has it
//! saved here.
//!
//! - `op: "menu"`: `agent` (the agent's icon or id), `model`, `effort`, the view the client keeps
//!   (`tab`, `query`, `legacyOpen`) and its starred models (`favorites`); answers `{ menu }`.
//! - `op: "pick"`: the same, plus `key` (a row of the tab, with `effort` when the keyboard or the
//!   Reasoning list moved one) or `trait: { id, value }` (Reasoning or Context Window); answers
//!   `{ pick: { model, effort }, menu }`.
//! - `op: "save"`: a pick that is also saved as that agent's default, from the user's own devices
//!   (`agentDefaultModelWrites` in cli.rs tells a phone this computer takes it).
//!
//! CDXC:AgentProviders 2026-12-08 DECISION:
//! User (Q919, after Settings > Coordinators' Thread models moved to the shared picker): "Use the picker there too". Each agent's Default model row in Settings > Agents opens the shared model picker limited to that agent and saves its model and effort (`agentDefaultEfforts` for every agent, which `resolve_launch_default` in agent_model_pins.rs already reads), replacing the Default model select and OpenCode's separate Default effort row.
//!
//! CDXC:AgentProviders 2026-12-27 DECISION:
//! User (Q3198, "may it change an agent's Default model on your computers?", for phones they have paired): "Yes, add it". `save` is all it opens: one agent's model and effort, picked from this computer's own list, for the user's own devices. `updateSettingsPatch` still refuses both settings from every caller, so no other route or setting came with it; agents keep `ghostex agents default`, which lists the change with an Undo (CDXC:AgentControls 2026-12-24).
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/agents/default_model_picker.rs (the rows), apps/mobile/app/src/screens/settings/AgentDefaultModelRow.tsx (the phone's), server/src/server/tests/agent_default_model_saves.rs (who may save).

use ghostex_gx_chat_core::menus::catalog::{
    agent_lineup, canonical_model_family, AgentModelCatalog,
};
use ghostex_gx_chat_core::menus::picker::model_picker::{
    model_picker_provider, ModelPickerProvider,
};
use ghostex_gx_chat_core::menus::picker::standalone::{
    standalone_model_menu, standalone_offers, standalone_pick_row, standalone_pick_trait,
    StandalonePick,
};
use ghostex_gx_protocol::agent_presets::NEON_HUB_AGENT_ID;
use serde_json::{json, Map, Value};

use super::autopilot_supervisor_menu::{catalog, favorites, view};
use super::zmx_http::SettingsSaveError;
use super::*;
use crate::security::Principal;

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

/// The catalog as the agent's row picks from it: Neon Hub's tab lists its gateway's models alone.
fn agent_catalog(
    provider: ModelPickerProvider,
    params: &Map<String, Value>,
) -> Option<AgentModelCatalog> {
    let mut catalog = catalog()?;
    if canonical_model_family(&text(params, "agent")) == NEON_HUB_AGENT_ID {
        let lineup = agent_lineup(&catalog, NEON_HUB_AGENT_ID)
            .map(std::borrow::Cow::into_owned)
            .unwrap_or_default();
        catalog.agents.insert(provider.as_str().to_string(), lineup);
    }
    Some(catalog)
}

fn menu_for(
    provider: ModelPickerProvider,
    pick: &StandalonePick,
    params: &Map<String, Value>,
) -> Option<Value> {
    agent_catalog(provider, params).map(|catalog| {
        standalone_model_menu(
            &catalog,
            &[provider],
            Some(pick),
            &view(params),
            &favorites(params),
        )
    })
}

/// What the call picks: a row of the tab (`key`) or a footer button (`trait`).
fn picked(
    provider: ModelPickerProvider,
    current: &StandalonePick,
    params: &Map<String, Value>,
) -> Result<StandalonePick, DomainStateError> {
    if let Some(change) = params.get("trait").and_then(Value::as_object) {
        return Ok(standalone_pick_trait(
            current,
            change.get("id").and_then(Value::as_str).unwrap_or_default(),
            change
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ));
    }
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| DomainStateError::bad_request("key or trait is required."))?;
    let catalog = agent_catalog(provider, params).ok_or_else(no_lineup)?;
    standalone_pick_row(
        &catalog,
        &[provider],
        Some(current),
        &view(params),
        &favorites(params),
        key,
        params.get("effort").and_then(Value::as_str),
    )
    .ok_or_else(|| DomainStateError::bad_request("That model isn't in the picker."))
}

fn no_lineup() -> DomainStateError {
    DomainStateError::bad_request("Ghostex has no model lineup yet.")
}

fn pick_answer(
    provider: ModelPickerProvider,
    pick: &StandalonePick,
    params: &Map<String, Value>,
) -> Value {
    json!({
        "pick": { "model": pick.model, "effort": pick.effort },
        "menu": menu_for(provider, pick, params),
    })
}

fn handle_agent_default_model_menu(params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let (provider, current) = provider_and_pick(params)?;
    match text(params, "op").as_str() {
        "menu" => Ok(json!({ "menu": menu_for(provider, &current, params) })),
        "pick" => {
            let next = picked(provider, &current, params)?;
            Ok(pick_answer(provider, &next, params))
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown op \"{other}\": use menu, pick or save."
        ))),
    }
}

/// Why a save did not go through, with the status it is answered with.
fn save_error(status: StatusCode, code: &str, message: String) -> SettingsSaveError {
    SettingsSaveError {
        status,
        code: code.to_string(),
        message,
    }
}

async fn save(
    state: &Arc<AppState>,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, SettingsSaveError> {
    if !caller.is_users_own_caller() {
        let message = "Only your own computer or phone can change this.".to_string();
        crate::audit::record(
            crate::audit::Action::new(
                "settings.ownerOnly",
                "Tried to change an agent's default model",
            )
            .target(text(params, "agent")),
            crate::audit::Actor::current(),
            crate::audit::Outcome::Refused(message.clone()),
            None,
        );
        return Err(save_error(StatusCode::FORBIDDEN, "forbidden", message));
    }
    let bad =
        |error: DomainStateError| save_error(StatusCode::BAD_REQUEST, error.code, error.message);
    let (provider, current) = provider_and_pick(params).map_err(bad)?;
    let next = picked(provider, &current, params).map_err(bad)?;
    // A footer button changes the pick the caller sent, so what comes out is checked too.
    let catalog = agent_catalog(provider, params).ok_or_else(|| bad(no_lineup()))?;
    if !standalone_offers(&catalog, provider, &next) {
        return Err(bad(DomainStateError::bad_request(
            "This computer doesn't have that model or effort.",
        )));
    }
    let agent = text(params, "agent");
    crate::agent_controls::save_agent_default(
        state,
        canonical_model_family(&agent),
        &next.model,
        &next.effort,
    )
    .await?;
    Ok(pick_answer(provider, &next, params))
}

pub(crate) async fn handle_agent_default_model_menu_http(
    state: &Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let answer = match read_domain_rpc_params(body) {
        Ok(params) if text(&params, "op") == "save" => save(state, caller, &params).await,
        Ok(params) => handle_agent_default_model_menu(&params)
            .map_err(|error| save_error(StatusCode::BAD_REQUEST, error.code, error.message)),
        Err(error) => Err(save_error(
            StatusCode::BAD_REQUEST,
            error.code,
            error.message,
        )),
    };
    match answer {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => routed_json(
            Some(endpoint_path),
            error.status,
            rpc_error(&error.code, error.message, Some(request_id)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neon_hubs_lineup_is_the_gateways_models_alone() {
        let catalog = ghostex_gx_chat_core::menus::catalog::parse_agent_model_catalog(&json!({
            "schemaVersion": 1, "updatedAt": "2026-12-22", "effortLabels": {},
            "agents": {
                "opencode": { "name": "OpenCode", "efforts": [], "models": [
                    { "value": "openai/gpt-6-luna", "label": "GPT-6 Luna", "efforts": [], "default": true },
                    { "value": "neon/grok-4-7", "label": "Grok 4.7", "efforts": [] },
                    { "value": "neon/kimi-k3", "label": "Kimi K3", "efforts": [] }
                ] },
                "antigravity": { "name": "Antigravity", "efforts": [], "models": [
                    { "value": "gemini-4-neon", "label": "Gemini 4 Neon", "efforts": [] }
                ] }
            }
        }))
        .expect("catalog");
        let lineup = agent_lineup(&catalog, NEON_HUB_AGENT_ID).expect("lineup");
        let values: Vec<&str> = lineup.models.iter().map(|m| m.value.as_str()).collect();
        assert_eq!(values, ["neon/grok-4-7", "neon/kimi-k3"]);
        assert_eq!(lineup.name, "Neon Hub");
        assert_eq!(agent_lineup(&catalog, "opencode").unwrap().models.len(), 3);
        // The logo on a custom agent is OpenCode's family, with every model.
        assert_eq!(agent_lineup(&catalog, "neon").unwrap().models.len(), 3);
    }
}
