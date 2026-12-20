//! What a launch with no agent named starts on, added to `/api/readSidebarHud` replies.

use serde_json::Value;

/// Marks each launcher row whose CLI is missing on this computer (`cliMissing: true`) and adds
/// `defaultAgentId`: the user's default agent (Settings > Agents > Default agent, else `defaultPromptAgentId`) when it is offered and
/// installed, else the first offered agent that is installed. Left out when none is.
///
/// CDXC:AgentLauncher 2026-12-06 WHY: with no remembered pick, the new-chat launcher started the
/// first agent in its list, which was Codex: 57 new installs in 14 days (a tenth of the new ones)
/// had their first chat refused because Codex was not installed. Clients now start on
/// `defaultAgentId`, then the first row without `cliMissing`. Both fields are optional, so older
/// clients and phones read the reply as before. The check is the cached one the Chief of Staff
/// and the model picker already poll (`launcher_row_cli_missing`). A row the check can't judge (a
/// custom command) is never marked.
/// SEE-ALSO: `packages/gx-core/src/sidebar_menu/host.rs` (`primary_agent_at`),
/// `apps/desktop/src/app/new_agent_session.rs` (`last_used_agent_for_group`).
pub(crate) fn add_sidebar_hud_launch_defaults(
    hud: &mut Value,
    paths: &crate::paths::GxserverPaths,
    db: &rusqlite::Connection,
) {
    let home_dir = paths.agent_config_home_dir();
    let merged_settings = merged_launch_settings(paths, db);
    let mut installed: Vec<String> = Vec::new();
    if let Some(rows) = hud.get_mut("agents").and_then(Value::as_array_mut) {
        for row in rows.iter_mut() {
            let missing = crate::agents::launcher_row_cli_missing(row, home_dir);
            if missing {
                if let Some(row) = row.as_object_mut() {
                    row.insert("cliMissing".to_string(), Value::Bool(true));
                }
            } else if let Some(agent_id) = row.get("agentId").and_then(Value::as_str) {
                installed.push(agent_id.to_string());
            }
            annotate_row_launch_defaults(row, &merged_settings);
        }
    }
    let configured = configured_default_agent_ids(paths, db);
    let default_agent_id = configured
        .into_iter()
        .find(|id| installed.iter().any(|agent_id| agent_id == id))
        .or_else(|| installed.into_iter().next());
    if let (Some(default_agent_id), Some(hud)) = (default_agent_id, hud.as_object_mut()) {
        hud.insert(
            "defaultAgentId".to_string(),
            Value::String(default_agent_id),
        );
    }
}

/// Combines server-persisted agent settings with shared settings (shared file wins on keys it
/// specifies, matching `explicit_settings_default_model` and `agent_acp_enabled`).
fn merged_launch_settings(
    paths: &crate::paths::GxserverPaths,
    db: &rusqlite::Connection,
) -> serde_json::Map<String, Value> {
    let mut merged = crate::agents::read_agent_settings(db).unwrap_or_default();
    if let Some(file_obj) = crate::shared_settings_file::read_shared_settings(paths)
        .as_ref()
        .and_then(Value::as_object)
    {
        for (key, value) in file_obj {
            merged.insert(key.clone(), value.clone());
        }
    }
    merged
}

/// Adds strictly additive optional launch metadata (`defaultModel`, `defaultModelLabel`,
/// `defaultEffort`, `defaultEffortLabel`, `nonCliMode`) to each HUD agent row so desktop, web
/// and mobile can show the exact model and an interactive model picker at T=0ms on New Session.
/// Older clients and `v11.2.1+` phones ignore unknown fields on agent rows.
fn annotate_row_launch_defaults(row: &mut Value, settings: &serde_json::Map<String, Value>) {
    let Some(obj) = row.as_object_mut() else {
        return;
    };
    let agent_id = obj
        .get("agentId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let Some(agent_id) = agent_id else {
        return;
    };
    let icon = obj
        .get("icon")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let command = obj
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let family = icon.as_deref().unwrap_or(agent_id.as_str());
    if let Some(native_family) = crate::acp::canonical_native_family(family)
        .or_else(|| crate::acp::canonical_native_family(&agent_id))
    {
        if crate::acp::agent_acp_enabled(settings, native_family) {
            obj.insert("nonCliMode".to_string(), Value::Bool(true));
        }
    }
    if let Some(pin) = crate::agent_model_pins::preview_launch_default(
        &agent_id,
        family,
        command.as_deref(),
        Some(settings),
    ) {
        obj.insert("defaultModel".to_string(), Value::String(pin.model));
        if let Some(label) = pin.model_label {
            obj.insert("defaultModelLabel".to_string(), Value::String(label));
        }
        if let Some(effort) = pin.effort {
            obj.insert("defaultEffort".to_string(), Value::String(effort));
        }
        if let Some(effort_label) = pin.effort_label {
            obj.insert(
                "defaultEffortLabel".to_string(),
                Value::String(effort_label),
            );
        }
    }
}

/// Settings > Agents > Default agent, then `defaultPromptAgentId` from the settings file (which onboarding and Settings > Agents write),
/// then gxserver's own copy, then the built-in default: the order `chief::model::default_agent`
/// reads them in.
fn configured_default_agent_ids(
    paths: &crate::paths::GxserverPaths,
    db: &rusqlite::Connection,
) -> Vec<String> {
    let text = |settings: &Value| {
        settings
            .get("defaultPromptAgentId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
    };
    let file = crate::shared_settings_file::read_shared_settings(paths);
    let default_agent = file
        .as_ref()
        .and_then(Value::as_object)
        .and_then(ghostex_settings_catalog::default_agent::default_agent_id)
        .map(str::to_string);
    let from_file = file.as_ref().and_then(text);
    let from_server = crate::agents::read_agent_settings(db)
        .ok()
        .and_then(|settings| text(&Value::Object(settings)));
    [default_agent, from_file, from_server]
        .into_iter()
        .flatten()
        .chain(std::iter::once(
            crate::agents::DEFAULT_PROMPT_AGENT_ID.to_string(),
        ))
        .collect()
}
