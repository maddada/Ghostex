//! Lend to Agent's two routes: the app lends one of its Browser tabs to a session, and takes it
//! back (crate::browser_tab_lends).

use axum::http::StatusCode;

use crate::browser_tab_lends::{
    handle_browser_tab_lend, LEND_BROWSER_TAB_ENDPOINT, TAKE_BACK_BROWSER_TAB_ENDPOINT,
};
use crate::protocol::rpc_success;

use super::*;

pub(super) async fn route_browser_tabs_http(
    request: RouteHttpRequest,
) -> Result<RoutedResponse, RouteHttpRequest> {
    let path = request.endpoint.path.as_str();
    if path != LEND_BROWSER_TAB_ENDPOINT && path != TAKE_BACK_BROWSER_TAB_ENDPOINT {
        return Err(request);
    }
    let RouteHttpRequest {
        state,
        endpoint,
        request_id,
        body_json,
        caller,
        ..
    } = request;
    let params = match read_domain_rpc_params(&body_json) {
        Ok(params) => params,
        Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
    };
    Ok(
        match handle_browser_tab_lend(&state, &endpoint.path, &caller, &params).await {
            Ok(result) => routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, result),
            ),
            Err(error) => domain_error_response(endpoint.path, request_id, error),
        },
    )
}
