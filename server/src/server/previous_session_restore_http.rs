//! `/api/restorePreviousSession` over HTTP: the decision is `crate::previous_session_restore`; its
//! steps are this daemon's own endpoints over the loopback API, like `/api/openConversation`.

use super::*;

use crate::previous_session_restore::{restore_previous_session, RestorePreviousSessionRequest};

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
        handle_domain_http(
            &worker_state,
            worker_endpoint,
            worker_request_id,
            &body,
            |repository, db, params, _| {
                let request = RestorePreviousSessionRequest::read(params)?;
                let token = worker_state.auth_token.clone();
                let answer = restore_previous_session(
                    &request,
                    repository,
                    db,
                    is_user_device,
                    &|path, params| super::open_conversation_http::loopback(&token, path, params),
                )?;
                // A restored coordinator's threads on other computers that its close took with it
                // wake there (CDXC:Coordinators 2026-12-05 DECISION in coordinator_close.rs).
                let restored = (
                    answer["projectId"].as_str().unwrap_or_default().to_string(),
                    answer["sessionId"].as_str().unwrap_or_default().to_string(),
                );
                if crate::coordinators::read_coordinator(db, &restored.0, &restored.1)
                    .ok()
                    .flatten()
                    .is_some()
                {
                    super::coordinator_close::wake_remote_threads_closed_with_coordinator(
                        &worker_state,
                        restored,
                    );
                }
                Ok(answer)
            },
        )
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
