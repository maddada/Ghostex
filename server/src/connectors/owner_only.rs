//! What agents (and the `ghostex connectors` CLI they run) may change in Connectors, and what only
//! the user's own Ghostex app or a paired phone may change (`SecurityState::keeps_door`).
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User: "allow agents like Ghostex AI to be able to configure connections for me and add a guide about these features so any agent the user uses can help him connect stuff correctly or tell him to go to settings to connect slack/google etc and what's best way for each one based on different criteria". So agents may add, connect, reconnect and check connections: add one of the services Ghostex knows (its own server's address is Ghostex's, never the agent's), connect a Composio app, sign Composio, gh, gws or the Executor CLI in to its usual host, and pick the main computer for connectors. This supersedes the P3 thread's owner-only add and the P4 thread's owner-only main computer pick, which were those threads' own choices. Every sign-in still happens in the user's browser on the service's own page, never with a password typed by an agent. What stays the user's: a server by an address of the agent's choosing (its tool descriptions and results would reach every agent in the workspace), the Executor CLI's own host, This computer, install and cleanup, the Ask / Allow / Never rules, adding a server to a Claude login, and removing anything (a connection, a Composio app, a sign-in).
//! SEE-ALSO: server/src/server/route_http/connectors.rs (the gate), server/src/security/policy.rs `DOOR_SESSION_ENDPOINTS` and apps/desktop/src/app/owner_security/mod.rs `is_door_call` (the routes the app sends its owner session on), server/src/ghostex_cli/guide/connectors.md (what agents are told).

use serde_json::{Map, Value};

use super::servers::own_server_service;

/// Routes only the user's own app or a paired phone may call.
const OWNER_ONLY: [&str; 14] = [
    // Changes what a Claude login loads (claude_logins/add_server.rs).
    super::ADD_SERVER_TO_CLAUDE_LOGIN_ENDPOINT,
    // Slack on a Claude account (claude_slack/api.rs).
    "/api/signInClaudeSlack",
    "/api/finishClaudeSlackSignIn",
    "/api/cancelClaudeSlackSignIn",
    "/api/signOutClaudeSlack",
    "/api/installExecutorCli",
    "/api/signOutExecutorCli",
    "/api/removeOldExecutor",
    "/api/setConnectorRule",
    "/api/setConnectorAppRule",
    // Removing a connection.
    "/api/removeConnectorServer",
    "/api/disconnectComposioApp",
    "/api/signOutComposio",
    "/api/signOutConnectorCli",
];

/// Why an agent's call to `path` is refused, with where the user does it instead; `None` when
/// agents may make it.
pub(crate) fn refused_for_agents(path: &str, params: &Map<String, Value>) -> Option<String> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    if path == "/api/addConnectorServer" {
        let server = text("server");
        if own_server_service(&server).is_some() {
            return None;
        }
        return Some(format!(
            "Only the user adds a server by its address. Open it for them with `ghostex connectors open services` (Connect app > Custom MCP server){}.",
            if server.is_empty() { String::new() } else { format!(" and tell them the address, {server}") }
        ));
    }
    if path == "/api/signInExecutorCli" {
        if params.get("local").and_then(Value::as_bool) == Some(true) {
            return Some("Only the owner can pick This computer directly. Ask from a chat on the connectors hub with `ghostex connectors executor setup --server-id <id> --local`.".to_string());
        }
        if !text("host").is_empty() {
            return Some("Only the user signs Executor in to a self-hosted address. Open it for them with `ghostex connectors open executor`, or sign in to executor.sh with `ghostex connectors executor sign-in`.".to_string());
        }
        return None;
    }
    if !OWNER_ONLY.contains(&path) {
        return None;
    }
    if path == "/api/installExecutorCli" {
        return Some("Only the owner can install Executor directly. On the main computer for connectors, ask for a one-time approval with `ghostex connectors executor setup --server-id <id>`. Check the computer first with `ghostex connectors main`.".into());
    }
    let (what, section) = match path {
        "/api/setConnectorRule" | "/api/setConnectorAppRule" => {
            ("Ask / Allow / Never rules are", "rules")
        }
        "/api/removeConnectorServer" | "/api/disconnectComposioApp" => {
            ("Removing a connection is", "services")
        }
        "/api/signOutComposio" | "/api/signOutConnectorCli" => ("Signing out is", "sources"),
        p if p == super::ADD_SERVER_TO_CLAUDE_LOGIN_ENDPOINT => {
            ("Adding a server to a Claude login is", "map")
        }
        "/api/signInClaudeSlack"
        | "/api/finishClaudeSlackSignIn"
        | "/api/cancelClaudeSlackSignIn"
        | "/api/signOutClaudeSlack" => ("Signing a Claude account in to Slack is", "services"),
        _ => ("Signing out and cleaning up Executor are", "executor"),
    };
    Some(format!(
        "{what} the user's, in Settings > Connectors in the Ghostex app. Open it for them with `ghostex connectors open {section}`."
    ))
}
