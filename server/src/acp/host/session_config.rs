//! The agent's own settings for a chat: model, effort and mode.

use super::*;

pub(super) fn apply_session_metadata(state: &mut HostState, result: &Value) {
    use ghostex_gx_chat_core::menus::catalog::{
        is_placeholder_model_label, is_placeholder_model_value,
    };
    if let Some(sid) = result
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        state.native_session_id = Some(sid.to_string());
    }
    if let Some(models) = result.get("models") {
        if let Some(cur) = models
            .get("currentModelId")
            .or_else(|| models.get("currentModel"))
            .and_then(Value::as_str)
            .filter(|m| !is_placeholder_model_value(m))
        {
            state.current_model = Some(cur.to_string());
            if state.family == "antigravity" && state.current_effort.is_none() {
                if let Some((_, effort)) =
                    crate::agent_model_catalog::split_antigravity_model_id(cur)
                {
                    state.current_effort = Some(effort);
                }
            }
        }
        if let Some(avail) = models.get("availableModels").and_then(Value::as_array) {
            let filtered: Vec<Value> = avail
                .iter()
                .filter(|entry| {
                    let id = entry
                        .get("modelId")
                        .or_else(|| entry.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let name = entry
                        .get("name")
                        .or_else(|| entry.get("displayName"))
                        .and_then(Value::as_str)
                        .unwrap_or(id);
                    !is_placeholder_model_value(id) && !is_placeholder_model_label(name)
                })
                .cloned()
                .collect();
            state.available_models = Value::Array(filtered);
        }
    }
    if let Some(modes) = result.get("modes") {
        if let Some(cur) = modes
            .get("currentModeId")
            .or_else(|| modes.get("currentMode"))
            .and_then(Value::as_str)
        {
            state.current_mode = Some(cur.to_string());
        }
        if let Some(avail) = modes.get("availableModes") {
            state.available_modes = avail.clone();
        }
    }
    if let Some(configs) = result.get("configOptions") {
        apply_config_options(state, configs, false);
    }
}

pub(super) fn apply_config_options(state: &mut HostState, configs: &Value, overwrite_model: bool) {
    state.config_options = configs.clone();
    if super::family_options::uses_config_option_catalog(&state.family) {
        let parsed = super::family_options::config_state(&state.family, configs);
        if let Some(model) = parsed.current_model {
            if overwrite_model || state.current_model.is_none() {
                state.current_model = Some(model);
            }
        }
        if !parsed.available_models.is_empty() {
            state.available_models = if state.family == "fx" {
                Value::Array(super::family_options::fx_merge_models(
                    &state.available_models,
                    parsed.available_models,
                ))
            } else {
                Value::Array(parsed.available_models)
            };
        }
        if let Some(effort) = parsed.current_effort {
            state.current_effort = Some(effort);
        } else if parsed.has_effort {
            state.current_effort = None;
        }
        return;
    }
    if state.family == "omp" {
        let parsed = super::omp_elicitation::parse_config_options(configs);
        if let Some(model) = parsed.current_model {
            state.current_model = Some(model);
        }
        if !parsed.available_models.is_empty() {
            state.available_models = Value::Array(parsed.available_models);
        }
        if let Some(effort) = parsed.current_effort {
            state.current_effort = Some(effort);
        } else if super::omp_elicitation::find_effort_config_id(configs).is_some() {
            state.current_effort = None;
        }
        if let Some(mode) = parsed.current_mode {
            state.current_mode = Some(mode);
        }
        if !parsed.available_modes.is_empty()
            && state.available_modes.as_array().is_none_or(Vec::is_empty)
        {
            state.available_modes = Value::Array(parsed.available_modes);
        }
        return;
    }
    let (effort, model) = super::hermes::extract_config_option_state(configs);
    if let Some(eff) = effort {
        state.current_effort = Some(eff);
    } else if find_effort_config_option_id(configs).is_some() {
        state.current_effort = None;
    }
    if let Some(m) = model {
        if overwrite_model || state.current_model.is_none() {
            state.current_model = Some(m);
        }
    }
}

/// Puts fx on `target` (`<backend>:<model>`): the backend first, then the model
/// (`family_options::fx_model_writes`). Returns the last write's result.
pub(super) fn fx_set_model(
    transport: &AcpTransport,
    sid: &str,
    configs: &Value,
    target: &str,
) -> Result<Value, String> {
    let mut last = Value::Null;
    for (config_id, value) in super::family_options::fx_model_writes(configs, target) {
        last = transport.call(
            "session/set_config_option",
            json!({ "sessionId": sid, "configId": config_id, "value": value }),
            ACP_RPC_TIMEOUT,
        )?;
    }
    Ok(last)
}

pub(super) fn find_effort_config_option_id(config_options: &Value) -> Option<String> {
    config_options.as_array().and_then(|arr| {
        arr.iter().find_map(|item| {
            let cid = item.get("id").and_then(Value::as_str)?;
            let cat = item.get("category").and_then(Value::as_str).unwrap_or("");
            (cat.contains("thought")
                || cat.contains("effort")
                || cid.contains("effort")
                || cid.contains("thinking"))
            .then(|| cid.to_string())
        })
    })
}

/// Resolves `(model, effort)` to the exact ACP `modelId` that `session/set_model` expects.
/// For Antigravity, `agy acp` exposes flattened `<base>-<effort>` ids (e.g. `gemini-4-neon-high`),
/// whereas Ghostex's model picker keys rows by `<base>` (`gemini-4-neon`) + `effort` (`high`).
pub(super) fn resolve_acp_target_model_id(
    family: &str,
    available_models: &Value,
    current_model: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Option<(String, Option<String>)> {
    use ghostex_gx_chat_core::menus::catalog::{family_and_version, is_placeholder_model_value};
    let avail = available_models.as_array();
    let has_id = |candidate: &str| {
        avail.is_some_and(|list| {
            list.iter().any(|entry| {
                entry
                    .get("modelId")
                    .or_else(|| entry.get("id"))
                    .and_then(Value::as_str)
                    == Some(candidate)
            })
        })
    };
    let model = model
        .map(str::trim)
        .filter(|m| !is_placeholder_model_value(m));
    let effort = effort
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|e| e.to_ascii_lowercase());

    if let Some(model) = model {
        if family == "hermes" {
            let resolved = super::hermes::resolve_hermes_target_model_id(
                available_models,
                current_model,
                model,
            );
            return Some((resolved, effort));
        }
        if family == "antigravity" {
            if has_id(model) {
                let parsed_effort = crate::agent_model_catalog::split_antigravity_model_id(model)
                    .map(|(_, e)| e)
                    .or(effort);
                return Some((model.to_string(), parsed_effort));
            }
            if let Some(ref eff) = effort {
                let combined = format!("{model}-{eff}");
                if has_id(&combined) {
                    return Some((combined, Some(eff.clone())));
                }
            }
            for fallback_eff in ["high", "medium", "low", "xhigh"] {
                let combined = format!("{model}-{fallback_eff}");
                if has_id(&combined) {
                    return Some((combined, Some(fallback_eff.to_string())));
                }
            }
        }
        return Some((model.to_string(), effort));
    }

    // No explicit model: pick the newest Neon for Antigravity, else the first concrete model.
    if family == "antigravity" {
        if let Some(list) = avail {
            let newest_neon = list
                .iter()
                .filter_map(|entry| {
                    let id = entry
                        .get("modelId")
                        .or_else(|| entry.get("id"))
                        .and_then(Value::as_str)?;
                    let name = entry.get("name").and_then(Value::as_str).unwrap_or(id);
                    let (fam, ver) = family_and_version(name).or_else(|| family_and_version(id))?;
                    let words: Vec<&str> = fam.split_whitespace().collect();
                    (words.contains(&"neon") && words.contains(&"gemini")).then_some((id, ver))
                })
                .max_by(|a, b| a.1.cmp(&b.1))
                .map(|(id, _)| id.to_string());
            if let Some(id) = newest_neon {
                let parsed_effort = crate::agent_model_catalog::split_antigravity_model_id(&id)
                    .map(|(_, e)| e)
                    .or(effort);
                return Some((id, parsed_effort));
            }
        }
    }
    avail
        .and_then(|list| list.first())
        .and_then(|entry| {
            entry
                .get("modelId")
                .or_else(|| entry.get("id"))
                .and_then(Value::as_str)
        })
        .filter(|id| !is_placeholder_model_value(id))
        .map(|id| (id.to_string(), effort))
}
