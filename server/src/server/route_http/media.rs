//! HTTP dispatch for Media Gen endpoints (`/api/readMediaGen`, `/api/generateMedia`,
//! `/api/mediaRemote`, etc.).

use super::*;

pub(super) async fn route_media_http(
    request: RouteHttpRequest,
) -> Result<RoutedResponse, RouteHttpRequest> {
    if !crate::media::is_media_endpoint(&request.endpoint.path) {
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
    crate::media::remember_state(&state);
    Ok(
        crate::media::handle_media_http(state, &endpoint.path, body_json, request_id, &caller)
            .await,
    )
}
