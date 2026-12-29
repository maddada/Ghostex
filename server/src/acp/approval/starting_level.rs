//! The level a Native chat starts in.

use super::*;

/// Read the remembered per-session ACP approval level from `session.runtimeSettings`, if set.
pub fn stored_session_approval_level(session: &Value) -> Option<AcpApprovalLevel> {
    session
        .pointer(&format!(
            "/runtimeSettings/{SESSION_ACP_APPROVAL_LEVEL_KEY}"
        ))
        .and_then(Value::as_str)
        .and_then(AcpApprovalLevel::parse)
}

/// Resolve an explicit starting approval level for an ACP session when Ghostex overrides the
/// agent CLI's own default:
/// 1. Remembered per-session level (`runtimeSettings.acpApprovalLevel`), when it counts
///    ([`saved_level_counts`]).
/// 2. Per-launch / per-agent / global `acceptAllMode` when it enables skip-permissions
///    (`"enabled"` / `"acceptAll"`, or inherited `agentAcceptAllEnabled: true`) -> `Some(FullAccess)`.
/// 3. Inherited (`"inherit"` / absent) with the agent's saved command in Settings > Agents
///    starting its CLI with approvals off (Claude `--dangerously-skip-permissions`, Codex
///    `--dangerously-bypass-approvals-and-sandbox`) -> `Some(FullAccess)`, as Terminal mode runs it
///    (CDXC:NativeApprovals 2026-11-25 in `acp/spec.rs` `owner_command_requests_full_access`).
/// 4. Keep default (`acceptAllMode: "disabled"`, or `"inherit"` / absent with
///    `agentAcceptAllEnabled: false`) -> `None`, so `acp-host` keeps the agent CLI's own default
///    approval mode (e.g. Claude's `permissions.defaultMode` or Codex's `config.toml`).
pub fn resolve_explicit_starting_level(
    family: &str,
    runtime_settings: &Map<String, Value>,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    global_settings: &Map<String, Value>,
) -> Option<AcpApprovalLevel> {
    resolve_explicit_starting_level_in(
        family,
        runtime_settings,
        agent_config,
        launch_settings,
        global_settings,
        None,
    )
}

/// The level a Native chat of this computer's permission level starts in: Skip permissions is
/// Full permissions, Ask for risky things the agent's own automatic mode (Auto), and Ask for
/// everything keeps the agent's own default (`None`).
pub fn starting_level_of(
    level: ghostex_settings_catalog::permission_level::PermissionLevel,
) -> Option<AcpApprovalLevel> {
    use ghostex_settings_catalog::permission_level::PermissionLevel;
    match level {
        PermissionLevel::AskEverything => None,
        PermissionLevel::AskRisky => Some(AcpApprovalLevel::Auto),
        PermissionLevel::SkipPermissions => Some(AcpApprovalLevel::FullAccess),
    }
}

/// [`resolve_explicit_starting_level`] for a chat in `project` (a project row, whose own
/// permission level, or its main project's for a worktree, comes before this computer's).
///
/// CDXC:Permissions 2026-12-06 WHY: with nothing more specific (the chat's own Mode, its launch, its agent's override), a chat starts from the permission level (Q710: per computer, then per project), not from Agent approvals, which the level keeps in step for older readers only. A Full permissions saved before levels existed is Skip permissions (`migrate_permission_level`), so those chats start where they did.
pub fn resolve_explicit_starting_level_in(
    family: &str,
    runtime_settings: &Map<String, Value>,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    global_settings: &Map<String, Value>,
    project: Option<&Value>,
) -> Option<AcpApprovalLevel> {
    starting_level_and_source(
        family,
        runtime_settings,
        agent_config,
        launch_settings,
        global_settings,
        project,
    )
    .0
}

/// What named a chat's level, in the order they count. An approval card names it, so the user
/// knows where to change it (server/src/stop_asking/).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LevelSource {
    Chat,
    Launch,
    Agent,
    AgentCommand,
    Project,
    Computer,
}

/// [`resolve_explicit_starting_level_in`]'s level and what named it.
pub fn starting_level_and_source(
    family: &str,
    runtime_settings: &Map<String, Value>,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    global_settings: &Map<String, Value>,
    project: Option<&Value>,
) -> (Option<AcpApprovalLevel>, LevelSource) {
    if let Some(remembered) = read_trimmed_str(runtime_settings, SESSION_ACP_APPROVAL_LEVEL_KEY)
        .and_then(AcpApprovalLevel::parse)
        .filter(|_| saved_level_counts(runtime_settings))
    {
        return (Some(remembered), LevelSource::Chat);
    }
    let explicit_override = |val: Option<&str>| match val {
        Some("enabled" | "acceptAll") => Some(Some(AcpApprovalLevel::FullAccess)),
        Some("auto") => Some(Some(AcpApprovalLevel::Auto)),
        Some("disabled") => Some(None),
        _ => None,
    };
    // Explicit per-launch `acceptAllMode` (`"enabled"` / `"auto"` / `"disabled"`) takes precedence
    // over per-agent config, which in turn takes precedence over global `agentAcceptAllEnabled`.
    if let Some(level) = explicit_override(read_trimmed_str(launch_settings, "acceptAllMode")) {
        return (level, LevelSource::Launch);
    }
    if let Some(level) = explicit_override(read_trimmed_str(agent_config, "acceptAllMode")) {
        return (level, LevelSource::Agent);
    }
    if crate::acp::spec::owner_command_requests_full_access(
        family,
        read_trimmed_str(agent_config, "command"),
    ) {
        return (
            Some(AcpApprovalLevel::FullAccess),
            LevelSource::AgentCommand,
        );
    }
    let project_id = project
        .and_then(|project| project.get("projectId"))
        .and_then(Value::as_str);
    let main_project = project.and_then(crate::autopilot::main_project_of);
    let own = [project_id, main_project.as_deref()]
        .into_iter()
        .flatten()
        .any(|id| {
            ghostex_settings_catalog::permission_level::project_override(global_settings, id)
                .is_some()
        });
    (
        starting_level_of(
            ghostex_settings_catalog::permission_level::level_for_project(
                global_settings,
                project_id,
                main_project.as_deref(),
            ),
        ),
        if own {
            LevelSource::Project
        } else {
            LevelSource::Computer
        },
    )
}

/// Resolve a concrete starting approval level for an ACP session, falling back to `Ask` when
/// Ghostex keeps the CLI default.
pub fn resolve_starting_level(
    family: &str,
    runtime_settings: &Map<String, Value>,
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
    global_settings: &Map<String, Value>,
) -> AcpApprovalLevel {
    resolve_explicit_starting_level(
        family,
        runtime_settings,
        agent_config,
        launch_settings,
        global_settings,
    )
    .unwrap_or(AcpApprovalLevel::Ask)
}
