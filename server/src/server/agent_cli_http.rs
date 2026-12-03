use super::*;

pub(crate) async fn handle(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    use crate::agent_cli::{endpoint, system_jobs, system_package};
    let port = state.config.listeners.local.port;
    // Only a request that may open the password prompt here starts an update the system's package
    // manager runs (agent_cli/system_package/origin.rs); it is traced only when it matters.
    let grant = if params.get("action").and_then(Value::as_str) == Some("start") {
        system_package::request_grant(port).await
    } else {
        None
    };
    match endpoint::dispatch_with(&state.paths, &params, grant).await {
        Ok(mut result) => {
            let grant = match grant {
                Some(grant) => Some(grant),
                None if system_jobs::wants_grant(&result) => {
                    system_package::request_grant(port).await
                }
                None => None,
            };
            system_jobs::present_for_request(&mut result, grant);
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            )
        }
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}
