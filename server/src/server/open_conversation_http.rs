//! `/api/openConversation` over HTTP: the decision is `crate::open_conversation`; its steps are
//! this daemon's own endpoints, called over the loopback API with the daemon's token, so a
//! restore and a resume publish, log and refuse exactly as they do for a client.

use super::*;

use crate::open_conversation::{open_conversation_with_db, OpenConversationRequest};
use crate::previous_session_restore::RestoreDbAccess;

/// A fork starts a provider and can take a while.
const STEP_TIMEOUT_MS: u64 = 60_000;

/// Short-lived pooled `state.db` access that drops its checkout before every internal loopback
/// HTTP call so outer requests can never deadlock waiting on the pool's active-checkout gate.
pub(super) struct PooledRestoreDb<'a> {
    pub(super) state: &'a AppState,
}

impl RestoreDbAccess for PooledRestoreDb<'_> {
    fn with_db<R>(
        &self,
        f: impl FnOnce(
            &DomainRepository<'_>,
            &rusqlite::Connection,
        ) -> std::result::Result<R, DomainStateError>,
    ) -> std::result::Result<R, DomainStateError> {
        let db = open_gxserver_database(&self.state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        f(&repository, &db)
    }

    fn carried(&self, restored: &crate::coordinators::SessionKey) {
        let _ = self.with_db(|repository, db| {
            schedule_presentation_session_delta(
                self.state,
                db,
                repository,
                &restored.0,
                &restored.1,
            )
        });
    }
}

pub(crate) async fn handle_open_conversation_http(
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
        let outcome = OpenConversationRequest::read(&params).and_then(|request| {
            let token = worker_state.auth_token.clone();
            let db_access = PooledRestoreDb {
                state: &worker_state,
            };
            open_conversation_with_db(&request, &db_access, is_user_device, &|path, params| {
                loopback(&token, path, params)
            })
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
            DomainStateError::corrupt_state(format!("openConversation failed: {error}")),
        ),
    }
}

pub(super) fn loopback(
    token: &str,
    path: &str,
    params: Value,
) -> std::result::Result<Value, DomainStateError> {
    let unavailable =
        |detail: String| DomainStateError::corrupt_state(format!("{path} failed: {detail}"));
    let port = crate::config::read_selected_local_api_port()
        .map_err(|error| unavailable(error.to_string()))?;
    let address = format!("{}:{port}", crate::constants::GXSERVER_LOCAL_API_HOST);
    let body = json!({
        "params": params,
        "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
    })
    .to_string();
    let mut stream = ghostex_paths::loopback_connect::connect(&address)
        .map_err(|error| unavailable(error.to_string()))?;
    let timeout = Some(Duration::from_millis(STEP_TIMEOUT_MS));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n{}: {}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        crate::constants::GXSERVER_PROTOCOL_HEADER,
        crate::constants::GXSERVER_PROTOCOL_VERSION,
        body.len(),
    );
    use std::io::{Read, Write};
    stream
        .write_all(request.as_bytes())
        .map_err(|error| unavailable(error.to_string()))?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .map_err(|error| unavailable(error.to_string()))?;
    let envelope = response
        .split_once("\r\n\r\n")
        .and_then(|(_, body)| serde_json::from_str::<Value>(body.trim()).ok())
        .ok_or_else(|| unavailable("the answer was not JSON".to_string()))?;
    if envelope.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(envelope.get("result").cloned().unwrap_or(Value::Null));
    }
    let message = envelope
        .get("message")
        .or_else(|| envelope.get("error"))
        .and_then(Value::as_str)
        .unwrap_or("gxserver rejected the request.")
        .to_string();
    Err(match envelope.get("error").and_then(Value::as_str) {
        Some("notFound") => DomainStateError::not_found(message),
        Some("badRequest") => DomainStateError::bad_request(message),
        _ => DomainStateError::corrupt_state(message),
    })
}
