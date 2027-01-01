//! What a launch with no agent named starts on, added to `/api/readSidebarHud` replies.

use serde_json::Value;

/// Marks each launcher row whose CLI is missing on this computer (`cliMissing: true`) and adds
/// `defaultAgentId`: the user's default agent (Settings > Agents > Default agent, else `defaultPromptAgentId`) when it is offered and
/// installed, else the first offered agent that is installed. Left out when none is. Claude (cloud)
/// is the default only when the user made it that: it works in projects on GitHub alone, so clients
/// decide per project (CDXC:ClaudeCloud 2026-12-26 in gx-core's sidebar_menu/agent_choice.rs).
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
    projects: &[Value],
) {
    let home_dir = paths.agent_config_home_dir();
    let merged_settings = merged_launch_settings(paths, db);
    let signed_out = crate::accounts::store::signed_out_providers(db);
    let mut installed: Vec<String> = Vec::new();
    if let Some(rows) = hud.get_mut("agents").and_then(Value::as_array_mut) {
        crate::agents::terminal_only::drop_hidden_rows(rows, &merged_settings);
        super::only_here::drop_missing_rows(rows, projects, home_dir);
        for row in rows.iter_mut() {
            let missing = crate::agents::launcher_row_cli_missing(row, home_dir);
            let mut marked_signed_out = false;
            if missing {
                if let Some(row) = row.as_object_mut() {
                    row.insert("cliMissing".to_string(), Value::Bool(true));
                }
            } else if let Some(agent_id) = row.get("agentId").and_then(Value::as_str) {
                // For a coordinator picking a computer (ghostex_cli/free_computers.rs).
                if row["usesOwnLogin"] != true
                    && signed_out
                        .iter()
                        .any(|provider| row["icon"] == *provider || agent_id == *provider)
                {
                    marked_signed_out = true;
                }
                installed.push(agent_id.to_string());
            }
            if marked_signed_out {
                row["signedOut"] = Value::Bool(true);
            }
            // The global launcher comes from one project. A different project's saved
            // command wins over that row's command in create_agent_session_params_for_project.
            let mut overrides = serde_json::Map::new();
            if let Some(id) = row["agentId"].as_str() {
                for project in projects {
                    let Some(project_id) = project["projectId"].as_str() else {
                        continue;
                    };
                    let Some(saved) = crate::agents::saved_custom_agent(project, id) else {
                        continue;
                    };
                    let Some(command) = saved
                        .get("command")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    else {
                        continue;
                    };
                    if row["command"] == command {
                        continue;
                    }
                    let mut preview = serde_json::json!({"agentId":id,"icon":saved.get("icon").unwrap_or(&row["icon"]),"command":command});
                    annotate_row_launch_defaults(&mut preview, &merged_settings);
                    preview.as_object_mut().unwrap().remove("command");
                    overrides.insert(project_id.to_string(), preview);
                }
            }
            if !overrides.is_empty() {
                row["projectLaunchDefaults"] = Value::Object(overrides);
            }
            annotate_row_launch_defaults(row, &merged_settings);
        }
    }
    let configured = configured_default_agent_ids(paths, db);
    let default_agent_id = configured
        .into_iter()
        .find(|id| installed.iter().any(|agent_id| agent_id == id))
        .or_else(|| {
            installed
                .into_iter()
                .find(|id| id != crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID)
        });
    if let (Some(default_agent_id), Some(hud)) = (default_agent_id, hud.as_object_mut()) {
        hud.insert(
            "defaultAgentId".to_string(),
            Value::String(default_agent_id),
        );
    }
}

/// Mobile-summary HUD launch defaults: runs the exact same agent-row visibility filters and
/// per-row default model/effort/nonCliMode annotations as `add_sidebar_hud_launch_defaults`,
/// skipping `cliMissing`, `signedOut`, `projectLaunchDefaults`, and top-level `defaultAgentId`
/// which the mobile summary compactor discards.
pub(crate) fn annotate_mobile_sidebar_hud_agents(
    hud: &mut Value,
    paths: &crate::paths::GxserverPaths,
    db: &rusqlite::Connection,
    projects: &[Value],
    shared_settings: Option<&serde_json::Map<String, Value>>,
) {
    let home_dir = paths.agent_config_home_dir();
    let merged_settings = merged_launch_settings_with_shared(paths, db, shared_settings);
    if let Some(rows) = hud.get_mut("agents").and_then(Value::as_array_mut) {
        crate::agents::terminal_only::drop_hidden_rows(rows, &merged_settings);
        super::only_here::drop_missing_rows(rows, projects, home_dir);
        for row in rows.iter_mut() {
            annotate_row_launch_defaults(row, &merged_settings);
        }
    }
}

/// Combines server-persisted agent settings with shared settings (shared file wins on keys it
/// specifies, matching `explicit_settings_default_model` and `agent_acp_enabled`).
fn merged_launch_settings(
    paths: &crate::paths::GxserverPaths,
    db: &rusqlite::Connection,
) -> serde_json::Map<String, Value> {
    merged_launch_settings_with_shared(paths, db, None)
}

fn merged_launch_settings_with_shared(
    paths: &crate::paths::GxserverPaths,
    db: &rusqlite::Connection,
    shared_settings: Option<&serde_json::Map<String, Value>>,
) -> serde_json::Map<String, Value> {
    let mut merged = crate::agents::read_agent_settings(db).unwrap_or_default();
    if let Some(file_obj) = shared_settings {
        for (key, value) in file_obj {
            merged.insert(key.clone(), value.clone());
        }
    } else if let Some(file_obj) = crate::shared_settings_file::read_shared_settings_arc(paths)
        .as_deref()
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
    let family = match icon.as_deref() {
        // Neon Hub's logo is no family: the entry has its own default model, and a custom agent
        // that borrows the logo has OpenCode's.
        None | Some(ghostex_gx_protocol::agent_presets::NEON_HUB_ICON) => {
            crate::agent_model_pins::default_key(
                &agent_id,
                icon.as_deref()
                    .and_then(crate::agents::default_agent_icon_to_id)
                    .unwrap_or(&agent_id),
            )
        }
        Some(icon) => icon,
    };
    if let Some(native_family) = crate::acp::canonical_native_family(family)
        .or_else(|| crate::acp::canonical_native_family(&agent_id))
        .or_else(|| ghostex_gx_protocol::agent_presets::preset_agent_family(&agent_id))
    {
        if crate::acp::agent_acp_enabled(settings, native_family) {
            obj.insert("nonCliMode".to_string(), Value::Bool(true));
        }
    }
    if let Some(key) = crate::agent_model_pins::pin_family(family) {
        let fixed = command.as_deref().is_some_and(|cmd| {
            crate::agents::command_names_model(cmd, key)
                || (agent_id.starts_with("custom-")
                    && crate::acp::custom_command::runs_own_command(key, cmd))
        }) || (key == "cursor"
            && crate::agent_model_pins::cursor_config_default_model().is_some());
        if fixed {
            obj.insert("fixedLaunchModel".into(), Value::Bool(true));
        } else if crate::agent_model_pins::explicit_settings_default_model(key, Some(settings))
            .is_none()
        {
            obj.insert("modelPinFamily".into(), Value::String(key.into()));
            if let Some(stamp) = crate::agent_model_pins::default_recorded_at(key) {
                obj.insert("modelPinRecordedAt".into(), Value::String(stamp));
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn launch_previews_respect_commands_and_settings_before_newer_picks() {
        let settings = json!({"agentDefaultModels":{"claude":"haiku"}});
        for (command, expected) in [("claude --model sonnet", "sonnet"), ("claude", "haiku")] {
            let mut row = json!({"agentId":"claude","command":command});
            annotate_row_launch_defaults(&mut row, settings.as_object().unwrap());
            assert_eq!(row["defaultModel"], expected);
            assert!(row["modelPinFamily"].is_null());
        }
        let mut row = json!({"agentId":"claude","command":"claude"});
        annotate_row_launch_defaults(&mut row, &Default::default());
        assert_eq!(row["modelPinFamily"], "claude");
    }

    #[test]
    fn neon_hub_shows_its_own_default_model_beside_opencodes() {
        let settings = json!({"agentDefaultModels":{"opencode":"openai/gpt-6-luna"}});
        let settings = settings.as_object().unwrap();
        let row = |id: &str, icon: &str| {
            let mut row = json!({"agentId": id, "icon": icon, "command": "opencode"});
            annotate_row_launch_defaults(&mut row, settings);
            row
        };
        assert_eq!(row("neon-hub", "neon")["defaultModel"], "neon/kimi-k3");
        assert_eq!(row("neon-hub", "neon")["modelPinFamily"], "neon-hub");
        for (id, icon) in [("opencode", "opencode"), ("custom-oc-1", "neon")] {
            assert_eq!(row(id, icon)["defaultModel"], "openai/gpt-6-luna", "{id}");
        }
    }
}
