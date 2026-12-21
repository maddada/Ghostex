//! Kiro, fx and saved local ACP commands on the generic ACP host (`host.rs`): how each one's
//! approval level, model, effort and agent map onto its ACP session config options.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User (agent GUI picks, items 8 and 9): Kiro CLI runs Native as `kiro-cli acp --agent-engine=v3 --auth-method=cli` with "model, effort, agent and autopilot as ACP config options; Kiro's mode option for its agents", and fx runs Native as `fx acp` (fx 0.0.13+) with "backends shown as model groups; Ask can stall since fx doesn't forward sub-agent prompts, so steer to Auto". So: Kiro's `autopilot` is on only at Full access (Ghostex answers every other level's prompts itself, with Allow once only, because Kiro's Always allow saves a workspace-wide rule), Kiro's `mode` select stays its agent picker, never an approval mode, and Keep default reads Kiro's own autopilot. fx's `mode` is `ask`, `auto` (`code` on 0.0.13) or `full-access` (0.0.14+), always written once a session opens because fx enforces its saved default until a client writes the mode; Keep default starts fx in Auto, and in Auto every prompt fx forwards (only what it refused itself) goes to the user. fx models are `<backend>:<model>`, one picker group per backend.
//! SEE-ALSO: server/src/acp/host.rs (the calls), server/src/acp/spec.rs (KIRO_SPEC, FX_SPEC), packages/gx-chat-core/src/menus/option_catalog.rs (the picker for these families).

use serde_json::{json, Map, Value};

use super::AcpApprovalLevel;

const KIRO_AUTOPILOT_CONFIG_ID: &str = "autopilot";
const MODE_CONFIG_ID: &str = "mode";
const FX_PROVIDER_CONFIG_ID: &str = "provider";
const FX_FULL_ACCESS_MODE_ID: &str = "full-access";
/// Kiro's agent that carries Ghostex's Terminal-mode hooks (`agent_hooks/resolution.rs`); a
/// Native session reports through its host, so it never runs that agent.
const KIRO_GHOSTEX_HOOKS_AGENT: &str = "ghostex";

/// Families whose models, effort and (for Kiro) agents come from ACP `configOptions`.
pub(crate) fn uses_config_option_catalog(family: &str) -> bool {
    matches!(family, "kiro" | "fx") || super::local_command::is_local_family(family)
}

/// Extra `_meta` for `session/new`, `session/load` and `session/resume`.
pub(crate) fn session_meta(family: &str) -> Option<Value> {
    // fx loads the user's `~/.fx/mcp.json` servers only when the client asks for them.
    (family == "fx").then(|| json!({ "fx": { "profileMcpServers": true } }))
}

/// The level a Keep default session starts at, when the family decides it itself.
pub(crate) fn keep_default_level(family: &str, config_options: &Value) -> Option<AcpApprovalLevel> {
    match family {
        "fx" => Some(AcpApprovalLevel::Auto),
        "kiro" => Some(
            match select_current(config_options, KIRO_AUTOPILOT_CONFIG_ID).as_deref() {
                Some("on") | Some("true") => AcpApprovalLevel::FullAccess,
                _ => AcpApprovalLevel::Ask,
            },
        ),
        _ => None,
    }
}

/// True when every permission request the agent forwards goes to the user at `level`, without
/// Ghostex's own auto-approval (fx's Auto forwards only what fx refused itself).
pub(crate) fn always_ask_user(family: &str, level: AcpApprovalLevel) -> bool {
    family == "fx" && level == AcpApprovalLevel::Auto
}

/// How a family takes an approval level, when not through the generic `session/set_mode` sync.
pub(crate) struct LevelSync {
    /// `(configId, value)` to write with `session/set_config_option`, or `None` to write nothing.
    pub write: Option<(String, String)>,
    /// Whether the agent itself now runs its automatic mode.
    pub native_auto: bool,
    /// The agent mode id this leaves the session in (fx), for the snapshot.
    pub mode_id: Option<String>,
}

/// `Some(Err)` when the family can't be put on `level` (fx offers no mode for it), so the host
/// reports it instead of showing a level the agent does not run.
///
/// CDXC:AgentProviders 2026-11-30 WHY: The first version wrote nothing and reported success when fx offered no mode for the level, so a chat could show Ask while fx kept running its saved default (security review of PR #891, finding 6). Kiro without an `autopilot` option has no automatic mode to leave, so it stays Ok.
pub(crate) fn level_sync(
    family: &str,
    level: AcpApprovalLevel,
    config_options: &Value,
    available_modes: &Value,
) -> Option<Result<LevelSync, String>> {
    match family {
        "kiro" => {
            let has_autopilot = select_values(config_options, KIRO_AUTOPILOT_CONFIG_ID).is_some();
            let on = level == AcpApprovalLevel::FullAccess;
            Some(Ok(LevelSync {
                write: has_autopilot.then(|| {
                    (
                        KIRO_AUTOPILOT_CONFIG_ID.to_string(),
                        if on { "on" } else { "off" }.to_string(),
                    )
                }),
                native_auto: false,
                mode_id: None,
            }))
        }
        "fx" => {
            let mut advertised: Vec<String> =
                select_values(config_options, MODE_CONFIG_ID).unwrap_or_default();
            if advertised.is_empty() {
                advertised = available_modes
                    .as_array()
                    .map(|modes| {
                        modes
                            .iter()
                            .filter_map(|m| {
                                m.get("id")
                                    .or_else(|| m.get("modeId"))
                                    .and_then(Value::as_str)
                                    .map(str::to_string)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            let has = |id: &str| advertised.iter().any(|m| m == id);
            let auto_id = ["auto", "code"].into_iter().find(|id| has(id));
            let target = match level {
                AcpApprovalLevel::FullAccess if has(FX_FULL_ACCESS_MODE_ID) => {
                    Some(FX_FULL_ACCESS_MODE_ID)
                }
                AcpApprovalLevel::FullAccess | AcpApprovalLevel::Auto => auto_id,
                AcpApprovalLevel::Ask | AcpApprovalLevel::AutoEdits => has("ask").then_some("ask"),
            };
            let Some(target) = target else {
                return Some(Err(format!(
                    "fx doesn't offer a mode for {}, so it stays as it was. Pick Auto or Full permissions.",
                    level.label()
                )));
            };
            Some(Ok(LevelSync {
                write: Some((MODE_CONFIG_ID.to_string(), target.to_string())),
                native_auto: target != "ask",
                mode_id: Some(target.to_string()),
            }))
        }
        // Full permissions runs agy's own Auto (acp/antigravity_review.rs); the other levels take
        // the generic `session/set_mode` sync, which also brings agy back out of Auto.
        "antigravity" if super::antigravity_review::runs_native_auto_at(family, level) => {
            let has_auto = select_values(config_options, MODE_CONFIG_ID)
                .is_some_and(|values| values.iter().any(|v| v == "auto"));
            if !has_auto {
                return Some(Err(
                    "Antigravity doesn't offer its Auto mode, so Full permissions can't start. Update Antigravity, or pick another level.".to_string(),
                ));
            }
            Some(Ok(LevelSync {
                write: Some((MODE_CONFIG_ID.to_string(), "auto".to_string())),
                native_auto: false,
                mode_id: Some("auto".to_string()),
            }))
        }
        _ => None,
    }
}

/// The Kiro agent a launch asks for: `--agent <name>` in the owner's saved Kiro command, except
/// Ghostex's own hooks agent.
pub(crate) fn kiro_agent_from_command(command: Option<&str>) -> Option<String> {
    let tokens = super::spec::tokenize_cli_command(command?);
    let (_, base) = super::spec::split_leading_env_assignments(tokens);
    let mut i = 1;
    while i < base.len() {
        let tok = base[i].as_str();
        let value = if let Some(v) = tok.strip_prefix("--agent=") {
            Some(v.to_string())
        } else if tok == "--agent" {
            i += 1;
            base.get(i).cloned()
        } else {
            None
        };
        if let Some(value) = value.map(|v| v.trim().to_string()) {
            if is_valid_kiro_agent_name(&value) && value != KIRO_GHOSTEX_HOOKS_AGENT {
                return Some(value);
            }
        }
        i += 1;
    }
    None
}

/// The Kiro agent for a launch or resume: the owner's saved Kiro command first, then the
/// `--kiro-agent` the session's previous `ghostex acp-host` line carried.
pub(crate) fn kiro_agent_for_launch(
    owner_command: Option<&str>,
    stored_host_command: Option<&str>,
) -> Option<String> {
    kiro_agent_from_command(owner_command).or_else(|| {
        let tokens = super::spec::tokenize_cli_command(stored_host_command?);
        tokens
            .iter()
            .position(|t| t == "--kiro-agent")
            .and_then(|i| tokens.get(i + 1))
            .filter(|a| is_valid_kiro_agent_name(a))
            .cloned()
    })
}

pub(crate) fn is_valid_kiro_agent_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The `session/set_config_option` that puts Kiro on `agent`, when Kiro offers that agent and is
/// not on it already.
pub(crate) fn kiro_agent_write(config_options: &Value, agent: &str) -> Option<(String, String)> {
    let offered = select_values(config_options, MODE_CONFIG_ID)?;
    (offered.iter().any(|a| a == agent)
        && select_current(config_options, MODE_CONFIG_ID).as_deref() != Some(agent))
    .then(|| (MODE_CONFIG_ID.to_string(), agent.to_string()))
}

/// What a family's `configOptions` say about its model and effort.
#[derive(Default)]
pub(crate) struct ConfigState {
    pub current_model: Option<String>,
    pub available_models: Vec<Value>,
    pub current_effort: Option<String>,
    /// Whether the options carry an effort select at all (no current value then clears it).
    pub has_effort: bool,
}

pub(crate) fn config_state(family: &str, config_options: &Value) -> ConfigState {
    let parsed = super::omp_elicitation::parse_config_options(config_options);
    let has_effort = super::omp_elicitation::find_effort_config_id(config_options).is_some();
    if family != "fx" {
        return ConfigState {
            current_model: parsed.current_model,
            available_models: parsed.available_models,
            current_effort: parsed.current_effort,
            has_effort,
        };
    }
    // fx: the model select lists the current backend's models; their ids gain `<backend>:`.
    let backend = select_current(config_options, FX_PROVIDER_CONFIG_ID);
    let prefix = |model: &str| match backend.as_deref() {
        Some(b) => format!("{b}:{model}"),
        None => model.to_string(),
    };
    let available_models = parsed
        .available_models
        .into_iter()
        .filter_map(|mut entry| {
            let full = prefix(entry.get("modelId")?.as_str()?);
            entry["modelId"] = json!(full);
            entry["id"] = json!(full);
            entry["group"] = json!(backend);
            Some(entry)
        })
        .collect();
    ConfigState {
        current_model: parsed.current_model.map(|m| prefix(&m)),
        available_models,
        current_effort: parsed.current_effort,
        has_effort,
    }
}

/// fx's backends: `(id, label)` from its `provider` select.
pub(crate) fn fx_backends(config_options: &Value) -> Vec<(String, String)> {
    select_entries(config_options, FX_PROVIDER_CONFIG_ID)
}

/// fx's current backend.
pub(crate) fn fx_current_backend(config_options: &Value) -> Option<String> {
    select_current(config_options, FX_PROVIDER_CONFIG_ID)
}

/// The writes that put fx on `target` (`<backend>:<model>`, or a bare model on the current
/// backend), in order: the backend first, because fx's model list changes with it.
pub(crate) fn fx_model_writes(config_options: &Value, target: &str) -> Vec<(String, String)> {
    let backends: Vec<String> = fx_backends(config_options)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let current_backend = fx_current_backend(config_options);
    let (backend, model) = match target.split_once(':') {
        Some((b, m)) if backends.iter().any(|known| known == b) => (Some(b), m),
        _ => (None, target),
    };
    let mut writes = Vec::new();
    if let Some(b) = backend.filter(|b| current_backend.as_deref() != Some(*b)) {
        writes.push((FX_PROVIDER_CONFIG_ID.to_string(), b.to_string()));
    }
    writes.push(("model".to_string(), model.to_string()));
    writes
}

/// Whether `family` runs only in Chat View: fx and a saved local ACP command have no terminal
/// form Ghostex reads, so they start Native whatever the session mode setting says and never
/// switch in place to a CLI.
pub(crate) fn native_only(family: &str) -> bool {
    family == "fx" || super::local_command::is_local_family(family)
}

/// Whether `agent` is one whose chat reads the generic ACP mirror (Kiro, fx, `acp`, `acp-<id>`).
/// Their CLIs have no status line Ghostex reads, so their model, effort and catalog come only from
/// a Native session's channel, which option detection must still reach.
pub(crate) fn is_acp_option_agent(agent: Option<&str>) -> bool {
    agent.map(str::trim).is_some_and(|agent| {
        ghostex_gx_protocol::session_chat_agents::session_chat_transcript_family(agent)
            == Some("acp")
    })
}

/// Whether a Native session of `family` can switch in place to its interactive CLI.
pub(crate) fn supports_terminal_switch(family: &str) -> bool {
    !native_only(family)
}

/// Every fx backend's models, read when a session opens: fx lists only the current backend's
/// models, so the host puts the session on each other backend in turn, reads its list, and puts
/// it back on the backend and model it started with. A backend fx refuses (signed out) is left
/// out. `call` sends one `session/set_config_option` and returns its result.
pub(crate) fn fx_probe_backends(
    config_options: &Value,
    call: &dyn Fn(&str, &str) -> Result<Value, String>,
) -> (Vec<Value>, Option<Value>) {
    let mut models = config_state("fx", config_options).available_models;
    let Some(start_backend) = fx_current_backend(config_options) else {
        return (models, None);
    };
    let start_model = super::omp_elicitation::parse_config_options(config_options).current_model;
    let mut switched = false;
    for (backend, _) in fx_backends(config_options) {
        if backend == start_backend {
            continue;
        }
        let Ok(result) = call(FX_PROVIDER_CONFIG_ID, &backend) else {
            continue;
        };
        switched = true;
        if let Some(options) = result.get("configOptions") {
            if fx_current_backend(options).as_deref() == Some(backend.as_str()) {
                models.extend(config_state("fx", options).available_models);
            }
        }
    }
    if !switched {
        return (models, None);
    }
    let mut last = call(FX_PROVIDER_CONFIG_ID, &start_backend)
        .ok()
        .and_then(|r| r.get("configOptions").cloned());
    if let Some(model) = start_model {
        if let Some(options) = call("model", &model)
            .ok()
            .and_then(|r| r.get("configOptions").cloned())
        {
            last = Some(options);
        }
    }
    (models, last)
}

/// fx's model list after a config update: the update's backend's models replace that backend's
/// group, and the other backends' groups read at start are kept.
pub(crate) fn fx_merge_models(existing: &Value, fresh: Vec<Value>) -> Vec<Value> {
    let fresh_groups: Vec<String> = fresh
        .iter()
        .filter_map(|m| m.get("group").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut merged: Vec<Value> = existing
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|m| {
                    m.get("group")
                        .and_then(Value::as_str)
                        .is_some_and(|g| !fresh_groups.iter().any(|f| f == g))
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    merged.extend(fresh);
    merged
}

/// The model catalog a Native session of these families publishes (`modelCatalog` in its
/// snapshot), keyed by its family: the agent's live models (fx's grouped by backend) and its
/// effort choices.
pub(crate) fn model_catalog_json(
    family: &str,
    display_name: &str,
    available_models: &Value,
    config_options: &Value,
    current_model: Option<&str>,
) -> Option<Value> {
    let models_in = available_models.as_array().filter(|m| !m.is_empty())?;
    let mut groups: Vec<Value> = Vec::new();
    if family == "fx" {
        for (id, label) in fx_backends(config_options) {
            if models_in
                .iter()
                .any(|m| m.get("group").and_then(Value::as_str) == Some(id.as_str()))
            {
                groups.push(json!({ "id": id, "label": label }));
            }
        }
    }
    let mut efforts: Vec<String> = Vec::new();
    let mut effort_labels = Map::new();
    if let Some(cfg_id) = super::omp_elicitation::find_effort_config_id(config_options) {
        for (value, label) in select_entries(config_options, &cfg_id) {
            if ghostex_gx_chat_core::menus::catalog::is_placeholder_effort_value(&value) {
                continue;
            }
            let lower = value.to_ascii_lowercase();
            if !efforts.contains(&lower) {
                effort_labels.insert(lower.clone(), json!(label));
                efforts.push(lower);
            }
        }
    }
    let models: Vec<Value> = models_in
        .iter()
        .filter_map(|entry| {
            let value = entry
                .get("modelId")
                .or_else(|| entry.get("id"))
                .and_then(Value::as_str)?;
            let label = entry.get("name").and_then(Value::as_str).unwrap_or(value);
            let mut row = json!({
                "value": value,
                "label": label,
                "efforts": efforts,
            });
            if let Some(description) = super::omp_elicitation::model_description(entry)
                .filter(|text| *text != label.trim())
            {
                row["description"] = json!(description);
            }
            if let Some(group) = entry
                .get("group")
                .and_then(Value::as_str)
                .filter(|g| groups.iter().any(|known| known["id"] == *g))
            {
                row["group"] = json!(group);
            }
            if current_model == Some(value) {
                row["default"] = json!(true);
            }
            Some(row)
        })
        .collect();
    let mut agent = json!({
        "name": display_name,
        "efforts": efforts,
        "models": models,
    });
    if !groups.is_empty() {
        agent["groups"] = Value::Array(groups);
    }
    // Kiro's own agents, for the picker's Agent button (`agentChoices` in gx-chat-core).
    if family == "kiro" {
        let choices: Vec<Value> = select_entries(config_options, MODE_CONFIG_ID)
            .into_iter()
            .map(|(value, label)| json!({ "value": value, "label": label }))
            .collect();
        if !choices.is_empty() {
            agent["agentChoices"] = Value::Array(choices);
            agent["currentAgent"] = json!(select_current(config_options, MODE_CONFIG_ID));
        }
    }
    let mut agents = Map::new();
    agents.insert(family.to_string(), agent);
    Some(json!({
        "schemaVersion": 1,
        "updatedAt": "2026-11-29",
        "effortLabels": Value::Object(effort_labels),
        "agents": Value::Object(agents),
    }))
}

fn find_select<'a>(config_options: &'a Value, id: &str) -> Option<&'a Value> {
    config_options
        .as_array()?
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(id))
}

pub(crate) fn select_current(config_options: &Value, id: &str) -> Option<String> {
    let item = find_select(config_options, id)?;
    match item.get("currentValue") {
        Some(Value::String(s)) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Some(Value::Bool(b)) => Some(if *b { "on" } else { "off" }.to_string()),
        _ => None,
    }
}

/// `(value, label)` of a select config option, flattening grouped options.
fn select_entries(config_options: &Value, id: &str) -> Vec<(String, String)> {
    let Some(options) = find_select(config_options, id).and_then(|item| item.get("options")) else {
        return Vec::new();
    };
    super::omp_elicitation::config_option_entries(options)
        .map(|(value, label, _)| (value.to_owned(), label.to_owned()))
        .collect()
}

fn select_values(config_options: &Value, id: &str) -> Option<Vec<String>> {
    find_select(config_options, id)?;
    Some(
        select_entries(config_options, id)
            .into_iter()
            .map(|(value, _)| value)
            .collect(),
    )
}

/// CDXC:Drafts 2026-12-21 WHY: A moved pick may come from a different project's catalog.
/// Check the exact id before writing, then read the model's own effort list from the reply.
/// Some agents only advertise effort after the switch (OpenCode's Hy4 flash), and the
/// generic host echoes an effort even when there is no control to write it to.
pub(crate) async fn apply_local_pick(
    project: &str,
    session: &str,
    family: &str,
    model: &str,
    effort: &str,
) -> Result<(), crate::domain::DomainStateError> {
    use crate::session_chat_codex_picker::unsupported_selection;
    let state = super::channel::request(
        project,
        session,
        "state",
        json!({}),
        std::time::Duration::from_secs(3),
    )
    .await
    .map_err(|_| crate::domain::DomainStateError {
        code: "dependencyUnavailable",
        message: "Waiting for the agent's model list.".into(),
    })?;
    if state["family"] != family {
        return Err(crate::domain::DomainStateError {
            code: "dependencyUnavailable",
            message: "Waiting for the selected agent to start.".into(),
        });
    }
    let state = if state["model"] == model {
        state
    } else {
        if !state["availableModels"].as_array().is_some_and(|models| {
            models.iter().any(|entry| {
                entry
                    .get("modelId")
                    .or_else(|| entry.get("id"))
                    .and_then(Value::as_str)
                    == Some(model)
            })
        }) {
            return Err(unsupported_selection(format!(
                "This agent doesn't offer {model} here. Check the current model or choose another one."
            )));
        }
        super::channel::set_model(project, session, family, model, "").await?
    };
    let configs = &state["configOptions"];
    if super::omp_elicitation::find_model_config_id(configs)
        .and_then(|id| select_current(configs, &id))
        .is_some_and(|actual| actual != model)
        || state["model"] != model
    {
        return Err(unsupported_selection(format!(
            "The agent didn't confirm {model}. Check the current model before sending."
        )));
    }
    if effort.is_empty() {
        return Ok(());
    }
    let unavailable = || {
        unsupported_selection(format!(
            "{model} doesn't offer {effort} effort here. Check the current effort or choose another level."
        ))
    };
    let id = super::omp_elicitation::find_effort_config_id(configs).ok_or_else(unavailable)?;
    let value = select_values(configs, &id)
        .and_then(|levels| {
            levels
                .into_iter()
                .find(|level| level.eq_ignore_ascii_case(effort))
        })
        .ok_or_else(unavailable)?;
    if select_current(configs, &id).as_deref() != Some(value.as_str()) {
        let reply = super::channel::set_model(project, session, family, model, &value).await?;
        if select_current(&reply["configOptions"], &id).as_deref() != Some(value.as_str()) {
            return Err(unsupported_selection(format!(
                "The agent didn't confirm {effort} effort for {model}. Check its current effort."
            )));
        }
    }
    Ok(())
}
