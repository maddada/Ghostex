//! `/api/readConnectorsMap`: Settings > Connectors' answer, per workspace: which services each
//! agent account reaches and how (through the hub, as its Claude login's own claude.ai connector,
//! or from its own MCP settings), and what the agents' own settings hold, with Share with all agents where a
//! hub source can take it. Computed here so the desktop, the web build and the phone show the same
//! map; read-only, and never waits on Composio.
//!
//! CDXC:Connectors 2026-12-21 DECISION:
//! User (Q2122, "Keep both", settling Q2121): when an agent has its own copy of an app the hub shares (a Claude login's claude.ai connector, or a server in the agent's own settings), both copies load and nothing warns about it: "duplicating the tools is fine since it would unblock the agent and these tools for each connector aren't that heavy anyways since agents use progressive exposure with tool search now". Supersedes Q1102 ("the account's own wins"), which left the hub's copy out for such a Claude login and refused its calls; so a cell lists every way an agent reaches the app, and there is no `leftOut` or `twoWays` any more (older phones read both as false).
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Connectors Hub, Q1096 A, "Ghostex is the hub"): gxserver's `ghostex-connectors` tool server is the gateway; Composio, Executor, official remote MCP servers, local servers and gh/gws plug in underneath as sources. So the map lists sources by name under one hub column per agent, and an agent's own servers are offered Move to hub rather than Ghostex editing their files.
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Q1101 A, "workspaces own connections", keeping 2026-10-15's per-workspace connectors): a chat gets its workspace's connections whatever account runs it, and one account used in two workspaces gets each workspace's set. So the map is drawn per workspace, with each Claude login pinned to it (all of them while none is pinned) as its own column.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::accounts::model::Provider;
use crate::domain::DomainStateError;
use crate::server::AppState;

use super::agent_settings::{claude_settings, other_agents, remove_hint, AgentSettings};
use super::services::{hub_can_hold, service_key, service_name};

/// Where an agent gets `ghostex-connectors` at launch (connectors/agent/launch.rs): `all` its
/// sessions, `native` its Native chats only, or none. Keep in step when another agent gets the
/// hub.
fn hub_reach(agent: &str) -> Option<&'static str> {
    match agent {
        "claude" | "codex" => Some("all"),
        "antigravity" | "grok" | "opencode" => Some("native"),
        _ => None,
    }
}

fn agent_label(agent: &str) -> &'static str {
    match agent {
        "claude" => "Claude",
        "codex" => "Codex",
        "opencode" => "OpenCode",
        "antigravity" => "Antigravity",
        "grok" => "Grok Build",
        _ => "Agent",
    }
}

/// One column of a workspace's map.
struct Column {
    id: String,
    agent: &'static str,
    label: String,
    detail: String,
    /// The Claude login's claude.ai connectors, as service keys with their names.
    claude_ai: BTreeMap<String, String>,
    settings: Option<AgentSettings>,
    /// The `CLAUDE_CONFIG_DIR` of a saved Claude login, for its remove command.
    config_dir: Option<PathBuf>,
    /// A saved Claude login (its `id` is the account's), which the Claude logins helper can open.
    saved_login: bool,
    /// The account's identity, for what Ghostex signed it in to.
    identity: String,
}

impl Column {
    fn gets_hub(&self) -> bool {
        hub_reach(self.agent).is_some()
    }

    fn own_services(&self) -> BTreeSet<String> {
        self.settings
            .iter()
            .flat_map(|settings| settings.servers.iter().map(|server| server.service.clone()))
            .collect()
    }
}

fn claude_ai_apps(apps: &[String]) -> BTreeMap<String, String> {
    apps.iter()
        .map(|app| (service_key(app), app.clone()))
        .collect()
}

/// The Claude columns of one workspace: the logins pinned to it, all saved logins while none is,
/// and the default login when no login is saved.
fn claude_columns(
    home: &Path,
    registry: &crate::accounts::model::Registry,
    pinned: &[String],
) -> Vec<Column> {
    let logins: Vec<_> = registry
        .accounts
        .iter()
        .filter(|account| account.provider == Provider::Claude && !account.user_disabled)
        .filter(|account| !account.selector.trim().is_empty())
        .filter(|account| pinned.is_empty() || pinned.contains(&account.id))
        .collect();
    if logins.is_empty() {
        let file = ghostex_paths::agent_homes::claude_json_path(home);
        if !file.is_file() {
            return Vec::new();
        }
        return vec![Column {
            id: "claude".to_string(),
            agent: "claude",
            label: "Claude".to_string(),
            detail: "Default login".to_string(),
            claude_ai: claude_ai_apps(
                &crate::accounts::claude_connectors::read_file_claude_ai_connectors(&file),
            ),
            settings: claude_settings(&file),
            config_dir: None,
            saved_login: false,
            identity: String::new(),
        }];
    }
    logins
        .into_iter()
        .map(|account| {
            let config_dir =
                crate::accounts::claude_connectors::account_config_dir(home, &account.selector);
            let settings = config_dir
                .as_ref()
                .and_then(|dir| claude_settings(&dir.join(".claude.json")));
            let connectors = crate::accounts::claude_connectors::read_account_claude_ai_connectors(
                home,
                &account.selector,
                &account.identity,
            );
            Column {
                id: account.id.clone(),
                agent: "claude",
                label: account.display_name(),
                detail: account
                    .identity
                    .split(':')
                    .next()
                    .unwrap_or_default()
                    .to_string(),
                claude_ai: claude_ai_apps(&connectors.apps),
                settings,
                config_dir,
                saved_login: true,
                identity: account.identity.clone(),
            }
        })
        .collect()
}

/// A service the hub has for a workspace, and through which sources.
#[derive(Default)]
struct HubService {
    name: String,
    sources: BTreeSet<String>,
    /// Reached by every agent's environment (gh, gws), not only the agents with the hub's tools.
    every_agent: bool,
    /// The Composio apps that hold it (Jira and Confluence are both Atlassian), for Settings'
    /// Disconnect.
    composio_apps: Vec<String>,
    /// The remote MCP server connections that reach it (their ids), for Sign in again and Remove.
    connection_ids: Vec<String>,
}

/// Adds `source` to the hub's entry for `slug`, which it makes when it has none.
fn add_to_hub<'a>(
    hub: &'a mut BTreeMap<String, HubService>,
    slug: &str,
    name: &str,
    source: &str,
    every_agent: bool,
) -> &'a mut HubService {
    let entry = hub.entry(service_key(slug)).or_default();
    if entry.name.is_empty() {
        entry.name = service_name(&service_key(slug), name);
    }
    entry.sources.insert(source.to_string());
    entry.every_agent |= every_agent;
    entry
}

fn hub_services(
    state: &AppState,
    workspace: &str,
    executor: &Value,
) -> BTreeMap<String, HubService> {
    let mut hub: BTreeMap<String, HubService> = BTreeMap::new();
    for slug in super::super::api::composio_connected_apps(&state.paths, workspace) {
        add_to_hub(&mut hub, &slug, "", "Composio", false)
            .composio_apps
            .push(slug.clone());
    }
    if executor.get("usable").and_then(Value::as_bool) == Some(true) {
        for app in executor
            .get("apps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let slug = app.get("slug").and_then(Value::as_str).unwrap_or_default();
            let name = app.get("name").and_then(Value::as_str).unwrap_or_default();
            if !slug.is_empty() {
                add_to_hub(&mut hub, slug, name, "Executor", false);
            }
        }
    }
    // Each remote MCP server connection is a source of its own, by its name ("Slack · acme"), so
    // two connections to one service show as two.
    let connections = super::super::servers::connections_of(&state.paths, workspace);
    for connection in &connections {
        if connection.ready() {
            add_to_hub(
                &mut hub,
                &connection.service,
                &connection.service_name,
                &connection.display_name(),
                false,
            )
            .connection_ids
            .push(connection.id.clone());
        }
    }
    let cli = super::super::cli::status(&state.paths, workspace);
    if cli.pointer("/gh/signedIn").and_then(Value::as_bool) == Some(true) {
        add_to_hub(&mut hub, "github", "GitHub", "gh", true);
    }
    if cli.pointer("/gws/signedIn").and_then(Value::as_bool) == Some(true) {
        add_to_hub(&mut hub, "googleworkspace", "Google Workspace", "gws", true);
    }
    // A custom server's service goes by its host ("mcp.example.com"), which `service_name`
    // can't spell from the key.
    for connection in connections.iter().filter(|connection| connection.custom()) {
        if let Some(entry) = hub.get_mut(&service_key(&connection.service)) {
            entry.name = connection.service_name.clone();
        }
    }
    hub
}

fn workspace_map(
    state: &AppState,
    workspace_id: &str,
    name: &str,
    columns: &[Column],
    executor: &Value,
) -> Value {
    let hub = hub_services(state, workspace_id, executor);
    let composio_signed_in = super::super::composio::signed_in(&state.paths, workspace_id);
    let mut services: BTreeMap<String, String> = hub
        .iter()
        .map(|(key, service)| (key.clone(), service.name.clone()))
        .collect();
    for column in columns {
        for (key, app) in &column.claude_ai {
            services
                .entry(key.clone())
                .or_insert_with(|| service_name(key, app));
        }
        for server in column.settings.iter().flat_map(|s| s.servers.iter()) {
            services
                .entry(server.service.clone())
                .or_insert_with(|| service_name(&server.service, &server.name));
        }
    }
    // The accounts signed in to this workspace's Slack (connectors/claude_slack/).
    let on_slack: BTreeSet<&str> = columns
        .iter()
        .filter(|column| {
            column.saved_login
                && super::super::claude_slack::signed_in(
                    &state.paths,
                    workspace_id,
                    &column.identity,
                )
        })
        .map(|column| column.id.as_str())
        .collect();
    if !on_slack.is_empty() {
        services
            .entry("slack".to_string())
            .or_insert_with(|| service_name("slack", "Slack"));
    }
    let mut rows = Vec::new();
    for (key, service_label) in &services {
        let hub_service = hub.get(key);
        let mut cells = Map::new();
        for column in columns {
            let mut ways = Vec::new();
            if hub_service.is_some_and(|hub| column.gets_hub() || hub.every_agent) {
                ways.push("hub");
            }
            if column.claude_ai.contains_key(key) {
                ways.push("claudeAi");
            }
            if column.own_services().contains(key) {
                ways.push("own");
            }
            if key == "slack" && on_slack.contains(column.id.as_str()) {
                ways.push("signedIn");
            }
            cells.insert(column.id.clone(), json!({ "ways": ways }));
        }
        // The Claude logins helper (connectors/claude_logins/): the saved logins without this
        // service on claude.ai, and the service's own MCP server Ghostex can add to a login.
        let claude_logins: Vec<&Column> =
            columns.iter().filter(|column| column.saved_login).collect();
        let claude_missing: Vec<&str> = claude_logins
            .iter()
            .filter(|column| !column.claude_ai.contains_key(key))
            .map(|column| column.id.as_str())
            .collect();
        let claude_has = claude_logins.len() - claude_missing.len();
        rows.push(json!({
            "service": key,
            "name": service_label,
            "sources": hub_service.map(|hub| hub.sources.iter().cloned().collect::<Vec<_>>()).unwrap_or_default(),
            "inHub": hub_service.is_some(),
            "composioApps": hub_service.map(|hub| hub.composio_apps.clone()).unwrap_or_default(),
            "connectionIds": hub_service.map(|hub| hub.connection_ids.clone()).unwrap_or_default(),
            "cells": cells,
            "claudeMissing": claude_missing,
            "claudeHas": claude_has,
            "ownServer": super::super::servers::own_server_service(key),
        }));
    }
    // The hub's rows first, then the rest, each by name.
    rows.sort_by_key(|row| {
        (
            row["inHub"] != true,
            row["name"].as_str().unwrap_or_default().to_lowercase(),
        )
    });
    let mut found = Vec::new();
    for column in columns {
        let Some(settings) = &column.settings else {
            continue;
        };
        for server in &settings.servers {
            let in_hub = hub.contains_key(&server.service);
            let can_move = !in_hub && hub_can_hold(&server.service);
            found.push(json!({
                "agentId": column.id,
                "agent": column.agent,
                "agentLabel": column.label,
                "server": server.name,
                "service": server.service,
                "serviceName": services.get(&server.service).cloned().unwrap_or_else(|| server.name.clone()),
                "transport": server.transport,
                "address": server.address,
                "path": settings.path.to_string_lossy(),
                "secretsInline": server.secrets_inline,
                "inHub": in_hub,
                // Share with all agents (`moveToHub`): connect the service on the hub (its own server where it has one
                // the hub can sign in to, else Composio). The agent keeps its own copy (Q2122);
                // `removeHint` is the command that would remove it (Ghostex never edits an
                // agent's files).
                "moveToHub": can_move.then(|| match super::super::servers::own_server_service(&server.service) {
                    Some(service) => json!({ "source": "server", "server": service, "needsSignIn": false }),
                    None => json!({
                        "source": "composio",
                        "app": composio_app(&server.service),
                        "needsSignIn": !composio_signed_in,
                    }),
                }),
                "removeHint": remove_hint(settings, &server.name, column.config_dir.as_deref()),
            }));
        }
    }
    let agents: Vec<Value> = columns
        .iter()
        .map(|column| {
            json!({
                "id": column.id,
                "agent": column.agent,
                "label": column.label,
                "detail": column.detail,
                "getsHub": column.gets_hub(),
                "savedLogin": column.saved_login,
                "hubIn": hub_reach(column.agent),
                "settingsPath": column.settings.as_ref().map(|s| s.path.to_string_lossy().into_owned()),
            })
        })
        .collect();
    json!({
        "workspaceId": workspace_id,
        "name": name,
        "agents": agents,
        "rows": rows,
        "found": found,
        "composioSignedIn": composio_signed_in,
    })
}

/// The Composio toolkit for a service key.
fn composio_app(service: &str) -> String {
    match service {
        "atlassian" => "jira".to_string(),
        other => other.to_string(),
    }
}

/// `/api/readConnectorsMap`: every workspace's map (or the one `workspaceId` names), in the
/// sidebar's order. Blocking: it reads the agents' settings files.
pub(crate) fn read_connectors_map(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let only = match params.get("workspaceId").and_then(Value::as_str) {
        Some(_) => Some(super::super::api::workspace_param(state, params)?),
        None => None,
    };
    let home = state.paths.home_dir.clone();
    // Don't allow (Settings > Permissions): no agent's login files are read, so no Claude column.
    let sign_ins_allowed = crate::agent_data_access::sign_ins_allowed();
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(|error| {
        DomainStateError::corrupt_state(format!("SQLite gxserver state error: {error}"))
    })?;
    let registry = crate::accounts::store::read(&db)?;
    let sidebar_workspaces = crate::workspaces::read_sidebar_workspaces(&db)?;
    let others = other_agents(&home);
    let executor = super::super::executor::status(&state.paths);
    let workspaces = super::super::workspace::connector_workspaces(&state.paths)?
        .into_iter()
        .filter(|workspace| only.as_deref().is_none_or(|only| only == workspace.id))
        .map(|workspace| {
            let pinned = if crate::workspaces::workspaces_feature_enabled() {
                crate::workspaces::workspace_claude_account_ids(&sidebar_workspaces, &workspace.id)
            } else {
                Vec::new()
            };
            let mut columns = if sign_ins_allowed {
                claude_columns(&home, &registry, &pinned)
            } else {
                Vec::new()
            };
            columns.extend(others.iter().map(|settings| Column {
                id: settings.agent.to_string(),
                agent: settings.agent,
                label: agent_label(settings.agent).to_string(),
                detail: String::new(),
                claude_ai: BTreeMap::new(),
                settings: Some(settings.clone()),
                config_dir: None,
                saved_login: false,
                identity: String::new(),
            }));
            workspace_map(state, &workspace.id, &workspace.name, &columns, &executor)
        })
        .collect::<Vec<_>>();
    let claude_homes: Vec<PathBuf> = if sign_ins_allowed {
        claude_columns(&home, &registry, &[])
            .into_iter()
            .filter_map(|column| column.settings)
            .map(|settings| settings.path)
            .collect()
    } else {
        Vec::new()
    };
    let folders: Vec<PathBuf> = crate::server::visible_project_paths(&db)
        .unwrap_or_default()
        .into_iter()
        .map(|(path, _)| PathBuf::from(path))
        .collect();
    Ok(json!({
        // What "Start connectors only when used" is about; empty while it is off. A
        // client can say itself whether it wants them (`programs`).
        "programs": super::super::connectors_a_program_provides(
            &state.paths,
            params.get("programs").and_then(Value::as_bool),
            claude_homes,
            ghostex_paths::agent_homes::codex_home(&home, true),
            folders,
        ),
        "workspacesEnabled": crate::workspaces::workspaces_feature_enabled(),
        "signInsReadable": sign_ins_allowed,
        "workspaces": workspaces,
    }))
}
