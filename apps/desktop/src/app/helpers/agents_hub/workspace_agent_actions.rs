// C1 wave-1 deferred split: apps/desktop/src/app/helpers/agents_hub.rs (~3.4k
// lines) further divided into responsibility-scoped submodules (pure move,
// no logic changes). This file holds the settings-action status message,
// the Windows local-project workspace-agent create/attach helpers, and the
// bundled agent skill uninstall helpers. See
// docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::{fs, time::Duration};

use crate::app::helpers::*;
use crate::*;

pub(crate) fn gpui_settings_action_status_message(
    action: &str,
    available: bool,
    message: &str,
) -> serde_json::Value {
    serde_json::json!({
        "action": action,
        "available": available,
        "generatedAt": gpui_status_generated_at(),
        "message": message,
        "type": "settingsActionStatus",
    })
}

#[cfg(target_os = "windows")]
pub(crate) fn gpui_create_local_project_workspace_agent(
    project_id: &str,
    agent_id: &str,
    account_id: Option<&str>,
    first_input_draft: Option<&str>,
    agent_model: Option<&str>,
    agent_effort: Option<&str>,
) -> Result<
    (
        GpuiLocalWorkspaceSessionKey,
        GpuiLocalWorkspaceAttachTerminalPlan,
    ),
    GpuiGxserverRpcError,
> {
    let key = gpui_create_local_project_workspace_agent_record(
        project_id,
        agent_id,
        account_id,
        first_input_draft,
        agent_model,
        agent_effort,
    )?;
    match gpui_prepare_local_workspace_attach_terminal_plan(
        &key,
        GpuiLocalWorkspaceAttachIntent::Attach,
    ) {
        Ok(plan) => Ok((key, plan)),
        Err(message) => {
            gpui_close_command_terminal_gxserver_session(&key);
            Err(message.into())
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn gpui_create_local_project_workspace_agent_record(
    project_id: &str,
    agent_id: &str,
    account_id: Option<&str>,
    first_input_draft: Option<&str>,
    agent_model: Option<&str>,
    agent_effort: Option<&str>,
) -> Result<GpuiLocalWorkspaceSessionKey, GpuiGxserverRpcError> {
    if !gpui_remote_sidebar_project_id_allowed(project_id)
        || !gpui_remote_sidebar_agent_id_allowed(agent_id)
    {
        return Err("The selected project agent is unavailable."
            .to_string()
            .into());
    }
    let mut runtime_settings = serde_json::Map::new();
    if let Some(id) = account_id {
        runtime_settings.insert("accountId".to_string(), serde_json::json!(id));
    }
    if let Some(draft) = first_input_draft.filter(|draft| !draft.trim().is_empty()) {
        runtime_settings.insert("firstUserInputDraft".to_string(), serde_json::json!(draft));
    }
    let mut create_params = ghostex_gx_core::replacing_empty_sessions(serde_json::json!({
        "agentId": agent_id,
        "runtimeSettings": serde_json::Value::Object(runtime_settings),
        /*
        CDXC:Drafts 2026-08-28:
        The Windows project-header agent launch is the same promptless
        sidebar create as the macOS/Linux CEF path, so it creates a draft
        row too. The attach step below starts the provider, so the agent CLI
        is warm while the user types; gxserver clears `draftStatus` when the
        first prompt reaches the agent.
        */
        "draft": true,
        "projectId": project_id,
        "requireLaunchCommand": true,
        "surface": "workspace",
    }));
    if let Some(model) = agent_model.filter(|value| !value.trim().is_empty()) {
        create_params["agentModel"] = serde_json::json!(model);
    }
    if let Some(effort) = agent_effort.filter(|value| !value.trim().is_empty()) {
        create_params["agentEffort"] = serde_json::json!(effort);
    }
    let result = gpui_gxserver_rpc_result_with_code(
        "/api/createAgentSession",
        &create_params,
        Duration::from_secs(15),
    )?;
    let session = result
        .get("session")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "gxserver did not create an agent session.".to_string())?;
    let created_project_id = gpui_trimmed_json_string_field(session, "projectId")
        .unwrap_or(project_id)
        .to_string();
    let session_id = gpui_trimmed_json_string_field(session, "sessionId")
        .ok_or_else(|| "gxserver did not return an agent session id.".to_string())?
        .to_string();
    if !gpui_remote_sidebar_project_id_allowed(created_project_id.as_str())
        || !gpui_remote_sidebar_session_id_allowed(session_id.as_str())
    {
        return Err("gxserver returned an invalid agent session id."
            .to_string()
            .into());
    }
    let key = GpuiLocalWorkspaceSessionKey {
        project_id: created_project_id,
        session_id,
    };
    Ok(key)
}

pub(crate) fn gpui_workspace_attach_agent_icon(
    attach: &serde_json::Map<String, serde_json::Value>,
) -> Option<&'static str> {
    /*
    CDXC:SessionChat 2026-09-21 WHY:
    `attach.session` is gxserver's stored session record, which keeps an agent's icon in `launchSettings.icon` and has no `agentIcon` of its own, so for a custom agent the first name present was its id (`custom-claude-…`), which is no icon at all.
    The attach then overwrote the tab's projected icon with none, and since the icon is what decides Chat View support, a restored custom-agent session dropped its Default Agent View intent, stayed in Terminal and drew Chat View disabled until some later sidebar change put the icon back.
    Read the icon where the daemon stores it (or the daemon-resolved `attach.agentIcon`, which also covers the project's custom agent list) and take the first name that is an icon, not the first name present.
    */
    let session = attach.get("session").and_then(serde_json::Value::as_object);
    let stored_icon = session
        .and_then(|session| session.get("launchSettings"))
        .and_then(serde_json::Value::as_object)
        .and_then(|launch_settings| json_string_field(launch_settings, "icon"));
    let icons = [
        json_string_field(attach, "agentIcon"),
        session.and_then(|session| json_string_field(session, "agentIcon")),
        stored_icon,
    ];
    let names = [
        session.and_then(|session| json_string_field(session, "agentName")),
        session.and_then(|session| json_string_field(session, "agentId")),
        json_string_field(attach, "agentName"),
        json_string_field(attach, "agentId"),
    ];
    icons
        .into_iter()
        .chain(
            names.map(|name| name.and_then(ghostex_gx_protocol::agent_presets::name_as_agent_icon)),
        )
        .flatten()
        .find_map(|candidate| gpui_sidebar_agent_icon(Some(candidate)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentsWorkspaceNewTerminalPlacement {
    Tab,
    SplitRight,
    SplitBelow,
    BottomRow,
}

#[derive(Clone)]
pub(crate) struct AgentsWorkspaceTerminalLaunch {
    pub(crate) title: String,
    pub(crate) working_directory: Option<String>,
    pub(crate) startup_text: String,
}

/// Creates an extension's terminal session and its attach plan, calling `on_created` as soon as the
/// session exists, before its terminal starts (agents_tab_create_and_split.rs places it in its
/// sidebar folder there).
pub(crate) fn gpui_create_local_project_workspace_terminal_with_launch_then(
    project_id: &str,
    launch: &AgentsWorkspaceTerminalLaunch,
    on_created: impl FnOnce(&GpuiLocalWorkspaceSessionKey),
) -> Result<
    (
        GpuiLocalWorkspaceSessionKey,
        GpuiLocalWorkspaceAttachTerminalPlan,
    ),
    String,
> {
    if !gpui_remote_sidebar_project_id_allowed(project_id) {
        return Err("The active project is unavailable.".to_string());
    }
    let mut params = serde_json::Map::new();
    params.insert("kind".to_string(), serde_json::json!("terminal"));
    params.insert("lifecycleState".to_string(), serde_json::json!("running"));
    params.insert("projectId".to_string(), serde_json::json!(project_id));
    params.insert("surface".to_string(), serde_json::json!("workspace"));
    params.insert("title".to_string(), serde_json::json!(launch.title));
    if let Some(working_directory) = launch.working_directory.as_deref() {
        params.insert("cwd".to_string(), serde_json::json!(working_directory));
    }
    let result = gpui_gxserver_rpc_result(
        "/api/createSession",
        &serde_json::Value::Object(params),
        Duration::from_secs(15),
    )?;
    let session = result
        .get("session")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "gxserver did not create the extension terminal.".to_string())?;
    let created_project_id = gpui_trimmed_json_string_field(session, "projectId")
        .unwrap_or(project_id)
        .to_string();
    let session_id = gpui_trimmed_json_string_field(session, "sessionId")
        .ok_or_else(|| "gxserver did not return an extension terminal id.".to_string())?
        .to_string();
    if !gpui_remote_sidebar_project_id_allowed(&created_project_id)
        || !gpui_remote_sidebar_session_id_allowed(&session_id)
    {
        return Err("gxserver returned an invalid extension terminal id.".to_string());
    }
    let key = GpuiLocalWorkspaceSessionKey {
        project_id: created_project_id,
        session_id,
    };
    on_created(&key);
    match gpui_prepare_local_workspace_attach_terminal_plan_with_startup_text(
        &key,
        Some(&launch.startup_text),
        GpuiLocalWorkspaceAttachIntent::Attach,
    ) {
        Ok(plan) => Ok((key, plan)),
        Err(message) => {
            gpui_close_command_terminal_gxserver_session(&key);
            Err(message)
        }
    }
}

/*
CDXC:RemoteMachines 2026-08-18:
`open_gpui_remote_attach_terminal` serves two different intents and they need
different completion rules. Attaching a session that already existed must not
yank the workspace back if the user focused something else while the SSH plan
was prepared in the background. A session this very action just created on the
remote daemon has nothing to drift away from: dropping it there produced no tab
and no toast, and left an orphaned terminal row on the remote machine, which is
exactly what made the sidebar project-header Create Terminal button look inert.
*/
pub(crate) fn gpui_uninstall_bundled_agent_skills() -> Result<String, String> {
    /*
    CDXC:AgentSkills 2026-06-24-12:56:
    The bundled skill uninstall action is intentionally narrower than a generic skills cleanup. Remove only the catalog-owned shared Ghostex skill names under `~/.agents/skills`, handle missing folders as already-uninstalled state, and do not follow React-provided paths or delete other user/system skills.
    */
    let mut removed_count = 0usize;
    for skill_name in GPUI_BUNDLED_GHOSTEX_AGENT_SKILL_NAMES {
        removed_count += usize::from(gpui_uninstall_bundled_agent_skill(skill_name)?);
    }
    if removed_count == 0 {
        Ok("No bundled Ghostex agent skills were installed. Current integration status was refreshed.".to_string())
    } else {
        Ok(
            "Bundled Ghostex agent skills uninstalled. You can install them again from Settings."
                .to_string(),
        )
    }
}

pub(crate) fn gpui_uninstall_bundled_agent_skill(skill_name: &str) -> Result<bool, String> {
    if !GPUI_BUNDLED_GHOSTEX_AGENT_SKILL_NAMES.contains(&skill_name) {
        return Err(
            "Bundled Ghostex skill uninstall failed. Current integration status was refreshed."
                .to_string(),
        );
    }
    let skill_path = gpui_home_dir()
        .join(".agents")
        .join("skills")
        .join(skill_name);
    let metadata = match fs::symlink_metadata(&skill_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => {
            return Err(
                "Bundled Ghostex skill uninstall failed. Current integration status was refreshed."
                    .to_string(),
            );
        }
    };
    // CDXC:AgentSkills 2026-11-20 DECISION: a `ghostex` folder that is not Ghostex's own copy (the
    // user's own skill of that name) is kept: only one whose every file is this build's or one
    // gxserver recorded writing (server/src/agent_skills.rs `is_own_ghostex_skill`) goes.
    if skill_name == "ghostex"
        && if metadata.file_type().is_symlink() {
            // A link is the user's (their checkout, say) unless it leads into the app's own
            // files (Opus re-review, finding C).
            !gpui_link_into_app_bundle(&skill_path)
        } else {
            metadata.is_dir() && !gpui_ghostex_skill_is_own(&skill_path)
        }
    {
        return Ok(false);
    }
    // A link (on Windows also a folder link or junction, CDXC:AgentSync 2026-10-27) goes as a link.
    let remove_result = if metadata.file_type().is_symlink() {
        ghostex_agent_sync::fsx::remove_link(&skill_path)
    } else if metadata.is_file() {
        fs::remove_file(&skill_path)
    } else if metadata.is_dir() {
        fs::remove_dir_all(&skill_path)
    } else {
        fs::remove_file(&skill_path)
    };
    remove_result.map(|_| true).map_err(|_| {
        "Bundled Ghostex skill uninstall failed. Current integration status was refreshed."
            .to_string()
    })
}

/// Whether the link at `link` leads into the app's own files: its bundle, or the gxserver package
/// beside this program.
fn gpui_link_into_app_bundle(link: &std::path::Path) -> bool {
    let Ok(target) = fs::canonicalize(link) else {
        return false;
    };
    if target.to_string_lossy().contains(".app/Contents/") {
        return true;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| fs::canonicalize(exe).ok())
        .and_then(|exe| exe.parent()?.parent().map(std::path::Path::to_path_buf))
        .is_some_and(|package| target.starts_with(package))
}

/// Whether the `ghostex` skill folder at `dir` is Ghostex's own unedited copy: every file is this
/// build's or one gxserver recorded writing in `~/.agents/skills/.ghostex-own-skill-sha256`.
fn gpui_ghostex_skill_is_own(dir: &std::path::Path) -> bool {
    use sha2::{Digest, Sha256};
    let bundled = [
        include_str!("../../../../../../skills/ghostex/SKILL.md"),
        include_str!("../../../../../../skills/ghostex/agents/openai.yaml"),
    ]
    .map(|text| hex::encode(Sha256::digest(text.as_bytes())));
    let recorded = dir
        .parent()
        .and_then(|root| fs::read_to_string(root.join(".ghostex-own-skill-sha256")).ok())
        .unwrap_or_default();
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) -> bool {
        let Ok(entries) = fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                return false;
            };
            if kind.is_dir() {
                if !files(&entry.path(), out) {
                    return false;
                }
            } else if kind.is_file() {
                if entry.file_name() != ".DS_Store" {
                    out.push(entry.path());
                }
            } else {
                return false;
            }
        }
        true
    }
    let mut found = Vec::new();
    dir.join("SKILL.md").is_file()
        && files(dir, &mut found)
        && found.iter().all(|file| {
            fs::read(file).is_ok_and(|bytes| {
                let sha = hex::encode(Sha256::digest(&bytes));
                bundled.contains(&sha) || recorded.lines().any(|line| line.trim() == sha)
            })
        })
}

#[cfg(test)]
mod neon_hub_tests {
    use super::*;

    #[test]
    fn an_attached_agent_only_named_neon_is_not_neon_hub() {
        let icon = |attach: serde_json::Value| {
            gpui_workspace_attach_agent_icon(attach.as_object().expect("an attach"))
        };
        assert_eq!(
            icon(serde_json::json!({ "session": { "agentName": "Neon" } })),
            None
        );
        assert_eq!(
            icon(serde_json::json!({ "agentName": "Neon", "agentId": "antigravity" })),
            Some("antigravity-cli")
        );
        for attach in [
            serde_json::json!({ "agentIcon": "neon" }),
            serde_json::json!({ "session": { "agentName": "Neon Hub" } }),
            serde_json::json!({ "agentId": "neon-hub" }),
        ] {
            assert_eq!(icon(attach.clone()), Some("neon"), "{attach}");
        }
    }
}
