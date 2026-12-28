use rusqlite::Connection;
use serde_json::{json, Value};

use crate::{
    agents::read_agent_settings,
    domain::{read_domain_rpc_params, DomainRepository, DomainStateError},
    sidebar_hud::read_sidebar_hud,
    storage::open_gxserver_database,
};

use super::*;

pub async fn handle_automation_endpoint(
    runtime: &AutomationRuntime,
    endpoint_path: &str,
    body: &Value,
    caller: &crate::security::Principal,
) -> Result<Value, DomainStateError> {
    let runtime = runtime.clone();
    let endpoint_path = endpoint_path.to_string();
    let body = body.clone();
    let caller = caller.clone();
    crate::server::blocking_section(move || {
        let params = read_domain_rpc_params(&body)?;
        let db = open_gxserver_database(&runtime.paths).map_err(internal_error)?;
        let repository = DomainRepository::new(&db, runtime.server_id.as_str());
        let answer = automation_endpoint_answer(
            &runtime,
            &endpoint_path,
            &params,
            &db,
            &repository,
            &caller,
        );
        if matches!(
            endpoint_path.as_str(),
            "/api/saveAutomation" | "/api/deleteAutomation" | "/api/setAutomationEnabled"
        ) {
            let _ = refresh_event_listeners(&db);
        }
        answer
    })
    .await
}

fn automation_endpoint_answer(
    runtime: &AutomationRuntime,
    endpoint_path: &str,
    params: &serde_json::Map<String, Value>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    caller: &crate::security::Principal,
) -> Result<Value, DomainStateError> {
    let active_only = params.get("activeTargetsOnly") == Some(&Value::Bool(true));
    match endpoint_path {
        "/api/readAutomationState"
            if params.get("overview").and_then(Value::as_bool) == Some(true) =>
        {
            repository.try_with_project_metadata(|projects| {
                let gbots = params.get("includeGBots").and_then(Value::as_bool) == Some(true);
                let mut states = Vec::new();
                for row in projects {
                    if row["projectId"] == "quick-automations"
                        || row["isRecentProject"] == true
                        || row["visibility"] == "hidden"
                        || row["systemKind"] == "remoteAttachCarrier"
                        || (!gbots && row["launchSettings"]["gbotsBotId"].is_string())
                        || row["path"]
                            .as_str()
                            .is_none_or(|path| path.trim().is_empty())
                    {
                        continue;
                    }
                    let project = project_record_from_value(row)?;
                    let mut state = project_automation_rows(repository, db, &project)?;
                    if states.is_empty() {
                        add_automation_options(&mut state, projects, db, &project, true)?;
                    }
                    states.push(state);
                }
                Ok(json!({"automationState":{"projectStates":states}}))
            })
        }
        "/api/readAutomationState" => {
            let project = resolve_automation_project(&repository, &params)?;
            read_project_automation_state(&repository, &db, &project, active_only)
                .map(|state| json!({ "automationState": state }))
        }
        "/api/saveAutomation" => {
            let project = resolve_automation_project(&repository, &params)?;
            let (mut automation, explicit_report_to) =
                normalize_definition_payload(&project, &params, caller)?;
            if automation.model.is_some() || automation.effort.is_some() {
                let project_value = repository
                    .get_project(&automation.project_id)?
                    .ok_or_else(|| DomainStateError::not_found("Automation project not found."))?;
                crate::agents::check_requested_agent_model(
                    &db,
                    &project_value,
                    &automation.agent_id,
                    automation.model.as_deref(),
                    automation.effort.as_deref(),
                )?;
            }
            // Probe target folders before taking SQLite's writer reservation.
            let stored = resolve_project_by_id(repository, &automation.project_id)?;
            let mut options = json!({});
            repository.try_with_project_metadata(|projects| {
                add_automation_options(&mut options, projects, db, &stored, active_only)
            })?;
            let tx =
                rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
                    .map_err(crate::domain::sql_error)?;
            let existing = read_automation_by_id(&db, &automation.id)?;
            automation.report_to = resolve_report_to_on_save(
                &db,
                &repository,
                &automation.project_id,
                existing.is_some(),
                existing.as_ref().and_then(|item| item.report_to.as_ref()),
                explicit_report_to,
                caller,
            );
            upsert_automation(&db, &automation)?;
            let mut state = project_automation_rows(repository, db, &stored)?;
            if let (Some(state), Value::Object(options)) = (state.as_object_mut(), options) {
                state.extend(options);
            }
            tx.commit().map_err(crate::domain::sql_error)?;
            Ok(json!({"automationState": state}))
        }
        "/api/deleteAutomation" => {
            let project = resolve_automation_project(&repository, &params)?;
            let automation_id = read_param_text(&params, "automationId")
                .or_else(|| read_param_text(&params, "sessionId"))
                .ok_or_else(|| DomainStateError::bad_request("automationId is required."))?;
            delete_automation(&db, &project, &automation_id)?;
            read_project_automation_state(&repository, &db, &project, active_only)
                .map(|state| json!({ "automationState": state }))
        }
        "/api/setAutomationEnabled" => {
            let project = resolve_automation_project(&repository, &params)?;
            let automation_id = read_param_text(&params, "automationId")
                .or_else(|| read_param_text(&params, "sessionId"))
                .ok_or_else(|| DomainStateError::bad_request("automationId is required."))?;
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| DomainStateError::bad_request("enabled is required."))?;
            set_automation_enabled(&db, &project, &automation_id, enabled)?;
            read_project_automation_state(&repository, &db, &project, active_only)
                .map(|state| json!({ "automationState": state }))
        }
        "/api/runAutomationNow" => {
            let project = resolve_automation_project(&repository, &params)?;
            let automation_id = read_param_text(&params, "automationId")
                .or_else(|| read_param_text(&params, "sessionId"))
                .ok_or_else(|| DomainStateError::bad_request("automationId is required."))?;
            let automation = read_automation(&db, &project, &automation_id)?;
            let _ = queue_automation_run(runtime, &repository, &db, &automation)?;
            // Run now on a paused automation runs it once and leaves it paused (issue #1460).
            if automation.enabled {
                update_automation_next_run_at(&db, &automation.project_id, &automation.id)?;
            }
            read_project_automation_state(&repository, &db, &project, active_only)
                .map(|state| json!({ "automationState": state }))
        }
        "/api/archiveAutomationRun" => {
            let project = resolve_automation_project(&repository, &params)?;
            let run_id = read_param_text(&params, "runId")
                .or_else(|| read_param_text(&params, "sessionId"))
                .ok_or_else(|| DomainStateError::bad_request("runId is required."))?;
            archive_run(
                &db,
                &repository,
                &project,
                &run_id,
                params.get("removeWorktree").and_then(Value::as_bool) == Some(true),
            )?;
            read_project_automation_state(&repository, &db, &project, active_only)
                .map(|state| json!({ "automationState": state }))
        }
        "/api/markAutomationRunRead" => {
            let project = resolve_automation_project(&repository, &params)?;
            let run_id = read_param_text(&params, "runId")
                .or_else(|| read_param_text(&params, "sessionId"))
                .ok_or_else(|| DomainStateError::bad_request("runId is required."))?;
            patch_run_read(&db, &project.project_id, &run_id)?;
            read_project_automation_state(&repository, &db, &project, active_only)
                .map(|state| json!({ "automationState": state }))
        }
        // The Automations page's Cancel on a reminder: answers with the page's new state.
        "/api/cancelAgentReminder" => {
            let project = resolve_automation_project(&repository, &params)?;
            let reminder_id = read_param_text(&params, "reminderId")
                .or_else(|| read_param_text(&params, "automationId"))
                .or_else(|| read_param_text(&params, "sessionId"))
                .ok_or_else(|| DomainStateError::bad_request("reminderId is required."))?;
            cancel_reminder(&db, &reminder_id)?;
            read_project_automation_state(&repository, &db, &project, active_only)
                .map(|state| json!({ "automationState": state }))
        }
        // `ghostex reminder add|list|cancel`, for the session the agent runs in.
        "/api/agentReminders" => handle_agent_reminders(&repository, &db, &params),
        // `ghostex automation-fire`: a script, CI step or agent on this computer fires a trigger.
        "/api/fireAutomationEvent" => fire_signal(&db, &params),
        _ => Err(DomainStateError::not_found(format!(
            "{endpoint_path} is not a gxserver automation endpoint."
        ))),
    }
}

#[derive(Clone)]
pub(super) struct ProjectRecord {
    pub(super) name: String,
    pub(super) path: String,
    pub(super) project_id: String,
}

fn read_project_automation_state(
    repository: &DomainRepository<'_>,
    db: &Connection,
    project: &ProjectRecord,
    active_only: bool,
) -> Result<Value, DomainStateError> {
    let mut state = project_automation_rows(repository, db, project)?;
    repository.try_with_project_metadata(|projects| {
        add_automation_options(&mut state, projects, db, project, active_only)
    })?;
    Ok(state)
}

fn add_automation_options(
    state: &mut Value,
    projects: &[Value],
    db: &Connection,
    project: &ProjectRecord,
    active_only: bool,
) -> Result<(), DomainStateError> {
    let hud = read_sidebar_hud(projects, Some(&project.project_id));
    state["agents"] = hud_agents_to_automation_agents(&hud);
    let settings = read_agent_settings(db)?;
    state["defaultAgentId"] = json!(settings
        .get("defaultPromptAgentId")
        .and_then(Value::as_str)
        .unwrap_or(crate::agents::DEFAULT_PROMPT_AGENT_ID));
    state["projects"] = read_automation_target_projects(projects, active_only)?;
    let worktree = worktree_availability(project);
    state["projectCanUseWorktrees"] = json!(worktree.0);
    state["worktreeUnavailableReason"] = json!(worktree.1);
    Ok(())
}

fn project_automation_rows(
    repository: &DomainRepository<'_>,
    db: &Connection,
    project: &ProjectRecord,
) -> Result<Value, DomainStateError> {
    let (default_report_to, default_report_to_source, report_to_options) =
        report_to_state_fields(db, repository, &project.project_id);
    Ok(json!({
        "automations": automations_to_value(read_automations_for_project(db, &project.project_id)?),
        "defaultReportTo": default_report_to,
        "defaultReportToSource": default_report_to_source,
        "projectId": project.project_id,
        "projectName": project.name,
        "projectPath": project.path,
        "reminders": reminders_to_value(&read_reminders_for_project(db, &project.project_id)?),
        "reportToOptions": report_to_options,
        "runs": runs_to_value(read_runs_for_project(db, &project.project_id)?),
    }))
}

fn handle_agent_reminders(
    repository: &DomainRepository<'_>,
    db: &Connection,
    params: &serde_json::Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let op = read_param_text(params, "op").unwrap_or_else(|| "list".to_string());
    if op == "cancel" {
        let reference = read_param_text(params, "reminder").ok_or_else(|| {
            DomainStateError::bad_request("Name the reminder to cancel, like R3.")
        })?;
        let reminder = cancel_reminder(db, &reference)?;
        return Ok(json!({ "reminder": reminder.to_value() }));
    }
    let project_id = read_param_text(params, "projectId")
        .ok_or_else(|| DomainStateError::bad_request("projectId is required."))?;
    let session_id = read_param_text(params, "sessionId")
        .ok_or_else(|| DomainStateError::bad_request("sessionId is required."))?;
    match op.as_str() {
        "add" => {
            let due = parse_reminder_due(
                read_param_text(params, "at").as_deref(),
                read_param_text(params, "in").as_deref(),
                chrono::Local::now(),
            )?;
            let message = read_param_text(params, "message").unwrap_or_default();
            let reminder = add_reminder(db, repository, &project_id, &session_id, &message, due)?;
            Ok(json!({ "reminder": reminder.to_value() }))
        }
        "list" => {
            let all = params.get("all").and_then(Value::as_bool) == Some(true);
            let reminders = read_reminders_for_session(db, &project_id, &session_id, all)?;
            Ok(json!({ "reminders": reminders_to_value(&reminders) }))
        }
        other => Err(DomainStateError::bad_request(format!(
            "Unknown reminder op \"{other}\"."
        ))),
    }
}
