//! `/api/restorePreviousSession` over HTTP: the decision is `crate::previous_session_restore`; its
//! steps are this daemon's own endpoints over the loopback API, like `/api/openConversation`.

use super::*;

use crate::previous_session_restore::{
    restore_previous_session_with_db, RestoreDbAccess, RestorePreviousSessionRequest,
};

pub(crate) async fn handle_restore_previous_session_http(
    state: &AppState,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: Value,
) -> RoutedResponse {
    let worker_state = state.clone();
    let worker_endpoint = endpoint_path.clone();
    let worker_request_id = request_id.clone();
    let is_user_device = caller.is_user_device();
    match tokio::task::spawn_blocking(move || {
        let _off = super::http_dispatch::mark_off_worker();
        let params = match crate::domain::read_domain_rpc_params(&body) {
            Ok(params) => params,
            Err(error) => return domain_error_response(worker_endpoint, worker_request_id, error),
        };
        let identity_source = crate::session_identity_log::identity_write_source(format!(
            "endpoint:{worker_endpoint}"
        ));
        let outcome = RestorePreviousSessionRequest::read(&params).and_then(|request| {
            let token = worker_state.auth_token.clone();
            let db_access = super::open_conversation_http::PooledRestoreDb {
                paths: &worker_state.paths,
                server_id: worker_state.metadata.server_id.as_str(),
            };
            let closed = (request.project_id.clone(), request.session_id.clone());
            // Its threads stay with Ghostex AI's record, not with the chat that comes back.
            let is_ghostex_ai = db_access
                .with_db(|_, db| Ok(crate::chief::is_recorded_chat(db, &closed)))
                .unwrap_or(false);
            let answer = restore_previous_session_with_db(
                &request,
                &db_access,
                is_user_device,
                &|path, params| super::open_conversation_http::loopback(&token, path, params),
            )?;
            // A restored coordinator's threads on other computers that its close took with it
            // wake there (CDXC:Coordinators 2026-12-05 DECISION in coordinator_close.rs).
            let restored = if is_ghostex_ai {
                closed
            } else {
                (
                    answer["projectId"].as_str().unwrap_or_default().to_string(),
                    answer["sessionId"].as_str().unwrap_or_default().to_string(),
                )
            };
            let is_coordinator = db_access
                .with_db(|_, db| {
                    Ok(
                        crate::coordinators::read_coordinator(db, &restored.0, &restored.1)
                            .ok()
                            .flatten()
                            .is_some(),
                    )
                })
                .unwrap_or(false);
            if is_coordinator {
                // The new chat became the coordinator after its row was first sent, so its crown
                // and the workers that come back to it are sent now.
                let _ = db_access.with_db(|repository, db| {
                    super::schedule_presentation_session_delta(
                        &worker_state,
                        db,
                        repository,
                        &restored.0,
                        &restored.1,
                    )
                });
                super::coordinator_close::wake_remote_threads_closed_with_coordinator(
                    &worker_state,
                    restored,
                );
            }
            Ok(answer)
        });
        drop(identity_source);
        match outcome {
            Ok(result) => routed_json(
                Some(worker_endpoint),
                StatusCode::OK,
                crate::protocol::rpc_success_of(worker_request_id, result),
            ),
            Err(error) => domain_error_response(worker_endpoint, worker_request_id, error),
        }
    })
    .await
    {
        Ok(response) => response,
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError::corrupt_state(format!("restorePreviousSession failed: {error}")),
        ),
    }
}
