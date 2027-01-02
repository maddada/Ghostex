//! `/api/readSessionDetails` and `/api/stopSessionBackgroundTask`.

use std::path::PathBuf;
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::server::{
    domain_error_response, read_runtime_text, routed_json, AppState, RoutedResponse,
};
use crate::storage::open_gxserver_database;

use super::async_cache::{current_revision, wait_for_revision_change, SectionLoad};
use super::probe::{ProbeMode, ProbeSnapshot, ProbeTarget};
use super::scan::TranscriptFacts;

/// Maximum time a progressive `afterRevision` request waits for any background section to finish.
const PROGRESSIVE_WAIT_CAP: Duration = Duration::from_millis(1500);

fn failure(code: &'static str, message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code,
        message: message.into(),
    }
}

fn text_param(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn read_session(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<(Value, Option<Value>), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| {
        failure(
            "internalError",
            format!("SQLite gxserver state error: {error}"),
        )
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| failure("notFound", "The session no longer exists."))?;
    let project = repository.get_project(project_id)?;
    Ok((session, project))
}

/// `/api/readSessionDetails`: everything the Session details panel shows for one session.
/// `breakdown` is `"auto"` (the panel's own reads) or `"refresh"` (its refresh button).
/// `progressive` (`true`) returns cached/instant sections immediately (never blocking one section
/// on another) with `pendingSections` and `revision`; passing `afterRevision` waits up to
/// [`PROGRESSIVE_WAIT_CAP`] for any pending background section to finish before responding.
pub(crate) async fn handle_read_session_details_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let outcome = async {
        let params = read_domain_rpc_params(body)?;
        let (project_id, session_id) = (
            text_param(&params, "projectId"),
            text_param(&params, "sessionId"),
        );
        if project_id.is_empty() || session_id.is_empty() {
            return Err(failure(
                "invalidParams",
                "readSessionDetails requires projectId and sessionId.",
            ));
        }
        let mode = match text_param(&params, "breakdown").as_str() {
            "refresh" => ProbeMode::Refresh,
            _ => ProbeMode::Auto,
        };
        let progressive = params
            .get("progressive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let after_revision = params.get("afterRevision").and_then(Value::as_u64);
        if progressive {
            if let Some(after) = after_revision {
                wait_for_revision_change(after, PROGRESSIVE_WAIT_CAP).await;
            }
        }
        let state = state.clone();
        tokio::task::spawn_blocking(move || {
            let mut result = read_details(&state, &project_id, &session_id, mode, progressive)?;
            crate::kept_commands::add_to_details(&mut result, &project_id, &session_id);
            // The Related card's earlier agents (session_handovers.rs `handed_over_from`).
            if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
                result["handedOverFrom"] = json!(crate::session_handovers::handed_over_from(
                    &db,
                    state.metadata.server_id.as_str(),
                    &project_id,
                    &session_id,
                ));
            }
            Ok(result)
        })
        .await
        .map_err(|error| failure("internalError", error.to_string()))?
    }
    .await;
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

fn read_details(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    mode: ProbeMode,
    progressive: bool,
) -> Result<Value, DomainStateError> {
    let (session, project) = read_session(state, project_id, session_id)?;
    let agent = crate::session_chat_follower::session_chat_display_agent_for_session(&session);
    let claude = agent.as_deref() == Some("claude");
    let folder = crate::session_git_status::effective_session_git_cwd(&session, project.as_ref());
    let home = state.paths.home_dir.clone();
    let mut environment = super::environment::read_environment(
        &session,
        project.as_ref(),
        folder.as_deref(),
        &home,
        agent.as_deref(),
    );
    let is_local_active = crate::agentbox::session_agentbox(&session).is_none()
        && !super::agents::session_is_inactive(&session);
    let zmx_name = is_local_active
        .then(|| crate::zmx::provider_zmx_session_name(&session).ok())
        .flatten();

    if progressive {
        return read_details_progressive(
            state,
            project_id,
            session_id,
            &session,
            agent,
            claude,
            folder,
            home,
            environment,
            zmx_name,
            mode,
        );
    }

    // Legacy / CLI callers: run RAM, Changes and agent/Claude sections in parallel so total
    // latency is max(probes) rather than sum(probes).
    let (memory_bytes, changes, agent_or_claude) = std::thread::scope(|scope| {
        let mem_handle = scope.spawn(|| {
            zmx_name
                .as_deref()
                .and_then(super::memory::read_session_memory_bytes)
        });
        let changes_handle =
            scope.spawn(|| folder.as_deref().and_then(super::changes::read_changes));
        let body_handle = scope.spawn(|| -> Result<Value, DomainStateError> {
            let mut extra = json!({});
            if !claude {
                let mut ignored_pending = Vec::new();
                super::agents::read_agent_details(
                    state,
                    project_id,
                    session_id,
                    &session,
                    folder.as_deref(),
                    agent.as_deref().unwrap_or_default(),
                    false,
                    &mut extra,
                    &mut ignored_pending,
                );
                return Ok(extra);
            }
            read_claude_sections(
                state,
                project_id,
                session_id,
                &session,
                folder.as_deref(),
                &home,
                mode,
                false,
                &mut extra,
                &mut Vec::new(),
            )?;
            Ok(extra)
        });
        (
            mem_handle.join().ok().flatten(),
            changes_handle.join().ok().flatten(),
            body_handle.join().unwrap_or_else(|_| {
                Err(failure("internalError", "session details worker panicked"))
            }),
        )
    });
    if is_local_active {
        environment["memoryBytes"] = json!(memory_bytes);
    }
    let mut result = json!({
        "agent": agent,
        "supported": claude,
        "environment": environment,
        "changes": changes,
        "updatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    });
    if let Value::Object(extra_map) = agent_or_claude? {
        if let Some(target) = result.as_object_mut() {
            for (k, v) in extra_map {
                target.insert(k, v);
            }
        }
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn read_details_progressive(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    session: &Value,
    agent: Option<String>,
    claude: bool,
    folder: Option<String>,
    home: PathBuf,
    mut environment: Value,
    zmx_name: Option<String>,
    mode: ProbeMode,
) -> Result<Value, DomainStateError> {
    let mut pending: Vec<&'static str> = Vec::new();
    if let Some(name) = zmx_name.as_deref() {
        environment["memoryBytes"] =
            json!(super::memory::read_session_memory_bytes_progressive(name));
    }
    let changes = match folder.as_deref() {
        Some(folder) => match super::changes::read_changes_progressive(folder) {
            SectionLoad::Ready(value) => value,
            SectionLoad::Pending => {
                pending.push("changes");
                None
            }
        },
        None => None,
    };
    let mut result = json!({
        "agent": agent,
        "supported": claude,
        "environment": environment,
        "changes": changes,
        "updatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    });
    if !claude {
        super::agents::read_agent_details(
            state,
            project_id,
            session_id,
            session,
            folder.as_deref(),
            agent.as_deref().unwrap_or_default(),
            true,
            &mut result,
            &mut pending,
        );
    } else {
        read_claude_sections(
            state,
            project_id,
            session_id,
            session,
            folder.as_deref(),
            &home,
            mode,
            true,
            &mut result,
            &mut pending,
        )?;
    }
    result["revision"] = json!(current_revision());
    result["pendingSections"] = json!(pending);
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn read_claude_sections(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    session: &Value,
    folder: Option<&str>,
    home: &std::path::Path,
    mode: ProbeMode,
    progressive: bool,
    result: &mut Value,
    pending: &mut Vec<&'static str>,
) -> Result<(), DomainStateError> {
    let resolution = crate::session_chat_read::resolve_session_chat_read_state(
        state, project_id, session_id, None,
    )?;
    let (_, transcript) = resolution.transcript();
    let transcript = transcript.map(PathBuf::from);
    let facts: Option<std::sync::Arc<TranscriptFacts>> = transcript
        .as_deref()
        .and_then(|path| super::scan::scan_claude_transcript(path).ok());
    let transcript_len = transcript
        .as_deref()
        .and_then(|path| std::fs::metadata(path).ok())
        .map_or(0, |metadata| metadata.len());
    let agent_session_id = read_runtime_text(session, "agentSessionId");
    let hook_state =
        crate::agent_hooks::config::HookPaths::from_paths(&state.paths).hook_state_directory;
    let statusline = agent_session_id.as_deref().and_then(|id| {
        crate::agent_hooks::statusline::read_claude_statusline_payload(&hook_state, id)
    });
    let payload = statusline.as_ref().map(|stored| &stored.payload);
    let live = payload
        .and_then(|payload| payload.get("context_window"))
        .map(|window| {
            // Not measured since Claude started or compacted: no size yet, not 0.
            let measured = crate::session_chat_options::claude_context_measured(Some(window));
            let used = |key: &str| {
                if measured {
                    window[key].clone()
                } else {
                    Value::Null
                }
            };
            json!({
                "usedTokens": used("total_input_tokens"),
                "windowSize": window["context_window_size"],
                "usedPercentage": used("used_percentage"),
                "updatedAt": statusline.as_ref().map(|stored| stored.updated_at.clone()),
            })
        });
    let model = payload
        .and_then(|payload| payload.get("model"))
        .and_then(|model| model.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let cwd = payload
        .and_then(|payload| {
            payload.get("cwd").or_else(|| {
                payload
                    .get("workspace")
                    .and_then(|workspace| workspace.get("current_dir"))
            })
        })
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| folder.map(PathBuf::from));
    let probe = match agent_session_id.clone() {
        Some(agent_session_id) => super::probe::request(
            ProbeTarget {
                agent_session_id,
                cwd,
                zmx_name: crate::zmx::provider_zmx_session_name(session).ok(),
                model: model.clone(),
                transcript_len,
                resumable: facts
                    .as_ref()
                    .is_some_and(|facts| facts.conversation_started),
                working: resolution.working(),
                home: home.to_path_buf(),
            },
            mode,
        ),
        None => ProbeSnapshot::default(),
    };
    let (connectors, connectors_pending) = if progressive {
        super::connectors::read_connectors_progressive(
            state,
            project_id,
            session_id,
            facts.as_deref(),
            probe.mcp_status.as_ref(),
        )
    } else {
        (
            super::connectors::read_connectors(
                state,
                project_id,
                session_id,
                facts.as_deref(),
                probe.mcp_status.as_ref(),
            ),
            false,
        )
    };
    result["context"] = json!({
        "model": model,
        "live": live,
        "breakdown": probe.breakdown,
        "breakdownAt": probe.taken_at.map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        "breakdownRunning": probe.running,
        "breakdownError": probe.error,
        "refreshAt": probe.refresh_at.map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
    });
    if !connectors_pending
        || connectors["servers"]
            .as_array()
            .is_some_and(|servers| !servers.is_empty())
        || !connectors["workspace"].is_null()
    {
        result["connectors"] = connectors;
    }
    if connectors_pending && !pending.contains(&"connectors") {
        pending.push("connectors");
    }
    let skill_tokens = |name: &str| {
        probe
            .breakdown
            .as_ref()
            .and_then(|breakdown| breakdown["skills"]["items"].as_array())
            .and_then(|items| items.iter().find(|item| item["name"] == name))
            .map(|item| item["tokens"].clone())
            .unwrap_or(Value::Null)
    };
    if let Some(facts) = facts.as_ref() {
        let sources = if facts.skills.is_empty() {
            Some(std::collections::HashMap::new())
        } else if progressive {
            match super::skills::skill_sources_progressive(
                home,
                folder.map(std::path::Path::new),
                facts.skills.iter().map(|(name, _)| name.as_str()),
            ) {
                SectionLoad::Ready(sources) => Some(sources),
                SectionLoad::Pending => {
                    pending.push("skills");
                    None
                }
            }
        } else {
            Some(super::skills::skill_sources(
                home,
                folder.map(std::path::Path::new),
                facts.skills.iter().map(|(name, _)| name.as_str()),
            ))
        };
        if let Some(sources) = sources {
            result["skills"] = json!({
                "used": facts.invoked_skills,
                "available": facts.skills.iter().map(|(name, description)| json!({
                    "name": name,
                    "description": description,
                    "tokens": skill_tokens(name),
                    "scope": sources.get(name).map(|source| source.scope),
                    "path": sources.get(name).and_then(|source| source.path.clone()),
                })).collect::<Vec<_>>(),
            });
        }
        let file_tokens = |path: &str| {
            probe
                .breakdown
                .as_ref()
                .and_then(|breakdown| breakdown["memoryFiles"].as_array())
                .and_then(|files| files.iter().find(|file| file["path"] == path))
                .map(|file| file["tokens"].clone())
                .unwrap_or(Value::Null)
        };
        result["memoryFiles"] = json!(facts
            .memory_files
            .iter()
            .map(|file| json!({
                "path": file.path,
                "kind": file.kind,
                "tokens": file_tokens(&file.path),
            }))
            .collect::<Vec<_>>());
        result["background"] = json!( {
            "finished": facts.finished_background().into_iter().map(|run| json!({
                "id": run.id,
                "kind": run.kind,
                "title": run.title,
                "command": run.command,
                "status": run.status,
                "summary": run.summary,
                "startedAt": chrono::DateTime::from_timestamp_millis(run.started_at_ms)
                    .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
                "endedAt": run.ended_at_ms.and_then(chrono::DateTime::from_timestamp_millis)
                    .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
            })).collect::<Vec<_>>(),
        });
    }
    Ok(())
}

/// Both OpenCode backends report an empty Stop all as an error. After stopping
/// a kept command, only the absence of more work is a success.
fn opencode_stop_result(
    had_kept: bool,
    result: Result<Value, String>,
) -> Result<Value, DomainStateError> {
    match result {
        Ok(response) => Ok(response),
        Err(message)
            if had_kept
                && matches!(
                    message.as_str(),
                    "No running background commands were found."
                        | "The OpenCode session isn't running."
                ) =>
        {
            Ok(json!({}))
        }
        Err(message) => Err(failure("failed", message)),
    }
}

/// Count only the agent's own work. A missing count when work is known to
/// remain, or a failed transcript read, must preserve the unsupported response.
fn work_the_agent_cannot_stop(agent: Option<&str>, session: &Value) -> Option<Value> {
    let remaining = match agent {
        // The transcript can still list commands after the process or agent has ended.
        _ if crate::presentation::effective_lifecycle_state(session) != "running" => 0,
        Some("codex") => {
            let tasks = super::codex::try_read_codex_running_background_tasks(session)?;
            if !tasks.is_empty() && super::background::agent_job_runs(session) {
                tasks.len()
            } else {
                0
            }
        }
        Some("pi" | "omp") => match session
            .pointer("/runtimeSettings/agentSessionPath")
            .and_then(Value::as_str)
        {
            Some(path) => super::running_work::pi_running_job_count(std::path::Path::new(path))?,
            None => 0,
        },
        _ => 0,
    };
    if remaining == 0 && crate::presentation::session_background_work_detected_at(session).is_some()
    {
        return None;
    }
    Some(json!({"stillRunningCount": remaining, "cannotStopCount": remaining}))
}

/// Add stopped kept commands to the agent's counts after its stop succeeded.
fn with_kept(kept: usize, of_agent: Value) -> Value {
    let count = |name: &str| of_agent[name].as_u64().unwrap_or(0);
    json!({
        "stopped": kept > 0 || count("stoppedCount") > 0,
        "stoppedCount": count("stoppedCount") + kept as u64,
        "stillRunningCount": count("stillRunningCount"),
        "cannotStopCount": count("cannotStopCount"),
    })
}

/// Count newly requested stops. Some(0) means a previous stop is still
/// finishing, so a second press succeeds without counting the command twice.
fn stop_kept(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    only: Option<&String>,
) -> Result<Option<usize>, DomainStateError> {
    use crate::kept_commands::{has_any, is_kept_id, stop, stop_all, StopBy};
    let any = match only {
        Some(id) => is_kept_id(project_id, session_id, id),
        None => has_any(project_id, session_id),
    };
    if !any {
        return Ok(None);
    }
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| failure("internalError", error.to_string()))?;
    match only {
        Some(id) => stop(&db, id, StopBy::User).map(usize::from),
        None => stop_all(&db, project_id, session_id, StopBy::User),
    }
    .map(Some)
}

/// `/api/stopSessionBackgroundTask`: ends one background command (`taskId`), or all background
/// work (`all: true`), of a Claude or OpenCode session. It answers once the commands are gone or
/// could not be ended, with `stoppedCount`, `stillRunningCount` and `cannotStopCount` (how many of
/// the still running ones a second stop would not end either: part of the command runs in a
/// process Ghostex does not stop). For Claude only a command the
/// chat lists as background work is ended, and never a watch, which Ghostex cannot stop.
/// If the agent has no external stop mechanism, Ghostex can still end its own
/// kept commands and report the remaining work.
pub(crate) async fn handle_stop_session_background_task_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let mut kept = None;
    let outcome = async {
        let params = read_domain_rpc_params(body)?;
        let (project_id, session_id, task_id) = (
            text_param(&params, "projectId"),
            text_param(&params, "sessionId"),
            text_param(&params, "taskId"),
        );
        let stop_all = params.get("all").and_then(Value::as_bool) == Some(true);
        if project_id.is_empty() || session_id.is_empty() || (!stop_all && task_id.is_empty()) {
            return Err(failure(
                "invalidParams",
                "stopSessionBackgroundTask requires projectId, sessionId and either taskId or all: true.",
            ));
        }
        if !task_id.is_empty()
            && !task_id.chars().all(|character| {
                character.is_ascii_alphanumeric() || character == '-' || character == '_'
            })
        {
            return Err(failure(
                "invalidParams",
                "That isn't a background command id.",
            ));
        }
        // What Ghostex keeps running for the chat needs no agent, and every agent's can be stopped.
        kept = stop_kept(state, &project_id, &session_id, (!stop_all).then_some(&task_id))?;
        if kept.is_some() && !stop_all {
            return Ok(json!({}));
        }
        let (session, project) = read_session(state, &project_id, &session_id)?;
        let raw_agent = crate::session_chat_follower::session_chat_display_agent_for_session(&session);
        let agent = crate::agents::identity::normalize_agent_id(raw_agent.as_deref());
        let (supported, unsupported_reason) =
            super::background::agent_stop_support(raw_agent.as_deref());
        if !supported {
            if kept.is_some() {
                let remaining = tokio::task::spawn_blocking(move || {
                    work_the_agent_cannot_stop(agent.as_deref(), &session)
                })
                .await
                .map_err(|error| failure("internalError", error.to_string()))?;
                if let Some(counts) = remaining {
                    return Ok(counts);
                }
            }
            return Err(failure(
                "unsupported",
                unsupported_reason.unwrap_or_else(|| {
                    "This agent doesn't support stopping background work.".to_string()
                }),
            ));
        }
        if agent.as_deref() == Some("opencode") {
            let single = (!stop_all).then_some(task_id.as_str());
            if crate::acp::channel::channel_state(&project_id, &session_id).is_some()
                || (kept.is_some() && session["lifecycleState"] == "sleeping" && crate::acp::session_is_acp(&session))
            {
                let result = crate::acp::channel::stop_opencode_background(
                    &project_id,
                    &session_id,
                    single,
                )
                .await;
                return opencode_stop_result(kept.is_some(), result);
            }
            let folder =
                crate::session_git_status::effective_session_git_cwd(&session, project.as_ref());
            let result = tokio::task::spawn_blocking(move || {
                if stop_all {
                    super::opencode::stop_all_opencode_shells(&session, folder.as_deref())
                } else {
                    super::opencode::stop_opencode_shell(&session, folder.as_deref(), &task_id)
                        .map(|()| (1, 0))
                }
            })
            .await
            .map_err(|error| failure("internalError", error.to_string()))?;
            return opencode_stop_result(kept.is_some(), result.map(|(stopped_count, still_running)| json!({
                "stopped": true,
                "stoppedCount": stopped_count,
                "stillRunningCount": still_running,
            })));
        }
        let home = state.paths.home_dir.clone();
        let pid_project_id = project_id.clone();
        let pid_session_id = session_id.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            let agent_pid = super::background::agent_pid_for_session(
                &home,
                &pid_project_id,
                &pid_session_id,
                &session,
            );
            if agent_pid.is_none() && !cfg!(unix) {
                return Err("The session's agent isn't running.".to_string());
            }
            // Only what the chat lists as background work is ever asked for, by Stop background
            // work and by one command's own stop: the command Claude is running in the turn right
            // now writes to a `…/tasks/<id>.output` too, and a caller that named its id would end
            // it. Watches are not asked for at all (CDXC:SessionDetails 2026-11-29 in background.rs).
            let listed =
                crate::session_chat_claude_fleet::read_claude_background_tasks(&session, u64::MAX)
                    .unwrap_or_default();
            let wanted: std::collections::HashSet<String> = if stop_all {
                let commands: std::collections::HashSet<String> = listed
                    .iter()
                    .filter(|task| task.kind != "monitor")
                    .map(|task| task.id.clone())
                    .collect();
                if commands.is_empty() && !listed.is_empty() {
                    if kept.is_some() {
                        return Ok(super::background_stop::StopOutcome {
                            left_running: listed.iter().map(|task| task.id.clone()).collect(),
                            ..Default::default()
                        });
                    }
                    return Err(super::background::WATCHES_NOT_STOPPABLE.to_string());
                }
                commands
            } else {
                match listed.iter().find(|task| task.id == task_id) {
                    Some(task) if task.kind == "monitor" => {
                        return Err(
                            "Ghostex can't stop a watch. Ask Claude to stop it.".to_string()
                        );
                    }
                    Some(_) => std::iter::once(task_id).collect(),
                    None => return Err("That command has already ended.".to_string()),
                }
            };
            if wanted.is_empty() {
                if kept.is_some() {
                    return Ok(super::background_stop::StopOutcome::default());
                }
                return Err("No running background commands were found.".to_string());
            }
            let outcome = match agent_pid {
                Some(agent_pid) => {
                    super::background_stop::stop_background_tasks(agent_pid, &wanted)?
                }
                None => super::background_stop::without_agent(&wanted),
            };
            // A listed command no process writes to has ended without Claude writing so: it
            // leaves the list for every client (CDXC:SessionDetails 2026-11-29 at `mark_ended`).
            if let Some(transcript) = session
                .pointer("/runtimeSettings/agentSessionPath")
                .and_then(Value::as_str)
            {
                crate::session_chat_claude_background::mark_ended(
                    std::path::Path::new(transcript),
                    &outcome.ended,
                );
            }
            Ok(outcome)
        })
        .await
        .map_err(|error| failure("internalError", error.to_string()))?
        .map_err(|message| failure("failed", message))?;
        // One command that is still there is a failed stop for every client, also the ones that
        // read no counts (the phones that only know the per-command stop).
        if !stop_all && !outcome.left_running.is_empty() {
            return Err(failure(
                "failed",
                "Part of that command is still running, and Ghostex can't stop it. Ask Claude to stop it.",
            ));
        }
        if !stop_all && !outcome.still_running.is_empty() {
            return Err(failure(
                "failed",
                "That command is still running. Try stopping it again.",
            ));
        }
        // `stillRunningCount` holds both kinds for a chat that reads no `cannotStopCount`. A
        // command that had already ended counts as stopped: it is gone from the list either way.
        let stopped_count = outcome.stopped.len() + outcome.ended.len();
        Ok(json!({
            "stopped": stopped_count > 0,
            "stoppedCount": stopped_count,
            "stillRunningCount": outcome.still_running.len() + outcome.left_running.len(),
            "cannotStopCount": outcome.left_running.len(),
        }))
    }
    .await;
    let outcome = if let Some(kept) = kept {
        outcome.map(|response| with_kept(kept, response))
    } else {
        outcome
    };
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

#[cfg(test)]
mod kept_commands {
    #[test]
    fn stop_all_counts_the_agent_command_left_beside_a_stopped_kept_command() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("made-up.jsonl");
        let session = serde_json::json!({
            "agentId":"codex", "launchSettings":{"icon":"codex"}, "lifecycleState":"running",
            "runtimeSettings": {"agentSessionPath":path}
        });
        let mut sleeping = session.clone();
        sleeping["lifecycleState"] = serde_json::json!("sleeping");
        let check_sleeping = |agent| {
            let counts = super::work_the_agent_cannot_stop(Some(agent), &sleeping).unwrap();
            assert_eq!(counts["stillRunningCount"], 0);
            assert_eq!(counts["cannotStopCount"], 0);
        };
        assert!(super::work_the_agent_cannot_stop(Some("codex"), &session).is_none());
        std::fs::write(&path, concat!(
            r#"{"type":"response_item","timestamp":"2026-12-28T10:00:01Z","payload":{"type":"custom_tool_call","name":"exec","call_id":"demo","input":"tools.exec_command('test')"}} "#, "\n",
            r#"{"type":"response_item","timestamp":"2026-12-28T10:00:02Z","payload":{"type":"custom_tool_call_output","call_id":"demo","output":[{"text":"{\"session_id\":123}"}]}}"#, "\n"
        )).unwrap();
        let response = super::with_kept(
            1,
            super::work_the_agent_cannot_stop(Some("codex"), &session).unwrap(),
        );
        assert_eq!(response["stoppedCount"], 1);
        assert_eq!(response["stillRunningCount"], 1);
        assert_eq!(response["cannotStopCount"], 1);
        check_sleeping("codex");
        std::fs::write(
            &path,
            concat!(
                r#"{"message":{"details":{"async":{"jobId":"one","state":"running"}}}}"#,
                "\n",
                r#"{"message":{"details":{"async":{"jobId":"two","state":"running"}}}}"#,
                "\n",
                r#"{"customType":"async-result","details":{"jobs":[{"jobId":"one"}]}}"#,
                "\n"
            ),
        )
        .unwrap();
        for agent in ["pi", "omp"] {
            check_sleeping(agent);
            let counts = super::work_the_agent_cannot_stop(Some(agent), &session).unwrap();
            assert_eq!(counts["stillRunningCount"], 1);
            assert_eq!(counts["cannotStopCount"], 1);
        }
    }

    #[test]
    fn opencode_stop_all_counts_a_kept_command_alone_awake_or_asleep() {
        let stop = |kept: Option<usize>, message: &str| {
            super::opencode_stop_result(kept.is_some(), Err(message.to_string()))
                .map(|response| super::with_kept(kept.unwrap_or_default(), response))
        };
        for message in [
            "No running background commands were found.",
            "The OpenCode session isn't running.",
        ] {
            let Ok(response) = stop(Some(1), message) else {
                panic!("Stop all failed after stopping the only command");
            };
            assert_eq!(response["stoppedCount"], 1);
            assert_eq!(response["stillRunningCount"], 0);
            let repeated = stop(Some(0), message).expect("already stopping");
            assert_eq!(repeated["stoppedCount"], 0);
            assert_eq!(repeated["stopped"], false);
            assert!(stop(None, message).is_err());
        }
        assert!(stop(Some(1), "The agent did not answer.").is_err());
    }
}
