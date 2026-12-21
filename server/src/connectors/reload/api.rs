//! `/api/reloadSessionConnectors` (`projectId`, `sessionId`): Session details > Connectors' Reload
//! connectors. The hub's helpers list their tools again at once; the agent restarts on its own
//! conversation once it is idle (wait.rs), which loads its claude.ai connectors and its own MCP
//! servers again. Only the user's own clients may ask: it restarts the agent.

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::domain::{read_domain_rpc_params, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

use super::wait::{request, Requested};

pub(crate) async fn handle_reload_session_connectors_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let outcome = (|| {
        let params = read_domain_rpc_params(body)?;
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let (project_id, session_id) = (text("projectId"), text("sessionId"));
        if project_id.is_empty() || session_id.is_empty() {
            return Err(DomainStateError::bad_request(
                "reloadSessionConnectors requires projectId and sessionId.",
            ));
        }
        if !matches!(
            caller,
            Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
        ) {
            return Err(DomainStateError::bad_request(
                "Only you can reload a chat's connectors, from its Session details.",
            ));
        }
        super::super::bump_tools_revision();
        let answer = match request(state, &project_id, &session_id) {
            Requested::NotRunning => "notRunning",
            Requested::Started => "started",
        };
        Ok(json!({ "reload": answer }))
    })();
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}
