//! An agent's call to the hub's remote MCP server tools: `mcp_search_tools` reads, and
//! `mcp_call_tool` runs a server's tool at once when the server marks it read-only, else under the
//! workspace's rules (and Ghostex's card when they say ask).
//!
//! CDXC:Connectors 2026-12-11 WHY:
//! Only the server can say which of its tools merely read, through MCP's `readOnlyHint`; a tool without it is treated as one that changes something and follows the rules. A server the user connected could do anything its tools say anyway, so trusting its own read-only mark adds no reach it didn't have.

use std::sync::Arc;

use serde_json::Value;

use crate::server::AppState;

use super::super::servers;
use super::calls::{blocking, permission, text_result, Permission};
use super::cards::CARD_TIMEOUT;
use super::session::AgentSession;

pub(super) fn is_server_tool(tool: &str) -> bool {
    tool == servers::SEARCH_TOOL || tool == servers::CALL_TOOL
}

pub(super) async fn call(
    state: &Arc<AppState>,
    session: &AgentSession,
    call_id: Option<&str>,
    tool: String,
    arguments: Value,
) -> Value {
    let (paths, workspace) = (state.paths.clone(), session.workspace.clone());
    if tool == servers::SEARCH_TOOL {
        return match blocking(move || servers::search(&paths, &workspace, &arguments)).await {
            Some(Ok(text)) => text_result(text, false),
            Some(Err(error)) => text_result(error, true),
            None => text_result("The call stopped unexpectedly.", true),
        };
    }
    let planned = {
        let (paths, workspace, arguments) = (paths.clone(), workspace.clone(), arguments.clone());
        blocking(move || servers::plan_call(&paths, &workspace, &arguments))
            .await
            .unwrap_or_else(|| Err("The call stopped unexpectedly.".to_string()))
    };
    let connection = arguments
        .get("connection")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let planned: servers::PlannedCall = match planned {
        Ok(planned) => planned,
        Err(error) => return failed(state, session, connection, error).await,
    };
    let tool_arguments = arguments
        .get("arguments")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    if !planned.read_only {
        let name = planned.connection.display_name();
        let permission = permission(
            state,
            session,
            call_id,
            &name,
            vec![planned.facts()],
            vec![format!("{} ({name})", planned.tool)],
            vec![tool_arguments.clone()],
            CARD_TIMEOUT,
        )
        .await;
        if let Permission::Refused(text) = permission {
            return text_result(text, true);
        }
    }
    match blocking(move || servers::call_tool(&paths, &workspace, &planned, &tool_arguments)).await
    {
        Some(Ok((text, is_error))) => text_result(text, is_error),
        Some(Err(failure)) if failure.did_not_run => {
            failed(state, session, connection, failure.text).await
        }
        // It may have run: the agent has to find out before it repeats anything.
        Some(Err(failure)) => text_result(failure.text, true),
        None => text_result("The call stopped unexpectedly.", true),
    }
}

/// A call that surely didn't run: with a Sign in row above the chat when its connection isn't signed in
/// (sign_in_row.rs), else `error` as it is.
async fn failed(
    state: &Arc<AppState>,
    session: &AgentSession,
    connection: String,
    error: String,
) -> Value {
    let (state, session) = (state.clone(), session.clone());
    let asked = blocking(move || super::sign_in_row::ask(&state, &session, &connection)).await;
    text_result(asked.flatten().unwrap_or(error), true)
}
