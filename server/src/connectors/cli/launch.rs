//! The flags that hand a Claude or Codex agent its workspace's `gh` and `gws` sign-ins: Claude
//! gets the variables as `--settings` `env`, Codex as `shell_environment_policy.set`, so every
//! command the agent runs uses the workspace's folders.
//!
//! CDXC:Connectors 2026-10-16 WHY:
//! Added to the command a launch or resume runs, never to the saved base command, only while Connectors is on and only for the tools the workspace signed in to, so a sign-in or sign-out reaches each session on its next start or resume. They go to the agent rather than the session's shell, whose environment comes from the session daemon's launch scripts; the user's own commands in that terminal keep their usual sign-in. A command that already names its own `--settings` is left alone, since Claude keeps only the last one.
//! SEE-ALSO: server/src/agents/launch_plan.rs (`create_agent_session_params_for_project`), server/src/agents/resume_plan.rs (`to_agent_resume_input`).

use serde_json::{json, Map, Value};

use crate::agents::quote_shell_arg;
use crate::flow_lanes::{space_of_session, ChatSpace};
use crate::paths::get_gxserver_paths;
use crate::workspaces::DEFAULT_WORKSPACE_ID;

use super::super::workspace::project_workspace;
use super::tools::session_env;

fn with_env(family: &str, env: &[(String, String)], command: &str) -> String {
    let command = command.trim_end();
    match family {
        "claude" if !command.contains("--settings") => {
            let vars: Map<String, Value> = env
                .iter()
                .map(|(name, value)| (name.clone(), json!(value)))
                .collect();
            let mut settings = json!({ "env": vars });
            // Claude keeps only the last `--settings`, so a bypass launch's consent rides in this one (agents/bypass_consent.rs).
            if crate::agents::claude_command_starts_in_bypass(command) {
                settings[crate::agents::CLAUDE_BYPASS_CONSENT_SETTING] = json!(true);
            }
            let settings = settings.to_string();
            format!("{command} --settings {}", quote_shell_arg(&settings))
        }
        "codex" => {
            let flags: Vec<String> = env
                .iter()
                .map(|(name, value)| {
                    format!(
                        "-c {}",
                        quote_shell_arg(&format!(
                            "shell_environment_policy.set.{name}={}",
                            serde_json::to_string(value).unwrap_or_default()
                        ))
                    )
                })
                .collect();
            format!("{command} {}", flags.join(" "))
        }
        _ => command.to_string(),
    }
}

/// `command` with the workspace sign-ins of `project`'s workspace that the chat's Space (`chat`)
/// doesn't leave out, for a Claude or Codex agent.
pub(crate) fn with_project_cli_env(
    db: &rusqlite::Connection,
    project: &Value,
    chat: Option<ChatSpace>,
    family: Option<&str>,
    command: &str,
) -> String {
    // Unit tests assert exact commands, which must not depend on the user's sign-ins.
    if cfg!(test) || command.trim().is_empty() {
        return command.to_string();
    }
    let Some(family) = family.filter(|family| matches!(*family, "claude" | "codex")) else {
        return command.to_string();
    };
    let mut env = project_cli_env(db, project, chat);
    // The mark is for this launch, not for the agent (connectors/claude_slack/launch.rs).
    let slack = env
        .iter()
        .position(|(name, _)| name == super::super::CLAUDE_SLACK_ENV)
        .map(|at| env.remove(at).1)
        .filter(|_| family == "claude")
        .map(|workspace| super::super::claude_slack_args(&workspace))
        .unwrap_or_default();
    let command = if env.is_empty() {
        command.to_string()
    } else {
        with_env(family, &env, command)
    };
    slack.iter().fold(command, |command, arg| {
        format!("{} {}", command.trim_end(), quote_shell_arg(arg))
    })
}

/// The variables that hand an agent in `project` its workspace's `gh` and `gws` sign-ins; none
/// while Connectors is off.
fn project_cli_env(
    db: &rusqlite::Connection,
    project: &Value,
    chat: Option<ChatSpace>,
) -> Vec<(String, String)> {
    let paths = get_gxserver_paths(None);
    // A GBot that only reads the user's apps gets no sign-in it could write with.
    if !super::super::connectors_enabled(&paths)
        || crate::gbots::project_reads_apps_only(db, project)
    {
        return Vec::new();
    }
    // Listing projects reads no server-specific field, so no server id is needed here.
    let repository = crate::domain::DomainRepository::new(db, "");
    let workspace = project_workspace(db, &repository, project)
        .unwrap_or_else(|_| DEFAULT_WORKSPACE_ID.to_string());
    let mut env = session_env(&paths, &workspace);
    env.extend(super::super::workspace_mark(&paths, &workspace));
    super::super::space_apps::keep_cli_env(chat, &mut env);
    env
}

/// Workspace `gh`/`gws` sign-in env vars for a Non-CLI launch (never parsed from a command string).
pub(crate) fn project_cli_env_for_acp(
    db: &rusqlite::Connection,
    project: &Value,
    chat: Option<ChatSpace>,
) -> Vec<(String, String)> {
    if cfg!(test) {
        return Vec::new();
    }
    project_cli_env(db, project, chat)
}

/// Same as [`project_cli_env_for_acp`] for resume/fork paths without an open database handle.
pub(crate) fn project_cli_env_for_acp_resume(
    project: &Value,
    session: &Value,
) -> Vec<(String, String)> {
    if cfg!(test) {
        return Vec::new();
    }
    match crate::storage::open_gxserver_database(&get_gxserver_paths(None)) {
        Ok(db) => project_cli_env(&db, project, space_of_session(&db, session)),
        Err(_) => Vec::new(),
    }
}

/// The same for a resume, which has no database open.
pub(crate) fn with_project_cli_env_for_resume(
    project: &Value,
    session: &Value,
    family: Option<&str>,
    command: String,
) -> String {
    if cfg!(test) {
        return command;
    }
    match crate::storage::open_gxserver_database(&get_gxserver_paths(None)) {
        Ok(db) => {
            let chat = space_of_session(&db, session);
            with_project_cli_env(&db, project, chat, family, &command)
        }
        Err(_) => command,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bypass_launch_carries_its_consent_in_the_one_settings_flag() {
        let env = [("GH_CONFIG_DIR".to_string(), "/w/gh".to_string())];
        assert_eq!(
            with_env("claude", &env, "claude --dangerously-skip-permissions"),
            format!(
                "claude --dangerously-skip-permissions --settings {}",
                quote_shell_arg(
                    r#"{"env":{"GH_CONFIG_DIR":"/w/gh"},"skipDangerousModePermissionPrompt":true}"#
                )
            )
        );
        assert_eq!(
            with_env("claude", &env, "claude"),
            format!(
                "claude --settings {}",
                quote_shell_arg(r#"{"env":{"GH_CONFIG_DIR":"/w/gh"}}"#)
            )
        );
    }
}
