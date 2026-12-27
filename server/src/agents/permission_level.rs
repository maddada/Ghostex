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
