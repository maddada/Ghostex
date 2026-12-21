//! What the server-connection routes do: add a remote MCP server to a workspace (a known service
//! or an address, with an optional name), sign one in again, remove one, and how each shows in
//! `/api/readConnectors`. Blocking (servers are called over the network).

use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::server::AppState;

use super::super::api::{failed, redirect_base, workspace_param};
use super::connections::{self, Connection};
use super::{signin, tools};

fn connection_json(paths: &GxserverPaths, connection: &Connection) -> Value {
    let (listed, tool_count, error) = connections::with_live(paths, &connection.id, |live| {
        (live.listed, live.tools.len(), live.error.clone())
    });
    json!({
        "id": connection.id,
        "name": connection.display_name(),
        "label": connection.label,
        "service": connection.service,
        "serviceName": connection.service_name,
        "url": connection.shown_url(),
        "signedIn": connection.ready(),
        "needsSignIn": !connection.ready(),
        "toolCount": listed.then_some(tool_count),
        "error": error,
    })
}

/// A workspace's connections as `/api/readConnectors` shows them (`servers`). Lists a signed-in
/// connection's tools in the background when this process hasn't yet.
pub(crate) fn servers_status(paths: &GxserverPaths, workspace: &str) -> Value {
    let list = connections::list(paths, workspace);
    for connection in &list {
        let due = connection.ready()
            && connections::with_live(paths, &connection.id, |live| {
                !live.listed && live.list_attempted_at.is_none()
            });
        if due {
            connections::with_live(paths, &connection.id, |live| {
                live.list_attempted_at = Some(std::time::Instant::now())
            });
            tools::refresh_soon(paths, workspace, &connection.id);
        }
    }
    json!({
        "connections": list.iter().map(|connection| connection_json(paths, connection)).collect::<Vec<_>>(),
        "unreadable": list.is_empty() && connections::unreadable(paths, workspace),
    })
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> &'a str {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// `/api/addConnectorServer`: `server` (a known service such as `linear`, or an https address)
/// and an optional `name`; answers the connection and the page to sign in at (`signInUrl`), if
/// the server asks for one.
pub(crate) fn add_connector_server(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let name = Some(text(params, "name")).filter(|name| !name.is_empty());
    let (connection, url) = signin::add(
        &state.paths,
        &workspace,
        text(params, "server"),
        name,
        &redirect_base(state),
    )
    .map_err(failed)?;
    Ok(json!({
        "workspaceId": workspace,
        "connection": connection_json(&state.paths, &connection),
        "signInUrl": url,
    }))
}

fn named(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(String, Connection), DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let reference = text(params, "connection");
    if reference.is_empty() {
        return Err(failed("Name the connection.".to_string()));
    }
    let connection = connections::find(&state.paths, &workspace, reference).ok_or_else(|| {
        failed(format!(
            "This workspace has no connection named \"{reference}\"."
        ))
    })?;
    Ok((workspace, connection))
}

/// `/api/signInConnectorServer`: signs `connection` (its id or name) in again; `signInUrl` is
/// the page to open, none when it works already.
pub(crate) fn sign_in_connector_server(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (workspace, connection) = named(state, params)?;
    let url = signin::sign_in(
        &state.paths,
        &workspace,
        &connection.id,
        &redirect_base(state),
    )
    .map_err(failed)?;
    connections::notify_changed(&workspace);
    Ok(json!({
        "workspaceId": workspace,
        "connection": connection_json(&state.paths, &connection),
        "signInUrl": url,
    }))
}

/// `/api/removeConnectorServer`: forgets `connection` (its id or name) and its sign-in.
pub(crate) fn remove_connector_server(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (workspace, connection) = named(state, params)?;
    signin::remove(&state.paths, &workspace, &connection.id);
    Ok(json!({ "workspaceId": workspace, "removed": connection.display_name() }))
}

/// `/api/refreshConnectorServer`: lists `connection`'s tools again.
pub(crate) fn refresh_connector_server(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (workspace, connection) = named(state, params)?;
    tools::refresh(&state.paths, &workspace, &connection.id).map_err(failed)?;
    let connection =
        connections::get(&state.paths, &workspace, &connection.id).unwrap_or(connection);
    Ok(json!({
        "workspaceId": workspace,
        "connection": connection_json(&state.paths, &connection),
    }))
}
