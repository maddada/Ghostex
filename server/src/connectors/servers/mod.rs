//! Official remote MCP servers (Linear, Notion, Atlassian, Sentry… or any address) as a source of
//! the Connectors Hub: each workspace's named connections, each signed in once in the browser and
//! held by gxserver like Composio's sign-in, and their tools reaching agents through
//! `ghostex-connectors`' two fixed tools (search, then call). Split by concern; re-exported here.

mod api;
mod catalog;
mod connections;
mod oauth_route;
mod signin;
mod tools;

pub(crate) use api::{
    add_connector_server, refresh_connector_server, remove_connector_server, servers_status,
    sign_in_connector_server,
};
pub(crate) use catalog::{catalog_json, find as find_known_service, own_server_service};
pub(crate) use connections::{
    find as find_connection, list as connections_of, set_changed_listener, Connection,
};
pub(crate) use oauth_route::serve_server_oauth_redirect;
pub(crate) use signin::OAUTH_REDIRECT_PATH;
pub(crate) use tools::call as call_tool;
pub(crate) use tools::{apps, hub_tools, plan_call, search, PlannedCall, CALL_TOOL, SEARCH_TOOL};
