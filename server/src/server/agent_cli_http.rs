use super::*;

pub(crate) async fn handle(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    mut body: Value,
) -> RoutedResponse {
    use crate::agent_cli::password_prompt;
    // A typed password leaves the request before anything else reads it.
    let password = password_prompt::take_password(&mut body);
    let params = match read_domain_rpc_params(&body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    use crate::agent_cli::{endpoint, system_jobs, system_package};
    let mut terminal_run = password_prompt::dispatch(&state.paths, &params, password).await;
    if terminal_run.is_none() {
        terminal_run = password_run(state, &params).await;
    }
    if terminal_run.is_none() {
        terminal_run = switch_run(state, &params).await;
    }
    if let Some(result) = terminal_run {
        return match result {
            Ok(answer) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, answer),
            ),
            Err(message) => domain_error_response(
                endpoint_path,
                request_id,
                crate::domain::DomainStateError::bad_request(message),
            ),
        };
    }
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

/// The steps of a password update that runs in a terminal (agent_cli/password_runs.rs), asked by
/// the `ghostex agent-cli password-update` command running there; `None` for every other action.
async fn password_run(
    state: &AppState,
    params: &serde_json::Map<String, Value>,
) -> Option<Result<Value, String>> {
    use crate::agent_cli::password_runs;
    let action = params.get("action").and_then(Value::as_str)?;
    let run = params.get("run").and_then(Value::as_str);
    match action {
        "passwordRunStart" => {
            let agent_ids: Vec<String> = params
                .get("agentIds")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let pid = params
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok());
            Some(password_runs::start(&state.paths, run, &agent_ids, pid).await)
        }
        "passwordRunUpdating" => {
            password_runs::updating(&state.paths, run?);
            Some(Ok(serde_json::json!({ "ok": true })))
        }
        "passwordRunEnded" => {
            let step = params
                .get("step")
                .and_then(Value::as_str)
                .unwrap_or("install");
            let code = params.get("code").and_then(Value::as_i64).unwrap_or(-1);
            let output = params
                .get("output")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let ended = match password_runs::ended(&state.paths, run?, step, code, output).await {
                Ok(ended) => ended,
                Err(message) => return Some(Err(message)),
            };
            if let Some((project_id, session_id)) = ended.close {
                let state = state.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(password_runs::CLOSE_AFTER).await;
                    crate::shown_commands::close_terminal(&state, &project_id, &session_id).await;
                });
            }
            Some(Ok(ended.answer))
        }
        _ => None,
    }
}

/// The steps of a switch to an agent's own installer that runs in a terminal
/// (agent_cli/switch_runs.rs), asked by `ghostex agent-cli switch-install`.
async fn switch_run(
    state: &AppState,
    params: &serde_json::Map<String, Value>,
) -> Option<Result<Value, String>> {
    use crate::agent_cli::switch_runs;
    let action = params.get("action").and_then(Value::as_str)?;
    let run = params.get("run").and_then(Value::as_str);
    let code = params.get("code").and_then(Value::as_i64).unwrap_or(-1);
    match action {
        "switchRunStart" => {
            let agent_id = params
                .get("agentId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let pid = params
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok());
            Some(switch_runs::start(&state.paths, run, agent_id, pid).await)
        }
        "switchRunInstalled" => Some(switch_runs::installed(&state.paths, run?, code).await),
        "switchRunEnded" => {
            let step = params
                .get("step")
                .and_then(Value::as_str)
                .unwrap_or("remove");
            let output = params
                .get("output")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let ended = match switch_runs::ended(&state.paths, run?, step, code, output).await {
                Ok(ended) => ended,
                Err(message) => return Some(Err(message)),
            };
            if let Some((project_id, session_id)) = ended.close {
                let state = state.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(crate::agent_cli::password_runs::CLOSE_AFTER).await;
                    crate::shown_commands::close_terminal(&state, &project_id, &session_id).await;
                });
            }
            Some(Ok(ended.answer))
        }
        _ => None,
    }
}
