//! The extra folders a wake or fork passes to a Native Claude (server/src/acp/claude_add_dirs.rs).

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
    let command = read_text_from_map(agent_config, "command").or_else(|| {
        (!is_gbot_chat(Some(runtime_settings)))
            .then(|| read_text_from_map(launch_settings, "agentCommand"))
            .flatten()
    });
    crate::acp::claude_add_dirs::from_owner_command(fam, command.as_deref())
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
