//! The permission level a launch falls back to when nothing more specific names how its agent
//! asks: the project's own level, or its main project's for a worktree, else this computer's.
//!
//! CDXC:Permissions 2026-12-06 DECISION:
//! The Permissions design page replaced the Chill rule (Q3281, "when mode is hidden in chill just always keep it on auto or bypass permissions based on the setting on that machine basically"): a chat box without a mode picker simply follows the chosen permission level, the same as one with it. Ask for risky things starts each agent in its own automatic mode where it has one (Claude `--permission-mode auto`, Codex `--approve-for-me`, Antigravity `--mode auto`), Skip permissions with its skip flag, and Ask for everything as the agent asks by default.
//! SEE-ALSO: packages/settings-catalog/src/permission_level.rs (the user's decision on the levels), server/src/acp/approval/starting_level.rs `resolve_explicit_starting_level_in` (Native chats), server/src/agents/accept_all.rs `apply_auto_permission_mode`.

use serde_json::{Map, Value};

use ghostex_settings_catalog::permission_level::{level_for_project, PermissionLevel};

/// The level a launch in `project` falls back to, read from `settings` (the agent settings with
/// the level keys, `read_agent_settings`).
pub(crate) fn launch_level(settings: &Map<String, Value>, project: &Value) -> PermissionLevel {
    let main_project = crate::autopilot::main_project_of(project);
    level_for_project(
        settings,
        project.get("projectId").and_then(Value::as_str),
        main_project.as_deref(),
    )
}

/// The permission mode a launch names itself: the agent's row (Settings > Agents), else the
/// launch's own settings.
pub(crate) fn own_mode(
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
) -> Option<String> {
    super::read_text_from_map(agent_config, "acceptAllMode")
        .filter(|mode| mode != "inherit")
        .or_else(|| super::read_text_from_map(launch_settings, "acceptAllMode"))
}

/// The `acceptAllMode` word a start gets for a level the chat itself names. Auto-edits has none:
/// it starts as Ask, with its own switch behind (`with_chats_level`).
pub(crate) fn mode_of(level: crate::acp::AcpApprovalLevel) -> &'static str {
    use crate::acp::AcpApprovalLevel::{Ask, Auto, AutoEdits, FullAccess};
    match level {
        FullAccess => "enabled",
        Auto => "auto",
        Ask | AutoEdits => "disabled",
    }
}

/// Whether a Native chat's own mode is Ask for everything. Native reads the launch's mode before
/// the agent's (`resolve_explicit_starting_level_in`).
pub(crate) fn native_mode_asks(
    agent_config: &Map<String, Value>,
    launch_settings: &Map<String, Value>,
) -> bool {
    [launch_settings, agent_config]
        .into_iter()
        .filter_map(|settings| super::read_text_from_map(settings, "acceptAllMode"))
        .find(|mode| matches!(mode.as_str(), "enabled" | "acceptAll" | "auto" | "disabled"))
        .is_some_and(|mode| mode == "disabled")
}

/// `mode`, an `acceptAllMode` word, with "inherit" (or nothing) replaced by Auto while the level
/// is Ask for risky things; the other levels leave it to [`accept_all_fallback`].
pub(crate) fn mode_or_level(mode: Option<String>, level: PermissionLevel) -> Option<String> {
    match mode {
        Some(mode) if mode.trim() != "inherit" && !mode.trim().is_empty() => Some(mode),
        _ => (level == PermissionLevel::AskRisky).then(|| "auto".to_string()),
    }
}

/// Whether a launch whose agent inherits the default runs without asking: Skip permissions.
pub(crate) fn accept_all_fallback(level: PermissionLevel) -> bool {
    level == PermissionLevel::SkipPermissions
}

/// On an agent's row: the level of its new chats, whatever this computer's or a project's is.
const AGENT_LEVEL_KEY: &str = "permissionLevel";
/// On an agent's row without that: the level its new chats get where a stricter one is set.
pub(crate) const AGENT_LEAST_LEVEL_KEY: &str = "leastPermissionLevel";

/// The level of an agent that has one whatever its project's and this computer's is: its own
/// permission mode (`mode`), else Skip permissions for a command that already runs without asking.
pub(crate) fn agent_level(mode: &str, command: &str) -> Option<PermissionLevel> {
    PermissionLevel::of_accept_all_mode(mode).or_else(|| {
        super::command_skips_asking(command).then_some(PermissionLevel::SkipPermissions)
    })
}

/// Whether `command` of an agent of `family` names Antigravity's own Auto mode.
fn names_antigravity_auto(family: &str, command: &str) -> bool {
    let words = command.split_whitespace().collect::<Vec<_>>();
    family == "antigravity"
        && (words.contains(&"--mode=auto") || words.windows(2).any(|two| two == ["--mode", "auto"]))
}

/// The level an agent's row names for Settings > Agent Permissions, with its key. `None` for an
/// agent that only follows.
///
/// CDXC:Permissions 2026-12-29 WHY: the level shown is the most a new chat may do, read from the agent's saved command and mode (what an agent's own files or a script say isn't read), so Antigravity's own Auto mode counts as at least Ask for risky things where the level comes from a project or this computer. The page's list and a GBot's `followedLevel` (gbots/level.rs) both read this one answer. Only the shown words follow it: `followed_now` there, which decides whether an agent's command check waits for the user (gbots/routines.rs), stays at [`agent_level`].
pub(crate) fn agent_level_shown(
    agent_id: &str,
    icon: Option<&str>,
    mode: &str,
    command: &str,
) -> Option<(&'static str, PermissionLevel)> {
    let family = icon
        .and_then(super::default_agent_icon_to_id)
        .unwrap_or(agent_id);
    match agent_level(mode, command) {
        Some(level) => Some((AGENT_LEVEL_KEY, level)),
        None => names_antigravity_auto(family, command)
            .then_some((AGENT_LEAST_LEVEL_KEY, PermissionLevel::AskRisky)),
    }
}
