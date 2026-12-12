//! Settings > Agents' Quick tasks model row (the `sessionTitleGeneration*` keys): the new session's model picker (gx-chat-core
//! `menus/picker/standalone.rs`), over the agents the title job can run, as Settings > Autopilot's
//! supervisor rows draw it (autopilot_supervisor_menu.rs). Nothing is saved here: the pick lives in
//! the settings file (`sessionTitleGenerationAgent`, `sessionTitleGenerationModel`,
//! `sessionTitleGenerationEffort`), which the client writes, so every call carries the saved pick.
//!
//! - `op: "menu"`: `agent`, `model`, `effort`, the view the client keeps (`tab`, `query`,
//!   `legacyOpen`) and its starred models (`favorites`); answers `{ menu, custom }`.
//! - `op: "pick"`: the same, plus one of `key` (a row of the open tab, with `effort` when the
//!   keyboard or the Reasoning list moved one), `trait: { id, value }` (Reasoning or Context
//!   Window), `custom: true` (the Custom command row) or `off: true` (the Off row); answers
//!   `{ pick, menu, custom, off, label }`.
//! - `op: "label"`: `agent`, `model`, `effort`; answers how the pick reads on the row's button,
//!   with `warning` when the pick is a big model or a high effort.
//!
//! See CDXC:SessionTitles 2026-12-08 on `TitleModelPick` (title_generation/title_command.rs).
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/agents/title_picker.rs.

use ghostex_gx_chat_core::menus::picker::model_menu::MODEL_MENU_PROVIDERS;
use ghostex_gx_chat_core::menus::picker::model_picker::{
    model_picker_provider, ModelPickerProvider,
};
use ghostex_gx_chat_core::menus::picker::standalone::{
    standalone_model_menu, standalone_pick_row, standalone_pick_trait, StandalonePick,
};
use serde_json::{json, Map, Value};

use super::autopilot_supervisor_menu::{catalog, favorites, model_pick_label, view};
use super::title_generation::{is_title_generation_agent, QUICK_TASKS_OFF};
use super::*;

pub(crate) const TITLE_AGENT_MENU_ENDPOINT: &str = "/api/titleAgentMenu";

/// The model each agent's title job runs when no model is picked, as the picker shows it (the
/// job itself keeps its own default command, title_generation/title_command.rs).
fn default_pick(agent: &str) -> (&'static str, &'static str) {
    match agent {
        "claude" => ("haiku", "low"),
        "codex" => ("gpt-6-luna", "low"),
        "grok" => ("grok-4.5", "low"),
        "pi" => ("", "low"),
        _ => ("", ""),
    }
}

fn text(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// The saved pick the call carries, with the agent's title default when nothing is picked.
fn saved_pick(params: &Map<String, Value>) -> Option<StandalonePick> {
    let agent = text(params, "agent");
    if agent.is_empty() || agent == "custom" || agent == QUICK_TASKS_OFF {
        return None;
    }
    // A retired agent reads as the title default. Its model and effort belong to that agent.
    let (agent, model, effort) = if is_title_generation_agent(&agent) {
        (agent, text(params, "model"), text(params, "effort"))
    } else {
        (
            super::title_generation::normalize_title_generation_agent(None),
            String::new(),
            String::new(),
        )
    };
    let (default_model, default_effort) = default_pick(&agent);
    let (model, effort) = if model.is_empty() && effort.is_empty() {
        (default_model.to_string(), default_effort.to_string())
    } else {
        (model, effort)
    };
    Some(StandalonePick {
        agent,
        model,
        effort,
    })
}

/// The agents the picker offers: the picker's own that the title job can run, turned on and
/// installed here (the agent list every project stores).
fn providers(state: &AppState) -> Vec<ModelPickerProvider> {
    let enabled = open_gxserver_database(&state.paths).ok().and_then(|db| {
        DomainRepository::new(&db, state.metadata.server_id.as_str())
            .list_projects()
            .ok()
            .and_then(|projects| projects.into_iter().next())
            .map(|project| crate::agents::enabled_agent_icons(&project))
    });
    MODEL_MENU_PROVIDERS
        .into_iter()
        .filter(|provider| is_title_generation_agent(provider.as_str()))
        .filter(|provider| {
            enabled.as_ref().is_none_or(|icons| {
                icons
                    .iter()
                    .any(|icon| model_picker_provider(Some(icon.as_str())) == Some(*provider))
            })
        })
        .collect()
}

fn menu_for(
    state: &AppState,
    pick: Option<&StandalonePick>,
    params: &Map<String, Value>,
) -> Option<Value> {
    catalog().map(|catalog| {
        standalone_model_menu(
            &catalog,
            &providers(state),
            pick,
            &view(params),
            &favorites(params),
        )
    })
}

fn custom_label() -> Value {
    json!({ "agent": "custom", "agentName": "Custom command", "label": "Custom command" })
}

fn off_label() -> Value {
    json!({ "agent": QUICK_TASKS_OFF, "agentName": "Off", "label": "Off" })
}

/// The label for a saved or new pick: Off, Custom command, or the model with its warning.
fn label_for(agent: &str, pick: Option<&StandalonePick>) -> Value {
    match pick {
        Some(pick) => {
            let mut label = model_pick_label(pick);
            if let (Some(warning), Some(object)) = (heavy_pick_warning(pick), label.as_object_mut())
            {
                object.insert("warning".to_string(), json!(warning));
            }
            label
        }
        None if agent == QUICK_TASKS_OFF => off_label(),
        None => custom_label(),
    }
}

/// Model names that mark a big, slow or costly model (a flagship), matched as whole words of the
/// model's id or label.
const HEAVY_MODEL_WORDS: [&str; 6] = ["opus", "fable", "pro", "ultra", "sol", "astra"];
/// Efforts too high for a quick task.
const HEAVY_EFFORTS: [&str; 4] = ["high", "xhigh", "max", "ultra"];

/// The hint under the row when the pick is a big model or a high effort.
///
/// CDXC:SessionTitles 2026-12-09 DECISION:
/// User (Q974, "Warn when a heavy model or high effort is picked"): the Quick tasks model row says so when its pick is a flagship model or a high effort, since Catch me up can read about 10,000 tokens a click. The rule lives here so every client shows the same hint; the word list needs a look when a new model family ships.
pub(crate) fn heavy_pick_warning(pick: &StandalonePick) -> Option<&'static str> {
    let words = |text: &str| {
        text.to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| HEAVY_MODEL_WORDS.contains(&word))
    };
    let heavy_model = words(&pick.model);
    let heavy_effort = HEAVY_EFFORTS.contains(&pick.effort.to_ascii_lowercase().as_str());
    (heavy_model || heavy_effort).then_some(
        "Big models and high effort make quick tasks slower and costlier: Catch me up reads up to about 10,000 tokens a click. A small model at low effort is enough.",
    )
}

pub(crate) fn handle_title_agent_menu(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let op = text(params, "op");
    match op.as_str() {
        "menu" => {
            let pick = saved_pick(params);
            Ok(json!({
                "menu": menu_for(state, pick.as_ref(), params),
                "custom": text(params, "agent") == "custom",
                "off": text(params, "agent") == QUICK_TASKS_OFF,
            }))
        }
        "label" => Ok(label_for(
            &text(params, "agent"),
            saved_pick(params).as_ref(),
        )),
        "pick" => {
            let off = params.get("off").and_then(Value::as_bool) == Some(true);
            let next = if off || params.get("custom").and_then(Value::as_bool) == Some(true) {
                None
            } else if let Some(change) = params.get("trait").and_then(Value::as_object) {
                let current = saved_pick(params).ok_or_else(|| {
                    DomainStateError::bad_request(
                        "Pick a model before its reasoning or context window.",
                    )
                })?;
                Some(standalone_pick_trait(
                    &current,
                    change.get("id").and_then(Value::as_str).unwrap_or_default(),
                    change
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                ))
            } else {
                let key = params.get("key").and_then(Value::as_str).ok_or_else(|| {
                    DomainStateError::bad_request("key, trait or custom is required.")
                })?;
                let catalog = catalog().ok_or_else(|| {
                    DomainStateError::bad_request("Ghostex has no model lineup yet.")
                })?;
                Some(
                    standalone_pick_row(
                        &catalog,
                        &providers(state),
                        saved_pick(params).as_ref(),
                        &view(params),
                        &favorites(params),
                        key,
                        params.get("effort").and_then(Value::as_str),
                    )
                    .ok_or_else(|| {
                        DomainStateError::bad_request("That model isn't in the picker.")
                    })?,
                )
            };
            let pick = match &next {
                Some(pick) => json!({
                    "agent": pick.agent,
                    "model": pick.model,
                    "effort": pick.effort,
                }),
                None if off => json!({ "agent": QUICK_TASKS_OFF, "model": "", "effort": "" }),
                None => json!({ "agent": "custom", "model": "", "effort": "" }),
            };
            let agent = if off { QUICK_TASKS_OFF } else { "custom" };
            Ok(json!({
                "pick": pick,
                "menu": menu_for(state, next.as_ref(), params),
                "custom": next.is_none() && !off,
                "off": off,
                "label": label_for(agent, next.as_ref()),
            }))
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown op \"{other}\": use menu, pick or label."
        ))),
    }
}

pub(crate) async fn handle_title_agent_menu_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let result =
        read_domain_rpc_params(body).and_then(|params| handle_title_agent_menu(state, &params));
    match result {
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

#[cfg(test)]
mod heavy_pick_tests {
    use super::heavy_pick_warning;
    use ghostex_gx_chat_core::menus::picker::standalone::StandalonePick;

    fn pick(agent: &str, model: &str, effort: &str) -> StandalonePick {
        StandalonePick {
            agent: agent.to_string(),
            model: model.to_string(),
            effort: effort.to_string(),
        }
    }

    #[test]
    fn small_models_at_low_effort_get_no_warning() {
        for (agent, model, effort) in [
            ("claude", "haiku", "low"),
            ("claude", "sonnet", "medium"),
            ("codex", "gpt-6-luna", "low"),
            ("grok", "grok-4.5", "low"),
            ("pi", "", "low"),
            ("cursor", "cursor-grok-4.5-low", ""),
        ] {
            assert!(
                heavy_pick_warning(&pick(agent, model, effort)).is_none(),
                "{model}"
            );
        }
    }

    #[test]
    fn flagship_models_or_high_effort_warn() {
        for (agent, model, effort) in [
            ("claude", "opus[1m]", "low"),
            ("claude", "claude-fable-5-2", ""),
            ("codex", "gpt-6.2-sol", "low"),
            ("cursor", "gemini-3.1-pro", ""),
            ("claude", "haiku", "high"),
            ("codex", "gpt-6-luna", "xhigh"),
        ] {
            assert!(
                heavy_pick_warning(&pick(agent, model, effort)).is_some(),
                "{model} {effort}"
            );
        }
    }
}
