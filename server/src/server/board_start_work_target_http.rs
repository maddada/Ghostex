//! `/api/boardStartWorkTarget` (read, and with `target` save, a project's Start work default) and
//! `/api/sendBoardWorkToCoordinator` (send a bead to the project's main coordinator);
//! `crate::board_start_work_target` holds the rules.

use super::*;
use crate::board_start_work_target::{
    plan_coordinator_send, requested_target, set_start_work_target, start_work_target,
    CoordinatorSendPlan, TARGET_COORDINATOR,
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
    let outcome = tokio::task::spawn_blocking(move || {
        let project_id = required_project_id(&params)?;
        let target = requested_target(&params)?;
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
/// (`board_start_work_target::settle_coordinator_link`).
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
    let blocking_state = state.clone();
    let gate = Arc::clone(&state.board_start_work_gate);
    let bd_executable_path = bd.executable_path;
    let remember = params.get("rememberTarget").and_then(Value::as_bool) == Some(true);
    let planned = tokio::task::spawn_blocking(move || {
        let _gate = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let db = open_repository_db(&blocking_state)?;
        let server_id = blocking_state.metadata.server_id.clone();
        let repository = DomainRepository::new(&db, &server_id);
        let plan =
            plan_coordinator_send(&repository, &db, &server_id, &params, &bd_executable_path)?;
        if remember {
            let project_id = match &plan {
                CoordinatorSendPlan::Send(send) => send.board_project_id.clone(),
                CoordinatorSendPlan::AlreadyLinked(_) => required_project_id(&params)?,
            };
            set_start_work_target(&repository, &project_id, TARGET_COORDINATOR)?;
            schedule_presentation_project_delta(
                &blocking_state,
                &db,
                &repository,
                &project_id,
                "projectUpdated",
            )?;
        }
        Ok::<_, DomainStateError>(plan)
    })
    .await;
    let send = match planned {
        Ok(Ok(CoordinatorSendPlan::AlreadyLinked(result))) => {
            return routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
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
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "internalError",
                message: format!(
                    "The bead could not be sent to the coordinator ({}).",
                    routed.response.status()
                ),
            },
        );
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
