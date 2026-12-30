//! HTTP dispatch for the Library's calls (`/api/readLibrary` and on; server/src/library/http.rs).

use super::*;

pub(super) async fn route_library_http(
    request: RouteHttpRequest,
) -> Result<RoutedResponse, RouteHttpRequest> {
    if !crate::library::is_library_endpoint(&request.endpoint.path) {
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
    Ok(
        crate::library::handle_library_http(state, &endpoint.path, body_json, request_id, &caller)
            .await,
    )
}
