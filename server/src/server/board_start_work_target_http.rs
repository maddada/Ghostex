//! `/api/boardStartWorkTarget` (read, and with `target` save, a project's Start work default) and
//! `/api/sendBoardWorkToCoordinator` (send a bead to the project's main coordinator);
//! `crate::board_start_work_target` holds the rules.

use super::*;
use crate::board_start_work_target::{
    plan_coordinator_send_gated, record_coordinator_send, requested_target, set_start_work_target,
    start_work_target, CoordinatorSendPlan, TARGET_COORDINATOR,
};

fn open_repository_db(
    state: &AppState,
) -> Result<crate::storage::GxserverDatabase, DomainStateError> {
    open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })
}

fn required_project_id(params: &Map<String, Value>) -> Result<String, DomainStateError> {
    params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::bad_request("A project id is required."))
}

pub(crate) async fn handle_board_start_work_target_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let blocking_state = state.clone();
    // The same gate as start work and its links: each rewrites the project's whole board details,
    // so a save of the default racing a new session's link could drop one of them.
    let gate = Arc::clone(&state.board_start_work_gate);
    let outcome = tokio::task::spawn_blocking(move || {
        let project_id = required_project_id(&params)?;
        let target = requested_target(&params)?;
        let _gate = target
            .is_some()
            .then(|| gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        let db = open_repository_db(&blocking_state)?;
        let repository = DomainRepository::new(&db, blocking_state.metadata.server_id.as_str());
        if let Some(target) = target {
            set_start_work_target(&repository, &project_id, target)?;
            schedule_presentation_project_delta(
                &blocking_state,
                &db,
                &repository,
                &project_id,
                "projectUpdated",
            )?;
        }
        start_work_target(&db, &repository, &project_id)
    })
    .await;
    match outcome {
        Ok(Ok(result)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Ok(Err(error)) => domain_error_response(endpoint_path, request_id, error),
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!("Start work target task failed: {error}"),
            },
        ),
    }
}

/// Sends the bead to the project's main coordinator the way a person's chat message goes: typed
/// now, taken by a busy coordinator at its next input boundary, a sleeping one woken for it. The
/// card stays in its lane until the coordinator's session links to it
/// (`board_start_work_target::settle_coordinator_link`). Nothing is saved (the bead noted as sent,
/// the project's default) unless the coordinator got the bead.
pub(crate) async fn handle_send_board_work_to_coordinator_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let bd = match require_system_bd() {
        Ok(bd) => bd,
        Err(message) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "dependencyUnavailable",
                    message,
                },
            );
        }
    };
    let bd_executable_path = bd.executable_path;
    let remember = params.get("rememberTarget").and_then(Value::as_bool) == Some(true);
    let planned = {
        let blocking_state = state.clone();
        let gate = Arc::clone(&state.board_start_work_gate);
        tokio::task::spawn_blocking(move || {
            let db = open_repository_db(&blocking_state)?;
            let server_id = blocking_state.metadata.server_id.clone();
            let repository = DomainRepository::new(&db, &server_id);
            plan_coordinator_send_gated(
                &repository,
                &db,
                &server_id,
                &params,
                &bd_executable_path,
                &gate,
            )
        })
        .await
    };
    let send = match planned {
        Ok(Ok(CoordinatorSendPlan::AlreadyLinked {
            board_project_id,
            answer,
        })) => {
            // Nothing to send, but the pick still becomes the project's default.
            if remember {
                if let Err(error) = save_after_send(state, board_project_id, None, remember).await {
                    return domain_error_response(endpoint_path, request_id, error);
                }
            }
            return routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, answer),
            );
        }
        Ok(Ok(CoordinatorSendPlan::Send(send))) => send,
        Ok(Err(error)) => return domain_error_response(endpoint_path, request_id, error),
        Err(error) => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: format!("Send to coordinator task failed: {error}"),
                },
            );
        }
    };
    let send_body = json!({
        "params": {
            "projectId": send.project_id,
            "sessionId": send.session_id,
            "text": send.message,
            "sendRequestId": uuid::Uuid::new_v4().to_string(),
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        uuid::Uuid::new_v4().to_string(),
        &send_body,
    )
    .await;
    if !routed.response.status().is_success() {
        let bytes = axum::body::to_bytes(routed.response.into_body(), 1024 * 1024)
            .await
            .unwrap_or_default();
        let reply: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let message = reply
            .pointer("/error/message")
            .or_else(|| reply.get("message"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|message| !message.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                "The coordinator did not take the bead. Try again in a moment.".to_string()
            });
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message,
            },
        );
    }
    if let Err(error) = save_after_send(
        state,
        send.board_project_id.clone(),
        Some(send.bead_id.clone()),
        remember,
    )
    .await
    {
        return domain_error_response(endpoint_path, request_id, error);
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "sent": true,
                "beadId": send.bead_id,
                "projectId": send.board_project_id,
                "coordinator": {
                    "projectId": send.project_id,
                    "sessionId": send.session_id,
                    "title": send.title,
                },
            }),
        ),
    )
}

/// After the coordinator got the bead: notes it as sent (`bead_id`) and, when the pick is to be
/// remembered, makes the coordinator the project's default.
async fn save_after_send(
    state: &AppState,
    board_project_id: String,
    bead_id: Option<String>,
    remember: bool,
) -> Result<(), DomainStateError> {
    let blocking_state = state.clone();
    let gate = Arc::clone(&state.board_start_work_gate);
    tokio::task::spawn_blocking(move || {
        let _gate = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let db = open_repository_db(&blocking_state)?;
        let repository = DomainRepository::new(&db, blocking_state.metadata.server_id.as_str());
        if let Some(bead_id) = bead_id {
            record_coordinator_send(&repository, &board_project_id, &bead_id)?;
        }
        if remember {
            set_start_work_target(&repository, &board_project_id, TARGET_COORDINATOR)?;
        }
        schedule_presentation_project_delta(
            &blocking_state,
            &db,
            &repository,
            &board_project_id,
            "projectUpdated",
        )
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Saving the coordinator send failed: {error}"),
    })?
}
