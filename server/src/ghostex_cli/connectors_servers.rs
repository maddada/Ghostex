//! `ghostex connectors list | add | reconnect | remove`: a workspace's connections to remote MCP
//! servers (crate::connectors servers/), each signed in once in the browser.

use serde_json::{json, Map, Value};

use super::args::Flags;
use super::connectors::slow;
use super::rpc::{self, CliError, CliResult};

/// `list`: the workspace's server connections, one per line, then its Composio apps.
pub(super) fn list(params: Map<String, Value>, flags: &Flags) -> CliResult<()> {
    let result = rpc::call_gxserver_rpc("/api/readConnectors", &Value::Object(params), flags)?;
    let workspaces = result
        .get("workspaces")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let several = workspaces.len() > 1;
    for workspace in workspaces {
        let name = workspace
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Workspace");
        if several {
            println!("{name}:");
        }
        let connections = workspace
            .pointer("/servers/connections")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let apps: Vec<String> = workspace
            .pointer("/composio/apps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|app| app.get("connected").and_then(Value::as_bool) == Some(true))
            .filter_map(|app| app.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        if connections.is_empty() && apps.is_empty() {
            println!("  Nothing connected yet. Add a service with: ghostex connectors add linear");
        }
        for connection in connections {
            let text = |key: &str| {
                connection
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            let state = if connection.get("signedIn").and_then(Value::as_bool) == Some(true) {
                match connection.get("toolCount").and_then(Value::as_u64) {
                    Some(count) => format!("connected, {count} tools"),
                    None => "connected".to_string(),
                }
            } else {
                "needs a sign-in (ghostex connectors reconnect)".to_string()
            };
            println!(
                "  {}  [{}]  {}  {}",
                text("name"),
                text("id"),
                text("url"),
                state
            );
        }
        if !apps.is_empty() {
            println!("  Composio: {}", apps.join(", "));
        }
    }
    Ok(())
}

fn finish_sign_in(
    result: &Value,
    open: bool,
    open_in_browser: impl Fn(&str) -> CliResult<()>,
) -> CliResult<()> {
    let name = result
        .pointer("/connection/name")
        .and_then(Value::as_str)
        .unwrap_or("The server");
    match result.get("signInUrl").and_then(Value::as_str) {
        Some(url) => {
            println!("Sign in to {name} in your browser:\n{url}");
            if open {
                open_in_browser(url)?;
            }
            println!("Then check with: ghostex connectors list");
        }
        None => println!(
            "{name} is connected. Agents in this workspace find its tools with mcp_search_tools."
        ),
    }
    Ok(())
}

/// `add <service|url> [--name <name>]`.
pub(super) fn add(
    rest: &[String],
    mut params: Map<String, Value>,
    flags: &Flags,
    open: bool,
    open_in_browser: impl Fn(&str) -> CliResult<()>,
) -> CliResult<()> {
    let server = rest.join(" ");
    let server = server.trim();
    if server.is_empty() {
        return Err(CliError::Other(
            "Name the service or paste its server address: ghostex connectors add linear, or ghostex connectors add https://example.com/mcp --name work.".to_string(),
        ));
    }
    params.insert("server".to_string(), json!(server));
    if let Some(name) = flags.string_value("name") {
        params.insert("name".to_string(), json!(name));
    }
    let result = rpc::call_gxserver_rpc(
        "/api/addConnectorServer",
        &Value::Object(params),
        &slow(flags),
    )?;
    finish_sign_in(&result, open, open_in_browser)
}

fn connection_param(rest: &[String], verb: &str) -> CliResult<String> {
    let reference = rest.join(" ");
    let reference = reference.trim();
    if reference.is_empty() {
        return Err(CliError::Other(format!(
            "Name the connection: ghostex connectors {verb} <name>, as `ghostex connectors list` shows it."
        )));
    }
    Ok(reference.to_string())
}

/// `reconnect <name>`: signs a connection in again.
pub(super) fn reconnect(
    rest: &[String],
    mut params: Map<String, Value>,
    flags: &Flags,
    open: bool,
    open_in_browser: impl Fn(&str) -> CliResult<()>,
) -> CliResult<()> {
    params.insert(
        "connection".to_string(),
        json!(connection_param(rest, "reconnect")?),
    );
    let result = rpc::call_gxserver_rpc(
        "/api/signInConnectorServer",
        &Value::Object(params),
        &slow(flags),
    )?;
    finish_sign_in(&result, open, open_in_browser)
}

/// `remove <name>`.
pub(super) fn remove(
    rest: &[String],
    mut params: Map<String, Value>,
    flags: &Flags,
) -> CliResult<()> {
    params.insert(
        "connection".to_string(),
        json!(connection_param(rest, "remove")?),
    );
    let result =
        rpc::call_gxserver_rpc("/api/removeConnectorServer", &Value::Object(params), flags)?;
    let name = result
        .get("removed")
        .and_then(Value::as_str)
        .unwrap_or("The connection");
    println!("Removed {name}. Agents in this workspace no longer get its tools.");
    Ok(())
}
