//! The extra folders and the profile folder a wake or fork passes to a Native Claude
//! (server/src/acp/claude_add_dirs.rs, server/src/acp/claude_config_dir.rs).

use serde_json::{Map, Value};

use super::{
    is_gbot_chat, object_field, project_with_global_agent_list_from_state, read_text_from_map,
    read_text_value, resolve_project_agent_config,
};

/// The extra folders a wake passes to a Native Claude: `--add-dir` in the command a launch reads
/// them from (launch_plan.rs). A GBot chat's own `launchSettings.agentCommand` is Ghostex's,
/// never the owner's.
pub(super) fn owner_claude_add_dirs(
    fam: &str,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    runtime_settings: &Map<String, Value>,
) -> Vec<String> {
    let command = owner_command(agent_config, launch_settings, runtime_settings);
    crate::acp::claude_add_dirs::from_owner_command(fam, command.as_deref())
}

/// The command a launch reads the owner's Native Claude choices from (launch_plan.rs). A GBot
/// chat's own `launchSettings.agentCommand` is Ghostex's, never the owner's.
fn owner_command(
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    runtime_settings: &Map<String, Value>,
) -> Option<String> {
    read_text_from_map(agent_config, "command").or_else(|| {
        (!is_gbot_chat(Some(runtime_settings)))
            .then(|| read_text_from_map(launch_settings, "agentCommand"))
            .flatten()
    })
}

/// The profile folder a wake gives a Native Claude: `CLAUDE_CONFIG_DIR` in front of the command a
/// launch reads it from.
pub(super) fn owner_claude_config_dir(
    fam: &str,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    runtime_settings: &Map<String, Value>,
) -> Option<String> {
    let command = owner_command(agent_config, launch_settings, runtime_settings);
    crate::acp::claude_config_dir::from_owner_command(fam, command.as_deref())
}

/// The same for a fork of `session`.
pub(in crate::agents) fn session_claude_config_dir(
    project: &Value,
    session: &Value,
    fam: &str,
) -> Option<String> {
    if fam != "claude" {
        return None;
    }
    let global_agents_project = project_with_global_agent_list_from_state(project);
    let project = global_agents_project.as_ref().unwrap_or(project);
    let runtime_settings = object_field(session, "runtimeSettings");
    let launch_settings = object_field(session, "launchSettings");
    let agent_config = resolve_project_agent_config(
        project,
        read_text_value(session, "agentId").as_deref().unwrap_or(""),
        Some(&launch_settings),
    );
    owner_claude_config_dir(fam, &agent_config, &launch_settings, &runtime_settings)
}

/// The same for a fork of `session`, which has no agent settings at hand.
pub(in crate::agents) fn session_claude_add_dirs(
    project: &Value,
    session: &Value,
    fam: &str,
) -> Vec<String> {
    if fam != "claude" {
        return Vec::new();
    }
    let global_agents_project = project_with_global_agent_list_from_state(project);
    let project = global_agents_project.as_ref().unwrap_or(project);
    let runtime_settings = object_field(session, "runtimeSettings");
    let launch_settings = object_field(session, "launchSettings");
    let agent_config = resolve_project_agent_config(
        project,
        read_text_value(session, "agentId").as_deref().unwrap_or(""),
        Some(&launch_settings),
    );
    owner_claude_add_dirs(fam, &agent_config, &launch_settings, &runtime_settings)
}
