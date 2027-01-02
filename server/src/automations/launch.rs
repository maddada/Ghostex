use std::{ffi::OsStr, path::Path, process::Command, time::Duration};

use chrono::Utc;
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use serde_json::{json, Map, Value};

use crate::{
    agents::{
        apply_created_session_identity, build_agent_resume_plan,
        create_agent_session_params_for_project, read_agent_settings,
    },
    domain::{DomainRepository, DomainStateError},
    zmx::{dispatch_zmx_lifecycle_endpoint, ZmxServerContext},
};

use super::*;

pub(super) enum DueRun {
    Launch,
    Overlap,
}

/// The run and the schedule advance must survive a restart together. Check the
/// original deadline under the same writer reservation as the active-run check:
/// an edit, pause, deletion or manual run may have overtaken the worker.
pub(super) fn queue_scheduled_run(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    due: &AutomationDefinitionRecord,
    action: DueRun,
) -> Result<(), DomainStateError> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(sql_error)?;
    let Some(fresh) = read_automation_by_id(db, &due.id)? else {
        return Ok(());
    };
    if !fresh.enabled
        || fresh.next_run_at != due.next_run_at
        || fresh.updated_at != due.updated_at
        || fresh.owner_bot_id.is_some()
        || fresh.precheck.is_some()
    {
        return Ok(());
    }
    update_automation_next_run_at(db, &fresh.project_id, &fresh.id)?;
    if matches!(action, DueRun::Overlap) {
        upsert_run(db, &skipped_run_record(db, &fresh)?)?;
        return tx.commit().map_err(sql_error);
    }
    record_and_launch(runtime, repository, db, &fresh, tx).map(|_| ())
}

pub(super) fn queue_automation_run(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    automation: &AutomationDefinitionRecord,
) -> Result<AutomationRunRecord, DomainStateError> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(sql_error)?;
    record_and_launch(runtime, repository, db, automation, tx)
}

fn record_and_launch(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    automation: &AutomationDefinitionRecord,
    tx: Transaction<'_>,
) -> Result<AutomationRunRecord, DomainStateError> {
    if has_active_run(db, &automation.id)? {
        let skipped = skipped_run_record(db, automation)?;
        upsert_run(db, &skipped)?;
        tx.commit().map_err(sql_error)?;
        return Ok(skipped);
    }
    let mut run = create_run_record(automation, "queued", None);
    // Claim before publication. Recovery must not fail a queued run while its
    // worktree is being prepared, or take over before the first prompt is sent.
    let watch = RunWatch::claim(&run.id).ok_or_else(|| internal_error("Run already claimed"))?;
    upsert_run(db, &run)?;
    tx.commit().map_err(sql_error)?;
    match launch_automation(runtime, repository, db, automation, &run) {
        Ok(launch) => {
            run.session_id = Some(launch.session_id.clone());
            run.status = "running".to_string();
            run.worktree = launch.worktree.unwrap_or_else(|| json!({}));
            run.updated_at = now_iso();
            upsert_run(db, &run)?;
            runtime.spawn_run_watcher(
                automation.project_id.clone(),
                watch,
                launch.session_project_id,
                launch.session_id,
                launch.pending_prompt,
            );
            Ok(run)
        }
        Err(error) => {
            run.completed_at = Some(now_iso());
            run.error_message = Some(error.message);
            run.is_unread = true;
            run.status = if error.code == "needsAttention" {
                "needs_attention".to_string()
            } else {
                "failed".to_string()
            };
            run.updated_at = now_iso();
            upsert_run(db, &run)?;
            runtime.routine_run_settled(&run.project_id, &run.id);
            Ok(run)
        }
    }
}

fn launch_automation(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    automation: &AutomationDefinitionRecord,
    run: &AutomationRunRecord,
) -> Result<AutomationLaunch, DomainStateError> {
    let execution_kind = automation
        .execution_mode
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("local");
    if let Some(bot_id) = automation.owner_bot_id.as_deref() {
        let prompt = build_automation_prompt(&automation.prompt);
        return launch_bot_automation(runtime, repository, db, automation, bot_id, &prompt);
    }
    let report_meta = launch_report_to_metadata(db, repository, automation);
    let report_prompt_title = match (&report_meta, execution_kind) {
        (Some((meta, title)), "thread") => {
            let same_session = automation
                .execution_mode
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                == meta.get("sessionId").and_then(Value::as_str);
            (!same_session).then_some(title.as_str())
        }
        (Some((_, title)), _) => Some(title.as_str()),
        (None, _) => None,
    };
    let prompt = build_automation_prompt_with_target(&automation.prompt, report_prompt_title);
    let meta_value = report_meta.as_ref().map(|(value, _)| value);
    match execution_kind {
        "thread" => launch_thread_automation(runtime, repository, db, automation, &prompt, run),
        "worktree" => launch_worktree_automation(
            runtime, repository, db, automation, &prompt, run, meta_value,
        ),
        _ => launch_local_automation(runtime, repository, db, automation, &prompt, meta_value),
    }
}

/// A GBot's routine runs as a chat of that GBot (gbots/routine_runs.rs), which queues the prompt
/// itself, so the watcher has nothing left to deliver.
fn launch_bot_automation(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    automation: &AutomationDefinitionRecord,
    bot_id: &str,
    prompt: &str,
) -> Result<AutomationLaunch, DomainStateError> {
    let app = runtime.app_state().ok_or_else(|| DomainStateError {
        code: "needsAttention",
        message: "Ghostex was still starting, so the routine's chat could not open.".to_string(),
    })?;
    let (session_project_id, session_id) = crate::gbots::start_routine_run(
        &app,
        db,
        repository,
        bot_id,
        &automation.id,
        &automation.name,
        prompt,
    )?;
    Ok(AutomationLaunch {
        pending_prompt: None,
        session_id,
        session_project_id,
        worktree: None,
    })
}

fn launch_local_automation(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    automation: &AutomationDefinitionRecord,
    prompt: &str,
    report_to_meta: Option<&Value>,
) -> Result<AutomationLaunch, DomainStateError> {
    let project = resolve_project_by_id(repository, &automation.project_id)?;
    let session = create_and_start_agent_session(
        runtime,
        repository,
        db,
        &project,
        automation,
        prompt,
        None,
        report_to_meta,
    )?;
    Ok(AutomationLaunch {
        pending_prompt: Some(startup_prompt(prompt)),
        session_id: required_value_text(&session, "sessionId")?,
        session_project_id: project.project_id,
        worktree: None,
    })
}

fn launch_worktree_automation(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    automation: &AutomationDefinitionRecord,
    prompt: &str,
    run: &AutomationRunRecord,
    report_to_meta: Option<&Value>,
) -> Result<AutomationLaunch, DomainStateError> {
    let source_project = resolve_project_by_id(repository, &automation.project_id)?;
    let (can_use_worktrees, reason) = worktree_availability(&source_project);
    if !can_use_worktrees {
        return Err(DomainStateError {
            code: "needsAttention",
            message: reason
                .unwrap_or_else(|| "Worktree mode is unavailable for this project.".to_string()),
        });
    }
    let target = create_worktree_for_run(&source_project, run)?;
    let mut params = Map::new();
    params.insert("path".to_string(), Value::String(target.path.clone()));
    params.insert("name".to_string(), Value::String(target.name.clone()));
    let worktree_project_value = repository.add_project_path(&params)?;
    let worktree_project = project_record_from_value(&worktree_project_value)?;
    if let Some(setup_command) = automation
        .execution_mode
        .get("setupCommand")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        run_setup_command(&target.path, setup_command)?;
    }
    let session = create_and_start_agent_session(
        runtime,
        repository,
        db,
        &worktree_project,
        automation,
        prompt,
        None,
        report_to_meta,
    )?;
    Ok(AutomationLaunch {
        pending_prompt: Some(startup_prompt(prompt)),
        session_id: required_value_text(&session, "sessionId")?,
        session_project_id: worktree_project.project_id,
        worktree: Some(json!({
            "branch": target.branch,
            "path": target.path,
            "sourcePath": source_project.path,
        })),
    })
}

fn launch_thread_automation(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    automation: &AutomationDefinitionRecord,
    prompt: &str,
    run: &AutomationRunRecord,
) -> Result<AutomationLaunch, DomainStateError> {
    if let Some(expires_at) = automation
        .execution_mode
        .get("expiresAt")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        if chrono::DateTime::parse_from_rfc3339(expires_at)
            .map(|date| date.timestamp_millis() <= Utc::now().timestamp_millis())
            .unwrap_or(false)
        {
            return Err(DomainStateError {
                code: "needsAttention",
                message: "Thread automation expired.".to_string(),
            });
        }
    }
    let session_id_hint = automation
        .execution_mode
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let agent_session_id = automation
        .execution_mode
        .get("agentSessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if let Some(agent_session_id) = agent_session_id {
        if let Some((session_project_id, session_id)) = resolve_agent_thread_session(
            repository,
            &automation.project_id,
            session_id_hint,
            &automation.agent_id,
            agent_session_id,
        )? {
            return Ok(AutomationLaunch {
                pending_prompt: Some(thread_prompt(prompt)),
                session_id,
                session_project_id,
                worktree: Some(json!({ "sourceRunId": run.id })),
            });
        }

        let project = resolve_project_by_id(repository, &automation.project_id)?;
        let session = create_and_start_agent_session(
            runtime,
            repository,
            db,
            &project,
            automation,
            prompt,
            Some(agent_session_id),
            None,
        )?;
        return Ok(AutomationLaunch {
            pending_prompt: Some(startup_prompt(prompt)),
            session_id: required_value_text(&session, "sessionId")?,
            session_project_id: project.project_id,
            worktree: Some(json!({ "sourceRunId": run.id })),
        });
    }

    let session_id_hint = session_id_hint.ok_or_else(|| {
        DomainStateError::bad_request("Thread automation requires sessionId or agentSessionId.")
    })?;
    let (session_project_id, session_id) =
        resolve_thread_session(repository, &automation.project_id, session_id_hint)?;
    Ok(AutomationLaunch {
        pending_prompt: Some(thread_prompt(prompt)),
        session_id,
        session_project_id,
        worktree: Some(json!({ "sourceRunId": run.id })),
    })
}

/// A new session's first prompt, held by the chat queue until the agent's input box is up.
fn startup_prompt(prompt: &str) -> PendingPrompt {
    PendingPrompt {
        text: prompt.to_string(),
        startup_send: true,
    }
}

/// A thread run's prompt into a session that already exists: it waits in the session's chat
/// queue until the agent is free, like a chat message sent while the agent works.
fn thread_prompt(prompt: &str) -> PendingPrompt {
    PendingPrompt {
        text: prompt.to_string(),
        startup_send: false,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_and_start_agent_session(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    project: &ProjectRecord,
    automation: &AutomationDefinitionRecord,
    prompt: &str,
    resume_agent_session_id: Option<&str>,
    report_to_meta: Option<&Value>,
) -> Result<Value, DomainStateError> {
    let title = format!("Automation: {}", automation.name);
    create_and_start_titled_agent_session(
        runtime,
        repository,
        db,
        project,
        automation,
        prompt,
        resume_agent_session_id,
        &title,
        report_to_meta,
    )
}

/// [`create_and_start_agent_session`] with the new session's title chosen by the caller (a
/// reminder resumes its closed session under that session's own title).
#[allow(clippy::too_many_arguments)]
pub(super) fn create_and_start_titled_agent_session(
    runtime: &AutomationRuntime,
    repository: &DomainRepository<'_>,
    db: &Connection,
    project: &ProjectRecord,
    automation: &AutomationDefinitionRecord,
    prompt: &str,
    resume_agent_session_id: Option<&str>,
    title: &str,
    report_to_meta: Option<&Value>,
) -> Result<Value, DomainStateError> {
    let mut params = Map::new();
    params.insert(
        "agentId".to_string(),
        Value::String(automation.agent_id.clone()),
    );
    params.insert(
        "projectId".to_string(),
        Value::String(project.project_id.clone()),
    );
    params.insert(
        "surface".to_string(),
        Value::String("workspace".to_string()),
    );
    params.insert("title".to_string(), Value::String(title.to_string()));
    let mut runtime_settings = json!({ "firstUserMessage": prompt });
    if let Some(agent_session_id) = resume_agent_session_id {
        runtime_settings["agentSessionId"] = Value::String(agent_session_id.to_string());
    }
    if let Some(report_to_meta) = report_to_meta {
        runtime_settings[AUTOMATION_REPORTS_TO_KEY] = report_to_meta.clone();
    }
    params.insert("runtimeSettings".to_string(), runtime_settings);
    params.insert("requireLaunchCommand".to_string(), Value::Bool(true));
    // CDXC:Automations 2026-11-18 WHY: GitHub #662: a run's session starts on the automation's
    // model and effort through the same create parameters `ghostex create-agent --model/--effort`
    // sends, so they are launch flags for this session only and never change the agent's default.
    for (key, value) in [
        ("agentModel", &automation.model),
        ("agentEffort", &automation.effort),
    ] {
        if let Some(value) = value {
            params.insert(key.to_string(), Value::String(value.clone()));
        }
    }
    if automation.model.is_some() {
        params.insert(
            crate::agent_model_follow::SAVED_PICK_PARAM.to_string(),
            Value::Bool(true),
        );
    }
    let project_value = repository
        .get_project(&project.project_id)?
        .ok_or_else(|| DomainStateError::not_found("Automation project not found."))?;
    let agent_settings = read_agent_settings(db)?;
    let mut create_params = create_agent_session_params_for_project(db, &project_value, &params)?;
    if resume_agent_session_id.is_some() {
        apply_resume_launch_plan(&project_value, &mut create_params, &agent_settings)?;
    }
    let created = repository.create_session(&create_params, false)?;
    let session = apply_created_session_identity(repository, &created, &create_params)?;
    let project_id = required_value_text(&session, "projectId")?;
    let session_id = required_value_text(&session, "sessionId")?;
    let mut start_params = Map::new();
    start_params.insert("projectId".to_string(), Value::String(project_id));
    start_params.insert("sessionId".to_string(), Value::String(session_id));
    let context = ZmxServerContext {
        auth_token_file: runtime.auth_token_file.clone(),
        base_url: runtime.base_url.clone(),
    };
    dispatch_zmx_lifecycle_endpoint(
        repository,
        "/api/startSessionProvider",
        &start_params,
        &context,
        &agent_settings,
    )
    .map_err(zmx_error)?;
    if resume_agent_session_id.is_none() {
        crate::session_chat_opencode::queue_start_model(db, &project_value, &session);
    }
    Ok(session)
}

fn apply_resume_launch_plan(
    project: &Value,
    create_params: &mut Map<String, Value>,
    agent_settings: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let resume_plan = build_agent_resume_plan(
        project,
        &Value::Object(create_params.clone()),
        agent_settings,
    );
    let startup_text = resume_plan
        .get("startupText")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            DomainStateError::bad_request(
                "The selected agent conversation does not support exact resume.",
            )
        })?
        .to_string();
    let primary_command = resume_plan
        .get("primaryCommand")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            DomainStateError::bad_request(
                "The selected agent conversation does not have a resume command.",
            )
        })?
        .to_string();

    let mut launch_settings = create_params
        .get("launchSettings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut agent_launch_plan = launch_settings
        .get("agentLaunchPlan")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    agent_launch_plan.insert(
        "agentCommand".to_string(),
        resume_plan
            .get("baseCommand")
            .cloned()
            .unwrap_or(Value::Null),
    );
    agent_launch_plan.insert("command".to_string(), Value::String(primary_command));
    agent_launch_plan.insert(
        "startupText".to_string(),
        Value::String(startup_text.clone()),
    );
    agent_launch_plan.insert(
        "startupTextDisposition".to_string(),
        Value::String("queueAfterTerminalReady".to_string()),
    );
    launch_settings.insert(
        "agentLaunchPlan".to_string(),
        Value::Object(agent_launch_plan),
    );
    let mut runtime_relevant = launch_settings
        .get("runtimeRelevant")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    runtime_relevant.insert("queueProviderStartupText".to_string(), Value::Bool(true));
    launch_settings.insert(
        "runtimeRelevant".to_string(),
        Value::Object(runtime_relevant),
    );
    create_params.insert("launchSettings".to_string(), Value::Object(launch_settings));
    if let Some(runtime_settings) = create_params
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        runtime_settings.insert("startupText".to_string(), Value::String(startup_text));
    }
    Ok(())
}

struct WorktreeTarget {
    branch: String,
    name: String,
    path: String,
}

fn create_worktree_for_run(
    source_project: &ProjectRecord,
    run: &AutomationRunRecord,
) -> Result<WorktreeTarget, DomainStateError> {
    let source_path = Path::new(&source_project.path);
    let parent = source_path
        .parent()
        .ok_or_else(|| DomainStateError::bad_request("Project path has no parent directory."))?;
    let slug = slugify(&run.id);
    let name = format!("{}-automation-{slug}", source_project.name);
    let path = parent.join(&name);
    let branch = format!("ghostex/automation/{slug}");
    let command = crate::platform::git_program::git_command(
        source_path,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-b"),
            OsStr::new(&branch),
            path.as_os_str(),
            OsStr::new("HEAD"),
        ],
    );
    let output = run_within(
        command,
        WORKTREE_TIMEOUT,
        "Creating the automation's worktree",
    )?;
    if !output.status.success() {
        return Err(DomainStateError {
            code: "needsAttention",
            message: "Could not create automation worktree.".to_string(),
        });
    }
    Ok(WorktreeTarget {
        branch,
        name,
        path: path.to_string_lossy().to_string(),
    })
}

/// The most a worktree setup command (`npm install`) may take.
const SETUP_COMMAND_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// The most `git worktree add` or `remove` may take, its hooks included.
const WORKTREE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Runs one step of an automation's launch or archive within `timeout`, ending it and everything
/// it started after that.
///
/// CDXC:Automations 2026-12-24 WHY:
/// Launches run inside the one scheduler loop, and these steps had no time limit. A setup command that never ended, or that left a server running (`npm run dev &`), stopped every automation, routine and reminder until gxserver restarted.
fn run_within(
    command: Command,
    timeout: Duration,
    what: &str,
) -> Result<crate::platform::process::RunOutput, DomainStateError> {
    use crate::platform::process::{run_bounded, Keep, RunLimits, Unfinished};
    let keep = Keep::Tail(64 * 1024);
    let limits = RunLimits {
        timeout,
        stdin: None,
        stdout: keep,
        stderr: keep,
    };
    run_bounded(command, limits).map_err(|unfinished| match unfinished {
        Unfinished::Start(error) => internal_error(error),
        Unfinished::TimedOut(_) | Unfinished::TooLarge(_) => DomainStateError {
            code: "needsAttention",
            message: format!(
                "{what} took longer than {} minutes and was stopped.",
                timeout.as_secs() / 60
            ),
        },
    })
}

fn run_setup_command(cwd: &str, command: &str) -> Result<(), DomainStateError> {
    let mut shell = Command::new("/bin/zsh");
    // Nothing reads what it prints, so it prints nowhere: a server it leaves running then holds no
    // pipe open, and the launch goes on as soon as the command itself ends.
    shell
        .current_dir(cwd)
        .arg("-lc")
        .arg(format!("exec >/dev/null 2>&1\n{command}"));
    let output = run_within(
        shell,
        SETUP_COMMAND_TIMEOUT,
        "The automation's worktree setup command",
    )?;
    if !output.status.success() {
        return Err(DomainStateError {
            code: "needsAttention",
            message: "Automation worktree setup command failed.".to_string(),
        });
    }
    Ok(())
}

pub(super) fn archive_run(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project: &ProjectRecord,
    run_id: &str,
    remove_worktree: bool,
) -> Result<(), DomainStateError> {
    let run = read_run(db, &project.project_id, run_id)?;
    if is_active_status(&run.status) {
        return Err(DomainStateError::bad_request(
            "Active automation runs cannot be archived.",
        ));
    }
    if remove_worktree {
        if let Some(path) = run.worktree.get("path").and_then(Value::as_str) {
            let source = run
                .worktree
                .get("sourcePath")
                .and_then(Value::as_str)
                .unwrap_or(&project.path);
            let command = crate::platform::git_program::git_command(
                Path::new(source),
                &["worktree", "remove", "--force", path],
            );
            run_within(
                command,
                WORKTREE_TIMEOUT,
                "Removing the automation's worktree",
            )?;
            if let Some(worktree_project) = find_project_by_path(repository, path)? {
                let _ = repository.remove_project(&worktree_project.project_id)?;
            }
        }
    }
    db.execute(
        r#"
        UPDATE automation_runs
        SET isArchived = 1, isUnread = 0, updatedAt = ?3
        WHERE projectId = ?1 AND runId = ?2
        "#,
        params![project.project_id, run_id, now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

/*
CDXC:Automations 2026-07-30:
This text is typed into the session, so it is echoed into the same scrollback the
run watcher scans. Two constraints therefore apply at once, and they pull against
each other.

The instructions must never contain a parseable `AUTOMATION_RESULT: <status>`
line, or the echo reports the run's own result before the agent has finished.

They must also leave no doubt about what follows the colon. An earlier revision
satisfied the first constraint with prose right after the marker ("...starts with
AUTOMATION_RESULT: completed by exactly one of these three words..."), and agents
intermittently copied that prose into their answer, emitting
`AUTOMATION_RESULT: completed no_findings`. That parses as nothing, so the run
died at the watcher timeout -- the very failure this module was fixed to remove.

A placeholder template satisfies both: `<status>` is not a valid status, so the
echo cannot parse, while the line still shows the exact shape the agent must
produce.
*/
pub(super) fn build_automation_prompt(prompt: &str) -> String {
    build_automation_prompt_with_target(prompt, None)
}

pub(super) fn build_automation_prompt_with_target(
    prompt: &str,
    report_to_title: Option<&str>,
) -> String {
    let base = format!(
        "{}\n\nWhen this automation finishes, end your final message with a line in exactly this form:\n\nAUTOMATION_RESULT: <status>\n\nReplace <status> with exactly one of these three words and nothing else: findings, no_findings, needs_attention. Put a short summary on the lines after that line.",
        prompt.trim()
    );
    let Some(title) = report_to_title.map(str::trim).filter(|t| !t.is_empty()) else {
        return base;
    };
    format!(
        "{base}\n\nThis automation reports to \"{title}\". If you need a decision from the user, run `ghostex needs-you add \"<short question>\" --detail \"<context>\" --answer \"<choice>\" --recommended \"<choice>\"` (or publish a Live page with `ghostex show <file.html>`), never write plain-text \"Q1\" questions in prose. Your summary is delivered automatically when the result is findings or needs_attention; pick no_findings to stay silent."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_chat_queue_runtime::ghostex_mark_check::shows;

    #[test]
    fn a_chat_shows_only_the_users_prompt() {
        for target in [None, Some("Ghostex PM")] {
            shows(
                &build_automation_prompt_with_target("Check the nightly build.", target),
                "Check the nightly build.",
            );
        }
    }
}
