// C1 wave-1 deferred split: apps/desktop/src/app/helpers/board_gxserver.rs
// (~4.3k lines) further divided into responsibility-scoped submodules (pure
// move, no logic changes). This file holds the Automations board navigation, scope, and gxserver
// endpoint/response helpers.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::time::Duration;

use crate::app::helpers::board_gxserver::gxserver_health_and_daemon::*;
use crate::app::helpers::board_gxserver::project_board_bridge::*;
use crate::app::helpers::board_gxserver::typed_operations::*;
use crate::app::helpers::manage_docs::docs_paths::*;
use crate::app::helpers::project::project_beads::*;
use crate::app::helpers::remote::attach::*;
use crate::app::helpers::remote::ide_open::*;
use crate::app::helpers::remote::previous_sessions::*;
use crate::app::helpers::remote::websocket_presentation::*;
use crate::app::model::runtime_state::*;
use crate::prelude::*;

pub(crate) enum GpuiAutomationBoardNavigation {
    FocusSession(String),
    FocusProject(String),
    RevealWorktreePath(String),
}

pub(crate) const GPUI_QUICK_AUTOMATIONS_PROJECT_ID: &str = "quick-automations";
pub(crate) const GPUI_QUICK_AUTOMATIONS_DISPLAY_TITLE: &str = "All Automations";

pub(crate) fn gpui_automation_gxserver_endpoint_for_board_action(
    action: &str,
) -> Option<&'static str> {
    // macOS `gxserverAutomationEndpointForProjectBoardAction` parity.
    match action {
        "automationGetState" => Some("/api/readAutomationState"),
        "automationSave" => Some("/api/saveAutomation"),
        "automationDelete" => Some("/api/deleteAutomation"),
        "automationRunNow" => Some("/api/runAutomationNow"),
        "automationSetEnabled" => Some("/api/setAutomationEnabled"),
        "automationArchiveRun" => Some("/api/archiveAutomationRun"),
        "automationMarkRunRead" => Some("/api/markAutomationRunRead"),
        "automationCancelReminder" => Some("/api/cancelAgentReminder"),
        _ => None,
    }
}

fn gpui_automation_remote_target(
    context: Option<&ProjectBoardBridgeRuntimeContext>,
) -> Result<Option<GpuiRemoteGxserverRequestTarget>, String> {
    let Some(context) = context else {
        return Ok(None);
    };
    if context.remote_machine_id.is_none() {
        return Ok(None);
    }
    context
        .remote_target
        .clone()
        .map(Some)
        .ok_or_else(|| "The remote gxserver is not connected.".to_string())
}

pub(crate) fn gpui_automation_rpc_automation_state(
    remote_target: Option<&GpuiRemoteGxserverRequestTarget>,
    endpoint: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let (status_code, body) = match remote_target {
        Some(target) => gpui_remote_gxserver_post_typed_operation(
            target,
            endpoint,
            params,
            Duration::from_secs(60),
        )?,
        None => gxserver_post_typed_operation(endpoint, params, Duration::from_secs(60))?,
    };
    if !(200..300).contains(&status_code) {
        return Err(gpui_automation_gxserver_error_message(&body, status_code));
    }
    parse_gpui_gxserver_rpc_result(&body)?
        .get("automationState")
        .cloned()
        .ok_or_else(|| "gxserver did not return an automation state.".to_string())
}

pub(crate) fn gpui_automation_gxserver_error_message(body: &str, status_code: u16) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body)
        && let Some(message) = value
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(serde_json::Value::as_str)
            .or_else(|| value.get("message").and_then(serde_json::Value::as_str))
    {
        return message.to_string();
    }
    format!("gxserver automation request failed with HTTP {status_code}.")
}

pub(crate) fn gpui_list_gxserver_domain_projects(
    remote_target: Option<&GpuiRemoteGxserverRequestTarget>,
) -> Result<Vec<serde_json::Value>, String> {
    let result = match remote_target {
        Some(target) => gpui_remote_gxserver_rpc_result(
            target,
            "/api/listProjects",
            &serde_json::json!({"omitHistory":true}),
            Duration::from_secs(30),
        )?,
        None => gpui_gxserver_rpc_result(
            "/api/listProjects",
            &serde_json::json!({"omitHistory":true}),
            Duration::from_secs(30),
        )?,
    };
    Ok(result
        .get("projects")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default())
}

pub(crate) fn gpui_find_gxserver_project_id_by_path(
    path: &str,
    remote_target: Option<&GpuiRemoteGxserverRequestTarget>,
) -> Result<Option<String>, String> {
    let normalized = gpui_normalized_project_path_for_comparison(path);
    Ok(gpui_list_gxserver_domain_projects(remote_target)?
        .iter()
        .find(|project| {
            project
                .get("path")
                .and_then(serde_json::Value::as_str)
                .map(gpui_normalized_project_path_for_comparison)
                .is_some_and(|candidate| candidate == normalized)
        })
        .and_then(|project| project.get("projectId").and_then(serde_json::Value::as_str))
        .map(str::to_string))
}

pub(crate) struct GpuiAutomationBoardScope {
    pub(crate) project_id: Option<String>,
    pub(crate) project_path: Option<String>,
}

pub(crate) fn gpui_automation_board_scope(
    request: &serde_json::Value,
    context: Option<&ProjectBoardBridgeRuntimeContext>,
) -> GpuiAutomationBoardScope {
    // macOS `createGxserverAutomationParams` scope resolution: the request's
    // ids win (the overview page targets other projects), the active board
    // project is the fallback. Strip any machine-scoped remote prefix so the
    // owning gxserver receives its own project id.
    let request_project_id = manage_request_string(request, "projectId")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(|value| {
            gpui_remote_project_reference_from_project_id(&value)
                .map(|reference| reference.project_id)
                .unwrap_or(value)
        });
    let request_project_path = manage_request_string(request, "projectPath")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    GpuiAutomationBoardScope {
        project_id: request_project_id
            .or_else(|| context.and_then(|context| context.project_id.clone())),
        project_path: request_project_path
            .or_else(|| context.map(|context| context.project_path.clone())),
    }
}

pub(crate) fn gpui_automation_scope_params(
    scope: &GpuiAutomationBoardScope,
) -> serde_json::Map<String, serde_json::Value> {
    let mut params = serde_json::Map::new();
    if let Some(project_id) = &scope.project_id {
        params.insert(
            "projectId".to_string(),
            serde_json::Value::String(project_id.clone()),
        );
    }
    if let Some(project_path) = &scope.project_path {
        params.insert(
            "projectPath".to_string(),
            serde_json::Value::String(project_path.clone()),
        );
    }
    params
}

pub(crate) fn gpui_automation_payload_json(
    request: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let payload_json = manage_request_string(request, "payloadJson")
        .ok_or_else(|| "No automation payload was supplied.".to_string())?;
    serde_json::from_str::<serde_json::Value>(&payload_json)
        .map_err(|_| "Automation payload is not valid JSON.".to_string())
}

pub(crate) fn gpui_automation_enabled_from_payload(
    request: &serde_json::Value,
) -> Result<bool, String> {
    let payload = gpui_automation_payload_json(request)
        .map_err(|_| "No automation enabled payload was supplied.".to_string())?;
    payload
        .get("enabled")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| "Automation enabled payload is incomplete.".to_string())
}

pub(crate) fn gpui_automation_remove_worktree_from_payload(request: &serde_json::Value) -> bool {
    gpui_automation_payload_json(request)
        .ok()
        .and_then(|payload| {
            payload
                .get("removeWorktree")
                .and_then(serde_json::Value::as_bool)
        })
        == Some(true)
}

pub(crate) fn gpui_project_board_automation_result(
    request: &serde_json::Value,
    context: Option<&ProjectBoardBridgeRuntimeContext>,
) -> Result<(serde_json::Value, Option<GpuiAutomationBoardNavigation>), String> {
    let action = manage_request_string(request, "action").unwrap_or_default();
    let scope = gpui_automation_board_scope(request, context);
    if action == "automationGetAllState" {
        return Ok((gpui_automation_all_projects_state(&scope)?, None));
    }
    let remote_target = gpui_automation_remote_target(context)?;
    let remote_machine_id = context.and_then(|context| context.remote_machine_id.as_deref());
    if action == "automationOpenRunSession" || action == "automationOpenWorktree" {
        return gpui_automation_open_run_target(
            &action,
            request,
            &scope,
            remote_target.as_ref(),
            remote_machine_id,
        );
    }
    let endpoint = gpui_automation_gxserver_endpoint_for_board_action(&action)
        .ok_or_else(|| format!("Unsupported automation action: {action}"))?;
    let mut params = gpui_automation_scope_params(&scope);
    match action.as_str() {
        "automationSave" => {
            params.insert(
                "definition".to_string(),
                gpui_automation_payload_json(request)?,
            );
        }
        "automationDelete" | "automationRunNow" | "automationSetEnabled" => {
            let automation_id = manage_request_string(request, "sessionId")
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "No automation id was supplied.".to_string())?;
            params.insert(
                "automationId".to_string(),
                serde_json::Value::String(automation_id),
            );
        }
        "automationArchiveRun" | "automationMarkRunRead" => {
            let run_id = manage_request_string(request, "sessionId")
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "No automation run id was supplied.".to_string())?;
            params.insert("runId".to_string(), serde_json::Value::String(run_id));
        }
        "automationCancelReminder" => {
            let reminder_id = manage_request_string(request, "sessionId")
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "No reminder id was supplied.".to_string())?;
            params.insert(
                "reminderId".to_string(),
                serde_json::Value::String(reminder_id),
            );
        }
        _ => {}
    }
    if action == "automationSetEnabled" {
        params.insert(
            "enabled".to_string(),
            serde_json::Value::Bool(gpui_automation_enabled_from_payload(request)?),
        );
    }
    if action == "automationArchiveRun" {
        params.insert(
            "removeWorktree".to_string(),
            serde_json::Value::Bool(gpui_automation_remove_worktree_from_payload(request)),
        );
    }
    params.insert("activeTargetsOnly".into(), serde_json::Value::Bool(true));
    let state = gpui_automation_rpc_automation_state(
        remote_target.as_ref(),
        endpoint,
        &serde_json::Value::Object(params),
    )?;
    Ok((state, None))
}

pub(crate) fn gpui_automation_all_projects_state(
    scope: &GpuiAutomationBoardScope,
) -> Result<serde_json::Value, String> {
    // A shared overview on current servers. An older server returns its usual
    // single-project state, so keep the per-project fallback for it.
    // CDXC:GBots 2026-11-09 DECISION: User: "pls fully hide gbots if disabled in experimental under extensions". While GBots are off their routines stay out of All projects; a GBot's folder is marked `launchSettings.gbotsBotId` (server/src/gbots/project.rs).
    let gbots_on = crate::app::native_sidebar::gbots_rows::gbots_on();
    let mut overview = gpui_automation_rpc_automation_state(
        None,
        "/api/readAutomationState",
        &serde_json::json!({"overview":true,"includeGBots":gbots_on}),
    )?;
    let states = if let Some(rows) = overview
        .get_mut("projectStates")
        .and_then(serde_json::Value::as_array_mut)
    {
        std::mem::take(rows)
    } else {
        let target_projects: Vec<(String, String)> = gpui_list_gxserver_domain_projects(None)?
            .iter()
            .filter(|project| gbots_on || !project["launchSettings"]["gbotsBotId"].is_string())
            .filter(|project| {
                let project_id = project
                    .get("projectId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let path = project
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                project_id != GPUI_QUICK_AUTOMATIONS_PROJECT_ID
                    && !path.trim().is_empty()
                    && project
                        .get("isRecentProject")
                        .and_then(serde_json::Value::as_bool)
                        != Some(true)
                    && project
                        .get("visibility")
                        .and_then(serde_json::Value::as_str)
                        != Some("hidden")
                    && project
                        .get("systemKind")
                        .and_then(serde_json::Value::as_str)
                        != Some("remoteAttachCarrier")
            })
            .filter_map(|project| {
                let project_id = project
                    .get("projectId")
                    .and_then(serde_json::Value::as_str)?;
                let path = project.get("path").and_then(serde_json::Value::as_str)?;
                Some((project_id.to_string(), path.to_string()))
            })
            .collect();
        target_projects
            .iter()
            .map(|(project_id, path)| {
                gpui_automation_rpc_automation_state(
                    None,
                    "/api/readAutomationState",
                    &serde_json::json!({ "projectId": project_id, "projectPath": path }),
                )
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut agents: Vec<serde_json::Value> = Vec::new();
    let mut seen_agent_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut automations: Vec<serde_json::Value> = Vec::new();
    let mut runs: Vec<serde_json::Value> = Vec::new();
    let mut reminders: Vec<serde_json::Value> = Vec::new();
    let mut report_to_by_project = serde_json::Map::new();
    for state in &states {
        if let Some(pid) = state
            .get("projectId")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            report_to_by_project.insert(
                pid.to_string(),
                serde_json::json!({
                    "defaultReportTo": state.get("defaultReportTo").cloned().unwrap_or(serde_json::Value::Null),
                    "defaultReportToSource": state.get("defaultReportToSource").cloned().unwrap_or(serde_json::Value::Null),
                    "reportToOptions": state.get("reportToOptions").cloned().unwrap_or_else(|| serde_json::json!({})),
                }),
            );
        }
        reminders.extend(
            state
                .get("reminders")
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        for agent in state
            .get("agents")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let agent_id = agent
                .get("agentId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            if !agent_id.is_empty() && seen_agent_ids.insert(agent_id) {
                agents.push(agent.clone());
            }
        }
        automations.extend(
            state
                .get("automations")
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        runs.extend(
            state
                .get("runs")
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
    }
    let first_state = states.first();
    let projects = first_state
        .and_then(|state| state.get("projects").cloned())
        .unwrap_or_else(|| serde_json::json!([]));
    Ok(serde_json::json!({
        "agents": agents,
        "automations": automations,
        "defaultAgentId": first_state
            .and_then(|state| state.get("defaultAgentId").cloned())
            .unwrap_or(serde_json::Value::String("codex".to_string())),
        "defaultReportTo": first_state
            .and_then(|state| state.get("defaultReportTo").cloned())
            .unwrap_or(serde_json::Value::Null),
        "defaultReportToSource": first_state
            .and_then(|state| state.get("defaultReportToSource").cloned())
            .unwrap_or(serde_json::Value::Null),
        "projectCanUseWorktrees": false,
        "projectId": scope
            .project_id
            .clone()
            .unwrap_or_else(|| GPUI_QUICK_AUTOMATIONS_PROJECT_ID.to_string()),
        "projectName": GPUI_QUICK_AUTOMATIONS_DISPLAY_TITLE,
        "projectPath": "",
        "projects": projects,
        "reminders": reminders,
        "reportToByProject": report_to_by_project,
        "reportToOptions": first_state
            .and_then(|state| state.get("reportToOptions").cloned())
            .unwrap_or_else(|| serde_json::json!({})),
        "runs": runs,
        "worktreeUnavailableReason": "Choose a project before using worktree mode.",
    }))
}

pub(crate) fn gpui_automation_open_run_target(
    action: &str,
    request: &serde_json::Value,
    scope: &GpuiAutomationBoardScope,
    remote_target: Option<&GpuiRemoteGxserverRequestTarget>,
    remote_machine_id: Option<&str>,
) -> Result<(serde_json::Value, Option<GpuiAutomationBoardNavigation>), String> {
    let run_id = manage_request_string(request, "sessionId")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "No automation run id was supplied.".to_string())?;
    let state = gpui_automation_rpc_automation_state(
        remote_target,
        "/api/readAutomationState",
        &serde_json::Value::Object(gpui_automation_scope_params(scope)),
    )?;
    let run = state
        .get("runs")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .find(|run| run.get("id").and_then(serde_json::Value::as_str) == Some(run_id.as_str()))
        .cloned()
        .ok_or_else(|| "Automation run not found.".to_string())?;
    let run_project_id = run
        .get("projectId")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .or_else(|| scope.project_id.clone())
        .ok_or_else(|| "Automation run has no project.".to_string())?;
    let worktree_path = run
        .get("worktree")
        .and_then(|worktree| worktree.get("path"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    let navigation = if action == "automationOpenWorktree" {
        let worktree_path =
            worktree_path.ok_or_else(|| "Automation run has no linked worktree.".to_string())?;
        match gpui_find_gxserver_project_id_by_path(&worktree_path, remote_target)? {
            // macOS parity: focus the registered worktree project when it
            // exists, otherwise reveal a local checkout in Finder.
            Some(project_id) => {
                let focus_project_id = match remote_machine_id {
                    Some(machine_id) => gpui_remote_scoped_project_id(machine_id, &project_id),
                    None => project_id,
                };
                Some(GpuiAutomationBoardNavigation::FocusProject(
                    focus_project_id,
                ))
            }
            None if remote_machine_id.is_some() => {
                return Err(
                    "This worktree is on another computer and is not open as a project. Copy its path to open it there."
                        .to_string(),
                );
            }
            None => Some(GpuiAutomationBoardNavigation::RevealWorktreePath(
                worktree_path,
            )),
        }
    } else {
        let session_id = run
            .get("sessionId")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|session_id| !session_id.is_empty())
            .map(str::to_string)
            .ok_or_else(|| "Automation run has no linked session.".to_string())?;
        // Worktree/thread runs live in another project than the automation;
        // resolve the session's owning project like gxserver's own
        // `find_run_session_project_id` (worktree path match, else run project).
        let session_project_id = match &worktree_path {
            Some(path) => gpui_find_gxserver_project_id_by_path(path, remote_target)?
                .unwrap_or(run_project_id.clone()),
            None => run_project_id.clone(),
        };
        match remote_machine_id {
            Some(machine_id) => Some(GpuiAutomationBoardNavigation::FocusSession(
                ghostex_gx_core::SessionKey::remote(machine_id, &session_project_id, &session_id)
                    .to_sidebar_session_id(),
            )),
            None => gpui_combined_presentation_session_focus_id(&session_project_id, &session_id)
                .map(GpuiAutomationBoardNavigation::FocusSession),
        }
    };
    let mut mark_read_params = gpui_automation_scope_params(scope);
    mark_read_params.insert("runId".to_string(), serde_json::Value::String(run_id));
    let refreshed = gpui_automation_rpc_automation_state(
        remote_target,
        "/api/markAutomationRunRead",
        &serde_json::Value::Object(mark_read_params),
    )?;
    Ok((refreshed, navigation))
}
