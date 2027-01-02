//! What the Connectors routes do: read every workspace's connectors, sign a workspace in to and
//! out of Composio, list its tools again, and connect one of its apps. All blocking (Composio is
//! called over the network), so the routes run these on `spawn_blocking`.
//!
//! CDXC:Connectors 2026-10-15 DECISION:
//! User: connectors (Composio apps, later the user's own MCP servers) live on a Settings > Connectors page that every agent can use (Claude, Codex and OpenDots' dots), not inside OpenDots only, because they are needed for MCPs and connectors in general.

use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::composio;
use super::workspace::{connector_workspaces, resolve_workspace};

pub(super) fn workspace_param(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<String, DomainStateError> {
    resolve_workspace(
        &state.paths,
        params.get("workspaceId").and_then(Value::as_str),
    )
}

pub(super) fn failed(message: String) -> DomainStateError {
    DomainStateError::bad_request(message)
}

/// gxserver's own origin on this computer, where Composio sends the browser back.
pub(super) fn redirect_base(state: &AppState) -> String {
    format!(
        "http://{}:{}",
        state.config.listeners.local.host, state.config.listeners.local.port
    )
}

pub(super) fn composio_status(state: &AppState, workspace: &str) -> Value {
    let signed_in = composio::signed_in(&state.paths, workspace);
    json!({
        "signedIn": signed_in,
        "unreadable": !signed_in && composio::sign_in_unreadable(&state.paths, workspace),
        "apps": if signed_in { composio::apps(&state.paths, workspace) } else { Vec::new() },
        "suggestedApps": composio::suggested_apps(),
    })
}

/// `/api/readConnectors`: every workspace's connectors (or the one `workspaceId` names), in the
/// sidebar's order. Never waits on Composio unless asked: `recheckApps: "background"` (Settings
/// opening Connectors) asks Composio again which apps are connected and announces a change,
/// `recheckApps: "wait"` (`ghostex connectors status`) asks before answering.
pub(crate) fn read_connectors(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let only = match params.get("workspaceId").and_then(Value::as_str) {
        Some(_) => Some(workspace_param(state, params)?),
        None => None,
    };
    let recheck = params.get("recheckApps").and_then(Value::as_str);
    let workspaces = connector_workspaces(&state.paths)?
        .into_iter()
        .filter(|workspace| only.as_deref().is_none_or(|only| only == workspace.id))
        .map(|workspace| {
            let mut composio = None;
            match recheck {
                Some("background") => composio::recheck_connected_soon(&state.paths, &workspace.id),
                Some("wait") if composio::signed_in(&state.paths, &workspace.id) => {
                    if let Err(error) = composio::recheck_connected(&state.paths, &workspace.id) {
                        let mut status = composio_status(state, &workspace.id);
                        status["appsCheckFailed"] = json!(error);
                        composio = Some(status);
                    }
                }
                _ => {}
            }
            json!({
                "workspaceId": workspace.id,
                "name": workspace.name,
                "composio": composio.unwrap_or_else(|| composio_status(state, &workspace.id)),
                "rules": super::agent::connector_rules(state, &workspace.id),
                "cli": super::cli::status(&state.paths, &workspace.id),
                "servers": super::servers::servers_status(&state.paths, &workspace.id),
                "claudeSlack": super::claude_slack_status(state, &workspace.id),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "workspacesEnabled": crate::workspaces::workspaces_feature_enabled(),
        "secretsSealedWith": crate::vault::vault_backend(&state.paths),
        "workspaces": workspaces,
        "executor": super::executor::status(&state.paths),
        "serverCatalog": super::servers::catalog_json(),
        "codexMcpFailures": super::codex_mcp::failures(&state.paths),
    }))
}

/// `/api/signInComposio`: the page to open in the browser, or none when already signed in.
pub(crate) fn sign_in_composio(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let url = composio::sign_in(&state.paths, &workspace, &redirect_base(state)).map_err(failed)?;
    Ok(json!({ "workspaceId": workspace, "signInUrl": url }))
}

/// `/api/signOutComposio`.
pub(crate) fn sign_out_composio(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    composio::sign_out(&state.paths, &workspace);
    Ok(json!({ "workspaceId": workspace, "signedIn": false }))
}

/// `/api/refreshComposio`: lists the workspace's tools and connected apps again.
pub(crate) fn refresh_composio(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    composio::refresh(&state.paths, &workspace).map_err(failed)?;
    Ok(json!({
        "workspaceId": workspace,
        "composio": composio_status(state, &workspace),
    }))
}

/// `/api/connectComposioApp`: the sign-in page for one app (`app`: a Composio toolkit slug such
/// as `gmail`), or `alreadyConnected`.
pub(crate) fn connect_composio_app(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let app = params
        .get("app")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let started = composio::start_connect(&state.paths, &workspace, app).map_err(failed)?;
    Ok(json!({
        "workspaceId": workspace,
        "app": app.trim().to_lowercase(),
        "name": started.name,
        "alreadyConnected": started.already_connected,
        "url": started.url,
    }))
}

/// `/api/disconnectComposioApp`: removes one app (`app`: a Composio toolkit slug such as
/// `linear`) from the workspace's Composio account, leaving its sign-in and other apps alone.
/// `wasConnected` is false when Composio had no account for it.
pub(crate) fn disconnect_composio_app(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    if !composio::signed_in(&state.paths, &workspace) {
        return Err(failed(composio::NOT_CONNECTED.to_string()));
    }
    let app = params
        .get("app")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let done = composio::disconnect(&state.paths, &workspace, app).map_err(failed)?;
    Ok(json!({
        "workspaceId": workspace,
        "app": app.trim().to_lowercase(),
        "name": done.name,
        "wasConnected": done.was_connected,
        "composio": composio_status(state, &workspace),
    }))
}

/// `/api/listComposioTools`: the tools the workspace's agents would get, by name, or whole
/// (`full`: name, description and input schema).
pub(crate) fn list_composio_tools(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    if !composio::signed_in(&state.paths, &workspace) {
        return Err(failed(
            if composio::sign_in_unreadable(&state.paths, &workspace) {
                composio::UNREADABLE
            } else {
                composio::NOT_CONNECTED
            }
            .to_string(),
        ));
    }
    let tools = composio::mcp_tools(&state.paths, &workspace);
    if params.get("full").and_then(Value::as_bool) == Some(true) {
        return Ok(json!({ "workspaceId": workspace, "tools": tools }));
    }
    let names = tools
        .iter()
        .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_string))
        .collect::<Vec<_>>();
    Ok(json!({ "workspaceId": workspace, "tools": names }))
}

/// `/api/callComposioTool`: runs one of the workspace's Composio tools (`tool`, `arguments`) and
/// returns its output as text.
///
/// CDXC:Connectors 2026-10-15 WHY:
/// The user decided Ghostex asks with its own card before a connector sends, posts, creates, changes or deletes anything; until that card exists, such calls are refused here instead of running unasked.
pub(crate) fn call_composio_tool(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let tool = params
        .get("tool")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if tool.is_empty() {
        return Err(failed("Name the tool to call.".to_string()));
    }
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if composio::call_decision(tool, &arguments) == composio::ComposioDecision::Ask {
        return Err(failed(format!(
            "{} could change something in your apps (send, post, create, edit or delete). Ghostex can't ask you about those yet, so only reads run for now.",
            composio::call_label(tool, &arguments)
        )));
    }
    let output = composio::call_tool(&state.paths, &workspace, tool, &arguments).map_err(failed)?;
    let output = clip_cli_composio_output(&output);
    Ok(json!({ "workspaceId": workspace, "tool": tool, "output": output }))
}

/// Bounds `/api/callComposioTool` output (`ghostex connectors call` and pre-checks) at 30,000
/// characters, stating the full length when cut.
fn clip_cli_composio_output(text: &str) -> String {
    const LIMIT: usize = super::agent::CONNECTOR_INLINE_LIMIT_CHARS;
    let (prefix, body) = match text.strip_prefix("Error: ") {
        Some(body) => ("Error: ", body),
        None => ("", text),
    };
    let total = body.chars().count();
    if total <= LIMIT {
        return text.to_string();
    }
    let end = body
        .char_indices()
        .nth(LIMIT)
        .map_or(body.len(), |(i, _)| i);
    format!(
        "{prefix}{}…[truncated: showed {LIMIT} of {total} characters. Ask for fewer items or a smaller range.]",
        &body[..end]
    )
}

#[cfg(test)]
mod cli_clip_tests {
    use super::*;

    #[test]
    fn cli_composio_output_clips_past_30000_with_full_length() {
        let short = "ok".repeat(100);
        assert_eq!(clip_cli_composio_output(&short), short);

        let long = "a".repeat(35_000);
        let clipped = clip_cli_composio_output(&long);
        assert!(clipped.contains("showed 30000 of 35000 characters"));

        let long_err = format!("Error: {}", "e".repeat(35_000));
        let clipped_err = clip_cli_composio_output(&long_err);
        assert!(clipped_err.starts_with("Error: "));
        assert!(clipped_err.contains("showed 30000 of 35000 characters"));
    }
}

/// The apps (Composio slugs) connected in `workspace`, as Connectors last saw them; none while it
/// isn't signed in. No network call (a due refresh runs in the background).
pub(crate) fn composio_connected_apps(
    paths: &crate::paths::GxserverPaths,
    workspace: &str,
) -> Vec<String> {
    if !composio::signed_in(paths, workspace) {
        return Vec::new();
    }
    composio::apps(paths, workspace)
        .iter()
        .filter(|app| app["connected"] == Value::Bool(true))
        .filter_map(|app| app["slug"].as_str().map(str::to_string))
        .collect()
}
