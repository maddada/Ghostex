//! Agents Hub routes (crate::agents_hub): read the Hub for a project, open and save the files it
//! lists, change a skill, add one, and fix what Needs attention shows.

use crate::protocol::rpc_success;

use super::*;

pub(super) async fn route_agents_hub_http(
    request: RouteHttpRequest,
) -> Result<RoutedResponse, RouteHttpRequest> {
    let Some(action) = crate::agents_hub::agents_hub_action(request.endpoint.path.as_str()) else {
        return Err(request);
    };
    let RouteHttpRequest {
        state,
        endpoint,
        request_id,
        body_json,
        ..
    } = request;
    let params = match read_domain_rpc_params(&body_json) {
        Ok(params) => params,
        Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
    };
    let paths = state.paths.clone();
    let result = tokio::task::spawn_blocking(move || action(&paths, &params))
        .await
        .unwrap_or_else(|_| {
            Err(crate::domain::DomainStateError::corrupt_state(
                "The Agents Hub stopped unexpectedly.",
            ))
        });
    Ok(match result {
        Ok(value) => routed_json(
            Some(endpoint.path),
            StatusCode::OK,
            rpc_success(request_id, value),
        ),
        Err(error) => domain_error_response(endpoint.path, request_id, error),
    })
}
