use super::{error, invalidate, snapshot, Client};
use crate::domain::DomainStateError;
use serde_json::{json, Map, Value};

/// Applies a model, variant and mode pick to one OpenCode conversation through OpenCode's service.
///
/// CDXC:AgentProviders 2026-12-05 DECISION:
/// User (Q584, "Stop writing it", GitHub #1189): a model picked in an OpenCode chat, Native or Terminal-based, never changes OpenCode's own config file again. It set the root `model` of `opencode.jsonc`, so OpenCode's default (and every new chat) followed whatever was picked last in any chat. A pick for new chats is remembered by Ghostex as OpenCode's last picked default, as for Claude and Codex (`agent_model_pins::record_default`), and Settings > Agents' Default model and Default effort win over it.
/// SEE-ALSO: server/src/session_chat_codex_picker.rs (both pick paths record the pins), server/src/agent_model_pins.rs (`resolve_launch_default`), server/src/agents/launch_plan.rs (`pin_remembered_agent_model`), server/src/server/route_http/sessions.rs (a Terminal-based chat's start model).
pub(crate) fn select(id: &str, params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let client = Client::discover()?;
    let model = params.get("model").and_then(Value::as_str).unwrap_or("");
    let effort = params.get("effort").and_then(Value::as_str).unwrap_or("");
    let options = crate::session_chat_model_selection::read_options("opencode", false, params)?;
    let scope = crate::session_chat_model_selection::read_scope("opencode", params)?;
    if !model.is_empty() {
        let (provider, name) = model
            .split_once('/')
            .filter(|(p, n)| !p.is_empty() && !n.is_empty())
            .ok_or_else(|| error("An OpenCode model must include its provider."))?;
        let mut reference = json!({"providerID":provider,"id":name});
        if !effort.is_empty() {
            reference["variant"] = json!(effort);
        }
        client
            .try_session(id, "/model", "POST", Some(json!({"model":reference})))
            .map_err(|failure| {
                if matches!(failure.status, Some(400 | 401 | 402 | 403 | 404)) {
                    crate::session_chat_codex_picker::unsupported_selection(failure.error.message)
                } else {
                    failure.error
                }
            })?;
    }
    if let Some(mode) = options.mode {
        client.session(id, "/agent", "POST", Some(json!({"agent":mode})))?;
    }
    invalidate(id);
    Ok(json!({"ok":true,"model":model,"effort":effort,"scope":scope}))
}

/// Renames the conversation through OpenCode's service (`PATCH /api/session/{id}`, what the TUI's own
/// `/rename` calls), instead of typing `/rename` into the terminal.
pub(crate) fn rename(id: &str, title: &str) -> Result<(), DomainStateError> {
    Client::discover()?.session(id, "", "PATCH", Some(json!({ "title": title })))?;
    invalidate(id);
    Ok(())
}

pub(crate) fn rewind(id: &str, message_id: &str) -> Result<Value, DomainStateError> {
    invalidate(id);
    let current = snapshot(id)?;
    if current.working {
        return Err(error("Stop the OpenCode turn before rewinding."));
    }
    if !current
        .messages
        .iter()
        .any(|m| m["id"] == message_id && m["type"] == "user")
    {
        return Err(error(
            "The selected OpenCode prompt is no longer in this conversation.",
        ));
    }
    let client = Client::discover()?;
    // Conversation rewind has the same contract as Claude's conversation-only rewind.
    client.session(
        id,
        "/revert/stage",
        "POST",
        Some(json!({"messageID":message_id,"files":false})),
    )?;
    client.session(id, "/revert/commit", "POST", None)?;
    invalidate(id);
    Ok(json!({"ok":true,"targetMessageId":message_id,"warning":null}))
}

pub(crate) fn model_catalog(client: &Client, info: &Value) -> Result<Value, DomainStateError> {
    let directory = info["location"]["directory"]
        .as_str()
        .ok_or_else(|| error("OpenCode session has no directory."))?;
    let encoded: String = url::form_urlencoded::byte_serialize(directory.as_bytes()).collect();
    let response = client.request("GET", &format!("/api/model?directory={encoded}"), None)?;
    let default = client
        .request(
            "GET",
            &format!("/api/model/default?directory={encoded}"),
            None,
        )
        .ok();
    let entry = lineup_entry(&response, default.as_ref(), || {
        client
            .request("GET", &format!("/api/provider?directory={encoded}"), None)
            .ok()
    })
    .ok_or_else(|| error("Invalid OpenCode model catalog."))?;
    Ok(
        json!({"schemaVersion":1,"updatedAt":"2026-09-25","effortLabels":{},"agents":{"opencode":entry}}),
    )
}

/// The catalog agent entry for an answer of OpenCode's `/api/model`: one row per model, keyed
/// `provider/model` as `select` sends it, with the variants it offers as its efforts. Shared by a
/// thread's own lineup and the one gxserver serves to every thread (`agent_model_lineups.rs`).
///
/// CDXC:AgentProviders 2026-11-07 WHY:
/// Issue #482: OpenCode Console (`opencode`) and OpenCode Go (`opencode-go`) list 17 models under the same name, so the picker showed identical rows and the pill could not say whether a thread bills per token or uses the Go subscription. A name more than one provider uses gets that provider's own display name (`/api/provider`, asked through `providers` only when such a clash exists, else the provider id): "DeepSeek V4.1 Flash · OpenCode Go". The row label carries it, so the picker rows, the pill and the search all read it on the desktop and the phone alike; a name only one provider uses stays bare.
///
/// CDXC:AgentProviders 2026-12-04 WHY:
/// GitHub #1165: a new OpenCode chat started on the first model OpenCode lists (its newest, one the user had never picked) and on the middle level of its variants, because no row said which model or level OpenCode itself would use. `default` (the `/api/model/default` answer, the model OpenCode runs when a session names none: its configured `model`, else its own pick) marks that row `default`, and a model whose configured settings name a `reasoningEffort` that is one of its variants gets it as `defaultEffort`. Both are fields the catalog already had, so every client that reads the lineup, older phones included, starts there; the first row and the middle level stay the fallback.
pub(crate) fn lineup_entry(
    response: &Value,
    default: Option<&Value>,
    providers: impl FnOnce() -> Option<Value>,
) -> Option<Value> {
    let models = response["data"].as_array()?;
    let default_model = default
        .map(|answer| &answer["data"])
        .and_then(|model| Some((model["providerID"].as_str()?, model["id"].as_str()?)));
    let named: Vec<(&str, &str, String, &Value)> = models
        .iter()
        .filter_map(|model| {
            let provider = model["providerID"].as_str()?;
            let name = model["id"].as_str()?;
            let label = model["name"]
                .as_str()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .unwrap_or(name);
            Some((provider, name, label.to_string(), model))
        })
        .collect();
    let mut providers_of_label: std::collections::HashMap<String, std::collections::HashSet<&str>> =
        std::collections::HashMap::new();
    for (provider, _, label, _) in &named {
        providers_of_label
            .entry(label.to_lowercase())
            .or_default()
            .insert(provider);
    }
    let shared = |label: &str| {
        providers_of_label
            .get(&label.to_lowercase())
            .is_some_and(|providers| providers.len() > 1)
    };
    let provider_names: std::collections::HashMap<String, String> =
        if named.iter().any(|(_, _, label, _)| shared(label)) {
            providers()
                .and_then(|answer| answer["data"].as_array().cloned())
                .into_iter()
                .flatten()
                .filter_map(|provider| {
                    let id = provider["id"].as_str()?;
                    let name = provider["name"].as_str().map(str::trim)?;
                    (!name.is_empty()).then(|| (id.to_string(), name.to_string()))
                })
                .collect()
        } else {
            Default::default()
        };
    let rows: Vec<Value> = named
        .iter()
        .map(|(provider, name, label, model)| {
            let variants: Vec<_> = model["variants"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["id"].as_str())
                .collect();
            let label = if shared(label) {
                let provider_name = provider_names
                    .get(*provider)
                    .map(String::as_str)
                    .unwrap_or(provider);
                format!("{label} \u{b7} {provider_name}")
            } else {
                label.clone()
            };
            let mut row = json!({"value":format!("{provider}/{name}"),"label":label,"efforts":variants,"contextWindow":model["limit"]["context"]});
            if default_model.is_some_and(|(id, model_id)| id == *provider && model_id == *name) {
                row["default"] = json!(true);
            }
            if let Some(effort) = configured_variant(model) {
                row["defaultEffort"] = json!(effort);
            }
            row
        })
        .collect();
    let efforts: std::collections::BTreeSet<&str> = rows
        .iter()
        .flat_map(|row| row["efforts"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    Some(json!({"name":"OpenCode","efforts":efforts,"models":rows}))
}

/// The variant a model of `/api/model` runs on by its configured settings: the variant named by its
/// `settings.reasoningEffort`, or the one whose own settings set that effort.
fn configured_variant(model: &Value) -> Option<&str> {
    let effort = model["settings"]["reasoningEffort"]
        .as_str()
        .map(str::trim)
        .filter(|effort| !effort.is_empty())?;
    let variants = model["variants"].as_array()?;
    variants
        .iter()
        .filter_map(|variant| variant["id"].as_str())
        .find(|id| *id == effort)
        .or_else(|| {
            variants
                .iter()
                .find(|variant| variant["settings"]["reasoningEffort"].as_str() == Some(effort))
                .and_then(|variant| variant["id"].as_str())
        })
}

/// A Terminal-based default of `agent_id` can take the place of an automatic coordinator catalog
/// pick.
pub(crate) fn terminal_launch_default(
    agent_id: &str,
    settings: &Map<String, Value>,
) -> Option<crate::agent_model_pins::ModelPin> {
    let native = crate::acp::agent_acp_setting(settings, "opencode")
        .unwrap_or_else(|| crate::acp::agent_acp_enabled_in_shared_settings("opencode"));
    if native {
        return None;
    }
    let key = crate::agent_model_pins::default_key(agent_id, "opencode");
    crate::agent_model_pins::resolve_launch_default(key, Some(settings))
}

/// Queues the startup model for a newly created chat before the caller submits its first prompt.
/// Use the create's connection so a board worker and its queue entry commit with the bead link.
pub(crate) fn queue_start_model(
    db: &rusqlite::Connection,
    project: &Value,
    session: &Value,
) -> bool {
    let (Some(project_id), Some(session_id), Some(line)) = (
        session["projectId"].as_str(),
        session["sessionId"].as_str(),
        start_model_line(project, session),
    ) else {
        return false;
    };
    crate::session_chat_queue::enqueue_session_chat_prompt(db, project_id, session_id, &line, true)
        .is_ok()
}

/// The `/model provider/model [variant]` line a new Terminal-based OpenCode chat started on its
/// default (Settings > Agents, else the last pick for new chats) gets ahead of its first message.
/// OpenCode's terminal app has no launch model option, so the line sets the model for that chat
/// only through OpenCode's service (`Client::send`), as a coordinator's thread's does. A Native
/// chat hands the model to its host instead, and a chat started on OpenCode's own default (no
/// model in its marker) gets nothing.
fn start_model_line(project: &Value, session: &Value) -> Option<String> {
    if crate::agents::session_agent_family_id(project, session).as_deref() != Some("opencode")
        || session
            .pointer(&format!(
                "/runtimeSettings/{}",
                crate::acp::SESSION_NON_CLI_ACTIVE_KEY
            ))
            .and_then(Value::as_bool)
            == Some(true)
    {
        return None;
    }
    let marker = session.pointer(&format!(
        "/runtimeSettings/{}",
        crate::agent_model_pins::SESSION_PIN_KEY
    ))?;
    if marker.get("origin").and_then(Value::as_str) != Some(crate::agent_model_pins::ORIGIN_DEFAULT)
    {
        return None;
    }
    let model = marker
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| {
            model
                .split_once('/')
                .is_some_and(|(p, n)| !p.is_empty() && !n.is_empty())
        })?;
    Some(
        match marker
            .get("effort")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|effort| !effort.is_empty() && !effort.contains(char::is_whitespace))
        {
            Some(effort) => format!("/model {model} {effort}"),
            None => format!("/model {model}"),
        },
    )
}
