//! The routes of Ghostex's own tools (crate::ghostex_tools): a Native chat's agent calls one or
//! stops a call, and `ghostex tools` lists or takes back what a project always allows.

use crate::connectors::bind_connector_agent_caller;
use crate::domain::DomainStateError;
use crate::ghostex_tools::{call_ghostex_tool, cancel_ghostex_tool_call, ghostex_tool_rules};
use crate::protocol::rpc_success;

use super::*;

pub(super) async fn route_ghostex_tools_http(
    request: RouteHttpRequest,
) -> Result<RoutedResponse, RouteHttpRequest> {
    let path = request.endpoint.path.clone();
    let for_agent_session = match path.as_str() {
        "/api/callGhostexTool" | "/api/cancelGhostexToolCall" => true,
        "/api/ghostexToolRules" => false,
        _ => return Err(request),
    };
    let RouteHttpRequest {
        state,
        request_id,
        body_json,
        caller,
        ..
    } = request;
    let mut params = match read_domain_rpc_params(&body_json) {
        Ok(params) => params,
        Err(error) => return Ok(domain_error_response(path, request_id, error)),
    };
    // Whose call it is comes from the session's own token, never from what the caller says.
    if for_agent_session {
        if let Err(error) = bind_connector_agent_caller(&caller, &mut params, "Ghostex's tools") {
            return Ok(domain_error_response(path, request_id, error));
        }
    }
    let result = if path == "/api/callGhostexTool" {
        call_ghostex_tool(state, params).await
    } else {
        tokio::task::spawn_blocking(move || {
            if for_agent_session {
                cancel_ghostex_tool_call(&state, &params)
            } else {
                ghostex_tool_rules(&state, &params)
            }
        })
        .await
        .unwrap_or_else(|_| {
            Err(DomainStateError::corrupt_state(
                "The call stopped unexpectedly.",
            ))
        })
    };
    Ok(match result {
        Ok(value) => routed_json(Some(path), StatusCode::OK, rpc_success(request_id, value)),
        Err(error) => domain_error_response(path, request_id, error),
    })
}
