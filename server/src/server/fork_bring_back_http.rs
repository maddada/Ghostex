//! Bring back a fork to its parent chat (Q5394): `/api/bringBackFork`.
//!
//! Exports only the fork's new turns since diverging from its parent (or since the previous
//! Bring back) using the existing `prompts_and_answers` handover export, formats a compact
//! Bring back digest referencing the full handover file (`side_chats::bring_back_fork_message`),
//! wakes a stopped parent if needed, delivers the message to the parent via
//! `/api/sendSessionChatMessage`, and records the handover in `session_handovers` so repeat
//! Bring backs only send newer turns.

use super::*;
use crate::agents::fork_handover::{FORK_BASE_TURN_COUNT_KEY, FORK_SEED_EXPORT_PATH_KEY};
use crate::presentation::SessionForkFamilies;
use crate::session_chat_follower::session_chat_agent_for_session;
use crate::session_handovers::{last_handover_turn_count, record_handover, HandoverRecordInput};
use crate::session_transcript_export::{
    count_session_transcript, export_session_transcript, export_transcript_turn_prompts,
    extract_transcript_turns, SessionTranscriptExportRequest, SessionTranscriptExportSelection,
};

fn database_error(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    }
}

fn required(params: &Map<String, Value>, key: &str) -> Result<String, DomainStateError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::bad_request(format!("bringBackFork requires {key}.")))
}

fn optional(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn read_runtime_u64(session: &Value, key: &str) -> Option<u64> {
    session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|runtime| runtime.get(key))
        .and_then(Value::as_u64)
}

struct ForkBringBackContext {
    fork_project_id: String,
    fork_session_id: String,
    fork_agent: Option<String>,
    fork_agent_session_id: Option<String>,
    fork_agent_session_path: Option<String>,
    fork_title: String,
    fork_project_path: Option<PathBuf>,
    fork_explicit_base_turns: Option<usize>,
    parent_project_id: String,
    parent_session_id: String,
    parent_agent: Option<String>,
    parent_agent_session_id: Option<String>,
    parent_agent_session_path: Option<String>,
    parent_title: String,
    parent_stopped: bool,
    prior_handover_turns: usize,
}

fn resolve_fork_context(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<ForkBringBackContext, DomainStateError> {
    let project_id = required(params, "projectId")?;
    let session_id = required(params, "sessionId")?;
    let fork_session_id = optional(params, "forkSessionId").unwrap_or(session_id);
    let fork_project_id = optional(params, "forkProjectId").unwrap_or(project_id);

    let db = open_gxserver_database(&state.paths).map_err(database_error)?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let fork_session = repository
        .get_session(&fork_project_id, &fork_session_id)?
        .ok_or_else(|| DomainStateError::not_found("That fork session no longer exists."))?;

    let fork_rows = repository.list_session_fork_rows()?;
    let families = SessionForkFamilies::build(&fork_rows);
    let parent_session_id = families
        .parent_of(&fork_session_id)
        .map(str::to_string)
        .ok_or_else(|| {
            DomainStateError::bad_request("This session is not a fork of another conversation.")
        })?;
    let parent_project_id = fork_rows
        .iter()
        .find(|row| {
            row.get("sessionId").and_then(Value::as_str) == Some(parent_session_id.as_str())
        })
        .and_then(|row| row.get("projectId").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(|| fork_project_id.clone());
    let parent_session = repository
        .get_session(&parent_project_id, &parent_session_id)?
        .ok_or_else(|| DomainStateError::not_found("The parent session no longer exists."))?;

    let fork_project_path = repository
        .get_project(&fork_project_id)?
        .and_then(|project| {
            project
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
        });
    let prior_handover_turns = last_handover_turn_count(
        &db,
        &fork_project_id,
        &fork_session_id,
        &parent_project_id,
        &parent_session_id,
    );
    let fork_explicit_base_turns = read_runtime_u64(&fork_session, FORK_BASE_TURN_COUNT_KEY)
        .map(|turns| turns as usize)
        .or_else(|| read_runtime_text(&fork_session, FORK_SEED_EXPORT_PATH_KEY).map(|_| 0usize));
    let fork_title = read_session_text(&fork_session, "title")
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| fork_session_id.clone());
    let parent_title = read_session_text(&parent_session, "title")
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| parent_session_id.clone());
    let parent_lifecycle = read_session_text(&parent_session, "lifecycleState")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let parent_stopped = parent_lifecycle == "stopped" || parent_lifecycle == "done";

    Ok(ForkBringBackContext {
        fork_project_id,
        fork_session_id,
        fork_agent: session_chat_agent_for_session(&fork_session),
        fork_agent_session_id: read_runtime_text(&fork_session, "agentSessionId"),
        fork_agent_session_path: read_runtime_text(&fork_session, "agentSessionPath"),
        fork_title,
        fork_project_path,
        fork_explicit_base_turns,
        parent_project_id,
        parent_session_id,
        parent_agent: session_chat_agent_for_session(&parent_session),
        parent_agent_session_id: read_runtime_text(&parent_session, "agentSessionId"),
        parent_agent_session_path: read_runtime_text(&parent_session, "agentSessionPath"),
        parent_title,
        parent_stopped,
        prior_handover_turns,
    })
}

/// Counts leading turns shared between the fork and its parent (for native forks whose
/// transcripts include the inherited conversation ahead of the fork's own turns).
fn inherited_prefix_turn_count(ctx: &ForkBringBackContext, exports_dir: &Path) -> usize {
    if let Some(explicit) = ctx.fork_explicit_base_turns {
        return explicit;
    }
    let selection = SessionTranscriptExportSelection::prompts_and_answers();
    let fork_prompts = export_transcript_turn_prompts(&SessionTranscriptExportRequest {
        agent: ctx.fork_agent.as_deref(),
        agent_session_id: ctx.fork_agent_session_id.as_deref(),
        agent_session_path: ctx.fork_agent_session_path.as_deref(),
        session_id: &ctx.fork_session_id,
        session_title: Some(&ctx.fork_title),
        exports_dir,
        selection: Some(&selection),
        data_dir: None,
        project_path: None,
    })
    .unwrap_or_default();
    let parent_prompts = export_transcript_turn_prompts(&SessionTranscriptExportRequest {
        agent: ctx.parent_agent.as_deref(),
        agent_session_id: ctx.parent_agent_session_id.as_deref(),
        agent_session_path: ctx.parent_agent_session_path.as_deref(),
        session_id: &ctx.parent_session_id,
        session_title: Some(&ctx.parent_title),
        exports_dir,
        selection: Some(&selection),
        data_dir: None,
        project_path: None,
    })
    .unwrap_or_default();
    fork_prompts
        .iter()
        .zip(parent_prompts.iter())
        .take_while(|(left, right)| left == right)
        .count()
}

pub(crate) async fn handle_bring_back_fork_http(
    state: Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match bring_back_fork(&state, &params).await {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

async fn bring_back_fork(
    state: &Arc<AppState>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let resolve_state = state.clone();
    let resolve_params = params.clone();
    let ctx =
        tokio::task::spawn_blocking(move || resolve_fork_context(&resolve_state, &resolve_params))
            .await
            .map_err(|error| DomainStateError {
                code: "internalError",
                message: format!("Could not resolve fork session: {error}"),
            })??;

    let exports_dir = state.paths.app_data_dir.join("exports");
    let data_dir = state.paths.app_data_dir.clone();
    let ctx_for_export = ctx;
    let export_result = tokio::task::spawn_blocking(move || {
        let base_turns = inherited_prefix_turn_count(&ctx_for_export, &exports_dir);
        let skip_turns = ctx_for_export.prior_handover_turns.max(base_turns);
        let selection =
            SessionTranscriptExportSelection::prompts_and_answers().with_skip_turns(skip_turns);

        let counts = count_session_transcript(&SessionTranscriptExportRequest {
            agent: ctx_for_export.fork_agent.as_deref(),
            agent_session_id: ctx_for_export.fork_agent_session_id.as_deref(),
            agent_session_path: ctx_for_export.fork_agent_session_path.as_deref(),
            session_id: &ctx_for_export.fork_session_id,
            session_title: Some(&ctx_for_export.fork_title),
            exports_dir: &exports_dir,
            selection: Some(&selection),
            data_dir: None,
            project_path: None,
        })
        .map_err(|error| DomainStateError {
            code: error.code(),
            message: error.to_string(),
        })?;

        if counts.turns <= skip_turns {
            return Err(DomainStateError::bad_request(
                "This fork has no new turns to bring back yet.",
            ));
        }

        let outcome = export_session_transcript(&SessionTranscriptExportRequest {
            agent: ctx_for_export.fork_agent.as_deref(),
            agent_session_id: ctx_for_export.fork_agent_session_id.as_deref(),
            agent_session_path: ctx_for_export.fork_agent_session_path.as_deref(),
            session_id: &ctx_for_export.fork_session_id,
            session_title: Some(&ctx_for_export.fork_title),
            exports_dir: &exports_dir,
            selection: Some(&selection),
            data_dir: Some(&data_dir),
            project_path: ctx_for_export.fork_project_path.as_deref(),
        })
        .map_err(|error| DomainStateError {
            code: error.code(),
            message: error.to_string(),
        })?;

        let turns = extract_transcript_turns(&SessionTranscriptExportRequest {
            agent: ctx_for_export.fork_agent.as_deref(),
            agent_session_id: ctx_for_export.fork_agent_session_id.as_deref(),
            agent_session_path: ctx_for_export.fork_agent_session_path.as_deref(),
            session_id: &ctx_for_export.fork_session_id,
            session_title: Some(&ctx_for_export.fork_title),
            exports_dir: &exports_dir,
            selection: Some(&selection),
            data_dir: None,
            project_path: None,
        })
        .unwrap_or_default();

        Ok::<_, DomainStateError>((ctx_for_export, skip_turns, outcome, turns))
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not export fork turns: {error}"),
    })??;

    let (ctx, skip_turns, outcome, turns) = export_result;
    let export_path_str = outcome.path.to_string_lossy().to_string();
    let message = crate::side_chats::bring_back_fork_message(
        &turns,
        &ctx.fork_title,
        &export_path_str,
        outcome.kept_turns,
    )
    .ok_or_else(|| {
        DomainStateError::bad_request("This fork has no new turns to bring back yet.")
    })?;

    // A stopped parent session needs to be woken before it can receive the message.
    if ctx.parent_stopped {
        let _ = internal_rpc(
            state,
            "/api/wakeSession",
            json!({
                "projectId": ctx.parent_project_id,
                "sessionId": ctx.parent_session_id,
                "reason": "bringBackFork",
            }),
        )
        .await;
    }

    let send_body = json!({
        "params": {
            "projectId": ctx.parent_project_id,
            "sessionId": ctx.parent_session_id,
            "text": message,
            "sendRequestId": Uuid::new_v4().to_string(),
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        Uuid::new_v4().to_string(),
        &send_body,
    )
    .await;
    if !routed.response.status().is_success() {
        let bytes = to_bytes(routed.response.into_body(), 64 * 1024 * 1024)
            .await
            .unwrap_or_default();
        let error_message = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|body| {
                body.pointer("/error/message")
                    .or_else(|| body.get("message"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "The parent session did not take the message.".to_string());
        return Err(DomainStateError {
            code: "dependencyUnavailable",
            message: error_message,
        });
    }

    let mode = if ctx.prior_handover_turns > 0 {
        "delta_fork_bring_back"
    } else {
        "fork_bring_back"
    };
    let record_paths = state.paths.clone();
    let record_from_pid = ctx.fork_project_id.clone();
    let record_from_sid = ctx.fork_session_id.clone();
    let record_to_pid = ctx.parent_project_id.clone();
    let record_to_sid = ctx.parent_session_id.clone();
    let record_from_agent = ctx
        .fork_agent
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let record_to_agent = ctx
        .parent_agent
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let record_export_path = export_path_str.clone();
    let outcome_turns = outcome.turns;
    let outcome_kept_turns = outcome.kept_turns;
    let handover_id = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&record_paths).map_err(database_error)?;
        record_handover(
            &db,
            &HandoverRecordInput {
                from_project_id: &record_from_pid,
                from_session_id: &record_from_sid,
                to_project_id: &record_to_pid,
                to_session_id: &record_to_sid,
                from_agent: &record_from_agent,
                to_agent: &record_to_agent,
                mode,
                preset: "prompts_and_answers",
                from_turn_count: outcome_turns,
                exported_turns: outcome_kept_turns,
                export_path: Some(&record_export_path),
            },
        )
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Could not record fork bring back handover: {error}"),
    })??;

    Ok(json!({
        "ok": true,
        "projectId": ctx.parent_project_id,
        "parentSessionId": ctx.parent_session_id,
        "parentTitle": ctx.parent_title,
        "handoverId": handover_id,
        "exportPath": export_path_str,
        "turns": outcome.turns,
        "exportedTurns": outcome.kept_turns,
        "previousTurnCount": skip_turns,
    }))
}
