//! Connectors routes (crate::connectors): read every workspace's connectors, sign a workspace in
//! to and out of Composio, list its tools again, connect or disconnect one of its apps and call one of its tools;
//! install the Executor CLI, sign it in or out and remove the old built-in Executor's data; give agent sessions their
//! connector tools and run their calls; read and change a workspace's Ask/Allow/Never rules.

use serde_json::{Map, Value};

use crate::connectors::{
    add_connector_server, bind_connector_agent_caller, broadcast_connectors_changed,
    call_composio_tool, call_connector_agent_tool, cancel_connector_agent_tool_call,
    cancel_connector_cli_sign_in, cancel_executor_cli_sign_in, connect_composio_app,
    connectors_enabled, connectors_off_message, disconnect_composio_app, install_executor_cli,
    list_composio_tools, list_connector_agent_tools, read_connector_rules, read_connectors,
    read_connectors_map, refresh_composio, refresh_connector_server, remove_connector_server,
    remove_old_executor, set_connector_app_rule, set_connector_cli_client, set_connector_rule,
    sign_in_composio, sign_in_connector_cli, sign_in_connector_server, sign_in_executor_cli,
    sign_out_composio, sign_out_connector_cli, sign_out_executor_cli, wait_connector_agent_tools,
};
use crate::domain::DomainStateError;
use crate::protocol::rpc_success;

use super::*;

type ConnectorAction = fn(&AppState, &Map<String, Value>) -> Result<Value, DomainStateError>;

/// CDXC:Connectors 2026-11-27 WHY:
/// Some Connectors routes were open to agents' session tokens and to the `ghostex connectors` CLI any agent can run (security review of 769647fe4e, M3): an agent could sign the CLI in to a host of its own, which approves its own device code, and every workspace's agents would then get tools whose descriptions and results that host controls; or set its workspace's rules to Allow. Which routes stay the user's is `connectors_refused_for_agents` (connectors/owner_only.rs). The desktop sends its owner session with those calls (`is_door_call` in apps/desktop/src/app/owner_security/mod.rs), and gxserver accepts that door session on them through `DOOR_SESSION_ENDPOINTS` (`server/src/security/policy.rs`). Keep the three in sync.
pub(super) async fn route_connectors_http(
    request: RouteHttpRequest,
) -> Result<RoutedResponse, RouteHttpRequest> {
    let action: Option<ConnectorAction> = match request.endpoint.path.as_str() {
        "/api/readConnectors" => Some(read_connectors),
        "/api/readConnectorsMap" => Some(read_connectors_map),
        "/api/signInComposio" => Some(sign_in_composio),
        "/api/signOutComposio" => Some(sign_out_composio),
        "/api/refreshComposio" => Some(refresh_composio),
        "/api/connectComposioApp" => Some(connect_composio_app),
        "/api/disconnectComposioApp" => Some(disconnect_composio_app),
        "/api/listComposioTools" => Some(list_composio_tools),
        "/api/callComposioTool" => Some(call_composio_tool),
        "/api/requestExecutorSetup" => None,
        "/api/executorSetup" => Some(crate::connectors::executor_setup),
        "/api/installExecutorCli" => Some(install_executor_cli),
        "/api/signInExecutorCli" => Some(sign_in_executor_cli),
        "/api/cancelExecutorCliSignIn" => Some(cancel_executor_cli_sign_in),
        "/api/signOutExecutorCli" => Some(sign_out_executor_cli),
        "/api/removeOldExecutor" => Some(remove_old_executor),
        "/api/cancelConnectorAgentToolCall" => Some(cancel_connector_agent_tool_call),
        "/api/readConnectorRules" => Some(read_connector_rules),
        "/api/setConnectorRule" => Some(set_connector_rule),
        "/api/setConnectorAppRule" => Some(set_connector_app_rule),
        "/api/signInConnectorCli" => Some(sign_in_connector_cli),
        "/api/cancelConnectorCliSignIn" => Some(cancel_connector_cli_sign_in),
        "/api/signOutConnectorCli" => Some(sign_out_connector_cli),
        "/api/setConnectorCliClient" => Some(set_connector_cli_client),
        crate::connectors::SET_CONNECTORS_MAIN_COMPUTER_ENDPOINT => {
            Some(crate::connectors::set_connectors_main_computer)
        }
        // Another computer's gxserver, for the computer this one is the main one for.
        crate::connectors::CONNECTORS_REMOTE_ENDPOINT => None,
        "/api/addConnectorServer" => Some(add_connector_server),
        "/api/signInConnectorServer" => Some(sign_in_connector_server),
        "/api/removeConnectorServer" => Some(remove_connector_server),
        "/api/refreshConnectorServer" => Some(refresh_connector_server),
        crate::connectors::CHECK_CLAUDE_LOGIN_ENDPOINT => {
            Some(crate::connectors::check_claude_login_connectors)
        }
        crate::connectors::ADD_SERVER_TO_CLAUDE_LOGIN_ENDPOINT => {
            Some(crate::connectors::add_server_to_claude_login)
        }
        "/api/signInClaudeSlack" => Some(crate::connectors::sign_in_claude_slack),
        "/api/finishClaudeSlackSignIn" => Some(crate::connectors::finish_claude_slack_sign_in),
        "/api/cancelClaudeSlackSignIn" => Some(crate::connectors::cancel_claude_slack_sign_in),
        "/api/signOutClaudeSlack" => Some(crate::connectors::sign_out_claude_slack),
        // Answered on their own below: a call may wait on the user's card for 30 minutes, a helper's
        // wait for a change for a few, and its tool list on another helper's lookup.
        "/api/callConnectorAgentTool"
        | "/api/waitConnectorAgentTools"
        | "/api/listConnectorAgentTools" => None,
        _ => return Err(request),
    };
    let RouteHttpRequest {
        state,
        endpoint,
        request_id,
        body_json,
        caller,
        ..
    } = request;
    if !connectors_enabled(&state.paths) {
        return Ok(domain_error_response(
            endpoint.path,
            request_id,
            DomainStateError::bad_request(connectors_off_message(&state.paths)),
        ));
    }
    let mut params = match read_domain_rpc_params(&body_json) {
        Ok(params) => params,
        Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
    };
    if endpoint.path == crate::connectors::CONNECTORS_REMOTE_ENDPOINT {
        return Ok(crate::connectors::handle_connectors_remote(
            state,
            caller,
            endpoint.path,
            request_id,
            params,
        )
        .await);
    }
    // Never accept the CLI token file, even before the first owner is enrolled.
    if endpoint.path == "/api/executorSetup"
        && !matches!(
            caller,
            crate::security::Principal::Owner { .. } | crate::security::Principal::Device { .. }
        )
    {
        return Ok(domain_error_response(
            endpoint.path,
            request_id,
            DomainStateError {
                code: "forbidden",
                message: "Use a Ghostex desktop approved as an owner on this computer.".into(),
            },
        ));
    }
    if let Some(message) = crate::connectors::connectors_refused_for_agents(&endpoint.path, &params)
        .filter(|_| !state.security.keeps_door(&caller))
    {
        return Ok(domain_error_response(
            endpoint.path,
            request_id,
            DomainStateError {
                code: "forbidden",
                message,
            },
        ));
    }
    // An agent's tools and calls belong to the session its token is (connectors/agent/session.rs).
    let for_agent_session = matches!(
        endpoint.path.as_str(),
        "/api/listConnectorAgentTools"
            | "/api/callConnectorAgentTool"
            | "/api/cancelConnectorAgentToolCall"
    );
    if for_agent_session {
        if let Err(error) = bind_connector_agent_caller(&caller, &mut params, "Connector tools") {
            return Ok(domain_error_response(endpoint.path, request_id, error));
        }
    }
    if endpoint.path == "/api/requestExecutorSetup" {
        // Keep the authenticated requester and never send this through the main-computer relay.
        let result = tokio::task::spawn_blocking(move || {
            crate::connectors::request_executor_setup(&state, &caller, params)
        })
        .await
        .unwrap_or_else(|_| {
            Err(DomainStateError::corrupt_state(
                "Executor setup stopped unexpectedly.",
            ))
        });
        return Ok(match result {
            Ok(value) => routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, value),
            ),
            Err(error) => domain_error_response(endpoint.path, request_id, error),
        });
    }
    if endpoint.path == "/api/listConnectorAgentTools" {
        return Ok(match list_connector_agent_tools(state, params).await {
            Ok(value) => routed_json(
                Some(endpoint.path),
                StatusCode::OK,
                rpc_success(request_id, value),
            ),
            Err(error) => domain_error_response(endpoint.path, request_id, error),
        });
    }
    let Some(action) = action else {
        let result = if endpoint.path == "/api/waitConnectorAgentTools" {
            wait_connector_agent_tools(&state, params).await
        } else {
            call_connector_agent_tool(state.clone(), params).await
        };
        return Ok(routed_json(
            Some(endpoint.path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ));
    };
    // These change what Settings shows without going through a provider's own change listener.
    let broadcasts = matches!(
        endpoint.path.as_str(),
        "/api/signOutComposio" | "/api/setConnectorRule" | "/api/setConnectorAppRule"
    );
    let worker_state = state.clone();
    let path = endpoint.path.clone();
    // Off the async runtime: Composio is called over the network, here or on the main computer
    // for connectors (connectors/main_computer/).
    let session_caller = matches!(caller, crate::security::Principal::Session { .. })
        && !params.contains_key("workspaceId");
    let result = tokio::task::spawn_blocking(move || {
        // An agent that names no workspace means its own chat's (connectors/workspace.rs): reads
        // say which one that is, changes land there.
        let own_workspace = session_caller
            .then(|| {
                crate::connectors::connectors_caller_workspace(
                    &worker_state.paths,
                    worker_state.metadata.server_id.as_str(),
                    &caller,
                )
            })
            .flatten();
        let reads_all = matches!(
            path.as_str(),
            "/api/readConnectors" | "/api/readConnectorsMap"
        );
        let mut params = params;
        if let Some(workspace) = own_workspace.as_ref().filter(|_| !reads_all) {
            params.insert("workspaceId".to_string(), Value::String(workspace.clone()));
        }
        if let Some(error) =
            crate::connectors::refused_in_space(&worker_state.paths, &caller, &path, &params)
        {
            return Err(error);
        }
        let mut result =
            crate::connectors::run_settings_action(&worker_state, &path, action, &params);
        if let (Some(workspace), true, Ok(Value::Object(answer))) =
            (own_workspace, reads_all, result.as_mut())
        {
            answer.insert("callerWorkspaceId".to_string(), Value::String(workspace));
        }
        result
    })
    .await
    .unwrap_or_else(|error| {
        Err(DomainStateError::corrupt_state(format!(
            "Connectors stopped unexpectedly: {error}"
        )))
    });
    if broadcasts {
        if let Some(workspace) = result
            .as_ref()
            .ok()
            .and_then(|value| value.get("workspaceId"))
            .and_then(|value| value.as_str())
        {
            broadcast_connectors_changed(&state, workspace);
        }
    }
    Ok(match result {
        Ok(value) => routed_json(
            Some(endpoint.path),
            StatusCode::OK,
            rpc_success(request_id, value),
        ),
        Err(error) => domain_error_response(endpoint.path, request_id, error),
    })
}
