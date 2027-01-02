//! The connected apps a chat gets while its Space (Ghostex Flow, `flow_lanes/`) leaves some out:
//! they are not in its tool list, and a call that reaches for one is refused whether the agent saw
//! it listed or not. A Space only takes away from what the chat's workspace has: whose connection
//! an app is, the rules and the cards stay the workspace's.
//! SEE-ALSO: agent/api.rs and agent/calls.rs (an agent's tools and calls), cli/launch.rs (gh and
//! gws), `apps.rs` in gx-core's `flow_lanes/` (the ids).

use std::collections::BTreeSet;
use std::sync::Arc;

use ghostex_gx_core::flow_lanes::{flow_app_id, FlowHolds};
use serde_json::{json, Map, Value};

use super::agent::AgentSession;
use super::composio::MULTI_WORD_TOOLKITS;
use super::main_computer::source::executor;
use super::map::service_key;
use super::servers::{self, Connection};
use crate::domain::{DomainRepository, DomainStateError};
use crate::flow_lanes::{space_of_session, ChatSpace};
use crate::paths::GxserverPaths;
use crate::security::Principal;
use crate::server::AppState;

/// Composio's tool that finds the others.
const SEARCH_TOOLS: &str = "COMPOSIO_SEARCH_TOOLS";
/// Executor's own app, whose skills say how to use the others.
const EXECUTOR_ITSELF: &str = "executor";

/// What a Space that leaves apps out gives its chats.
pub(crate) struct SpaceApps {
    space: String,
    holds: FlowHolds,
}

impl SpaceApps {
    /// `None` when the chat gets every app of its workspace.
    pub(crate) fn of(chat: Option<ChatSpace>) -> Option<Self> {
        let ChatSpace { space, holds } = chat?;
        (holds.connectors.is_some() || !holds.elsewhere.is_empty()).then_some(Self {
            space: space.name,
            holds,
        })
    }

    fn of_chat(
        paths: &GxserverPaths,
        project_id: &str,
        session_id: &str,
    ) -> Result<Option<Self>, DomainStateError> {
        if !crate::flow_lanes::flow_on(paths) {
            return Ok(None);
        }
        let db = crate::storage::open_gxserver_database(paths).map_err(|error| {
            DomainStateError::corrupt_state(format!("SQLite gxserver state error: {error}"))
        })?;
        let session = DomainRepository::new(&db, "").get_session(project_id, session_id)?;
        Ok(session.and_then(|session| Self::of(space_of_session(&db, &session))))
    }

    fn has(&self, service: &str) -> bool {
        self.holds.has_connector(&service_key(service))
    }

    fn has_connection(&self, connection: &Connection) -> bool {
        let id = flow_app_id(&service_key(&connection.service), &connection.label);
        self.holds.has_connector(&id)
    }

    /// Whether any of `apps` is on. A list this computer doesn't have (`None`: another computer
    /// holds the sign-in) counts as on while any app of that kind is.
    fn has_any(&self, apps: Option<Vec<String>>) -> bool {
        match (apps, &self.holds.connectors) {
            (Some(apps), _) => apps.iter().any(|app| self.has(app)),
            (None, Some(held)) => held.iter().any(|app| !app.id.contains('/')),
            (None, None) => true,
        }
    }

    fn connections(&self, paths: &GxserverPaths, workspace: &str) -> Vec<Connection> {
        let all = servers::connections_of(paths, workspace);
        all.into_iter()
            .filter(|connection| connection.ready() && self.has_connection(connection))
            .collect()
    }

    /// What the agent reads next to the tools that find apps.
    fn note(&self) -> String {
        let names = |names: Vec<&str>| names.join(", ");
        match &self.holds.connectors {
            Some(held) if held.is_empty() => "This chat uses no connected apps.".to_string(),
            Some(held) => format!(
                "This chat uses only these connected apps: {}. Ghostex refuses the others.",
                names(held.iter().map(|app| app.name.as_str()).collect())
            ),
            None => format!(
                "This chat doesn't use these connected apps, and Ghostex refuses them: {}.",
                names(self.holds.elsewhere.iter().map(String::as_str).collect())
            ),
        }
    }

    fn refused(&self, app: &str) -> String {
        format!(
            "Chats in {} don't use {app}. The user picks their apps in Ghostex Flow: right-click the Space, then Edit Space > Connectors (Home: Accounts and connectors).",
            self.space
        )
    }

    /// `tools` without the ones no app of this chat needs.
    fn narrow(&self, state: &AppState, workspace: &str, tools: Vec<Value>) -> Vec<Value> {
        let paths = &state.paths;
        let elsewhere = super::main_computer::other_main(state).is_some();
        let composio = self
            .has_any((!elsewhere).then(|| super::api::composio_connected_apps(paths, workspace)));
        let executor = self.has_any((!elsewhere).then(|| executor_connected_apps(paths)));
        let connections = self.connections(paths, workspace);
        let every: Vec<String> = servers::connections_of(paths, workspace)
            .iter()
            .filter(|connection| connection.ready())
            .map(Connection::display_name)
            .collect();
        let used: Vec<String> = connections.iter().map(Connection::display_name).collect();
        let finds = format!("{}search", executor::TOOL_PREFIX);
        tools
            .into_iter()
            .filter_map(|mut tool| {
                let name = tool["name"].as_str().unwrap_or_default().to_string();
                let says = tool["description"].as_str().unwrap_or_default().to_string();
                if name == servers::SEARCH_TOOL || name == servers::CALL_TOOL {
                    tool["description"] = json!(says.replace(&every.join(", "), &used.join(", ")));
                    return (!used.is_empty()).then_some(tool);
                }
                if name.starts_with(executor::TOOL_PREFIX) {
                    if name == finds {
                        tool["description"] = json!(format!("{says} {}", self.note()));
                    }
                    return executor.then_some(tool);
                }
                if name == SEARCH_TOOLS {
                    // Composio lists the apps the user connected in here.
                    let kept = says
                        .lines()
                        .filter(|line| !line.contains("connected the apps:"));
                    let kept = kept.collect::<Vec<_>>().join("\n");
                    tool["description"] = json!(format!("{kept}\n\n{}", self.note()));
                }
                composio.then_some(tool)
            })
            .collect()
    }

    /// Why a call can't run in this chat; `None` when every app it names is one the chat uses. A
    /// call that names none Ghostex can read is refused too.
    fn refusal(
        &self,
        paths: &GxserverPaths,
        workspace: &str,
        tool: &str,
        arguments: &Value,
    ) -> Option<String> {
        if tool == servers::SEARCH_TOOL || tool == SEARCH_TOOLS {
            return None;
        }
        if tool == servers::CALL_TOOL {
            let named = arguments["connection"].as_str().unwrap_or_default();
            return servers::find_connection(paths, workspace, named)
                .filter(|connection| !self.has_connection(connection))
                .map(|connection| self.refused(&connection.display_name()));
        }
        let apps = match tool.strip_prefix(executor::TOOL_PREFIX) {
            Some(name) => executor_apps(name, arguments),
            None => composio_apps(arguments, &self.known(paths, workspace)).ok_or_else(|| {
                "Ghostex can't tell which app this call uses, and this chat doesn't use all of them."
                    .to_string()
            }),
        };
        match apps {
            Ok(apps) => apps
                .iter()
                .find(|app| !self.has(app))
                .map(|app| self.refused(&super::composio::pretty_name(app))),
            Err(message) => Some(message),
        }
    }

    /// The services Composio's tool names may start with, to tell `GOOGLE_MAPS_…` from `GOOGLE_…`.
    fn known(&self, paths: &GxserverPaths, workspace: &str) -> BTreeSet<String> {
        let connected = super::api::composio_connected_apps(paths, workspace);
        let held = self.holds.connectors.iter().flatten().map(|app| &app.id);
        MULTI_WORD_TOOLKITS
            .iter()
            .map(|toolkit| service_key(toolkit))
            .chain(connected.iter().map(|app| service_key(app)))
            .chain(held.chain(&self.holds.elsewhere).cloned())
            .collect()
    }

    /// `mcp_search_tools`, over the connections this chat uses.
    fn search(
        &self,
        paths: &GxserverPaths,
        workspace: &str,
        arguments: &Value,
    ) -> Result<String, String> {
        let only = arguments["connection"].as_str().unwrap_or_default().trim();
        let mut found = Map::new();
        for connection in self.connections(paths, workspace) {
            if !only.is_empty() && !connection.named(only) {
                continue;
            }
            let mut arguments = arguments.clone();
            arguments["connection"] = json!(connection.id);
            let answer = servers::search(paths, workspace, &arguments)?;
            let answer: Map<String, Value> = serde_json::from_str(&answer).unwrap_or_default();
            for (key, value) in answer {
                match (found.get_mut(&key), value) {
                    (Some(Value::Array(all)), Value::Array(more)) => all.extend(more),
                    (Some(_), _) => {}
                    (None, value) => {
                        found.insert(key, value);
                    }
                }
            }
        }
        if found.is_empty() {
            return Err(self.note());
        }
        Ok(serde_json::to_string_pretty(&found).unwrap_or_default())
    }

    /// The answer of a tool that finds apps, without the ones this chat doesn't use where they can
    /// be told apart, and saying which it does.
    fn found(&self, known: &BTreeSet<String>, mut answer: Value) -> Value {
        if let Some(fields) = answer["structuredContent"].as_object_mut() {
            self.prune_fields(known, fields);
        }
        for block in answer["content"].as_array_mut().into_iter().flatten() {
            let Some(text) = block["text"].as_str() else {
                continue;
            };
            let text = match serde_json::from_str::<Value>(text) {
                Ok(mut found) if found.is_object() || found.is_array() => {
                    self.prune(known, &mut found);
                    serde_json::to_string_pretty(&found).unwrap_or_default()
                }
                _ => text.to_string(),
            };
            block["text"] = json!(format!("{}\n\n{text}", self.note()));
        }
        answer
    }

    fn prune(&self, known: &BTreeSet<String>, value: &mut Value) {
        match value {
            Value::Array(items) => {
                items.retain(|item| !self.is_outside(known, item));
                items.iter_mut().for_each(|item| self.prune(known, item));
            }
            Value::Object(fields) => self.prune_fields(known, fields),
            _ => {}
        }
    }

    fn prune_fields(&self, known: &BTreeSet<String>, fields: &mut Map<String, Value>) {
        fields.retain(|name, field| {
            !self.is_outside(known, field) && !self.is_outside(known, &json!(name))
        });
        fields
            .values_mut()
            .for_each(|field| self.prune(known, field));
    }

    /// Whether `found` is a tool or an app this chat doesn't use: Composio's `GMAIL_FETCH_EMAILS`
    /// or `{"toolkit": "gmail"}`, Executor's `tools.gmail.list` or `{"path": …}`.
    fn is_outside(&self, known: &BTreeSet<String>, found: &Value) -> bool {
        match found {
            Value::String(text) if text.starts_with("tools.") || text.starts_with("tools[") => {
                executor_app(text).is_ok_and(|app| !self.has(&app))
            }
            Value::String(text) => {
                is_tool_slug(text)
                    && !text.starts_with("COMPOSIO_")
                    && !self.has(&toolkit_of(text, known))
            }
            Value::Object(fields) => {
                let text = |key: &str| fields.get(key).and_then(Value::as_str);
                let tool = ["tool_slug", "path", "slug"].into_iter().filter_map(text);
                let app = ["toolkit", "toolkit_slug", "slug"]
                    .into_iter()
                    .filter_map(text);
                tool.into_iter()
                    .any(|tool| self.is_outside(known, &json!(tool)))
                    || app
                        .filter(|app| !is_tool_slug(app) && *app != EXECUTOR_ITSELF)
                        .any(|app| !self.has(app))
            }
            _ => false,
        }
    }
}

fn executor_connected_apps(paths: &GxserverPaths) -> Vec<String> {
    let status = super::executor::status(paths);
    let apps = status["apps"].as_array().into_iter().flatten();
    apps.filter_map(|app| Some(app["slug"].as_str()?.to_string()))
        .collect()
}

/// `GMAIL_FETCH_EMAILS`.
fn is_tool_slug(text: &str) -> bool {
    let letter = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    text.contains('_') && text.chars().all(letter)
}

/// The service a Composio tool is of: the longest known one its name starts with, else its first
/// word.
fn toolkit_of(slug: &str, known: &BTreeSet<String>) -> String {
    let words: Vec<&str> = slug.trim().split('_').collect();
    (1..words.len())
        .rev()
        .map(|count| service_key(&words[..count].join("_")))
        .find(|service| known.contains(service))
        .unwrap_or_else(|| service_key(words.first().copied().unwrap_or_default()))
}

/// The services a Composio call names, by its tools and its apps; `None` when it names none or one
/// can't be read.
fn composio_apps(arguments: &Value, known: &BTreeSet<String>) -> Option<Vec<String>> {
    let mut apps = Vec::new();
    let list = |key: &str| arguments[key].as_array().into_iter().flatten();
    for tool in list("tools") {
        apps.push(toolkit_of(tool["tool_slug"].as_str()?, known));
    }
    for slug in list("tool_slugs") {
        apps.push(toolkit_of(slug.as_str()?, known));
    }
    for toolkit in list("toolkits") {
        let name = toolkit.as_str().or_else(|| toolkit["name"].as_str());
        apps.push(service_key(name?));
    }
    if let Some(toolkit) = arguments["toolkit_slug"].as_str() {
        apps.push(service_key(toolkit));
    }
    (!apps.is_empty()).then_some(apps)
}

fn executor_app(path: &str) -> Result<String, String> {
    let call = json!({ "calls": { "path": path, "input": {} } });
    let planned = super::executor::agent::plan_calls(&call)?;
    let app = planned.first().map(|call| app_of_key(&call.facts.key));
    Ok(app.unwrap_or_default())
}

/// The app in a rule's `executor:<app>.<tool>`.
fn app_of_key(key: &str) -> String {
    let path = key.strip_prefix("executor:").unwrap_or(key);
    path.split('.').next().unwrap_or_default().to_string()
}

/// The apps an Executor call names; an answer when Ghostex can't read them, as the call itself gets.
fn executor_apps(tool: &str, arguments: &Value) -> Result<Vec<String>, String> {
    let named = |key: &str| -> Vec<String> {
        let name = arguments[key].as_str().unwrap_or_default();
        let app = name.split('.').next().unwrap_or_default().trim();
        match app {
            "" | EXECUTOR_ITSELF => Vec::new(),
            app => vec![app.to_string()],
        }
    };
    match tool {
        "call" => {
            let planned = executor::plan_calls(arguments)?;
            Ok(planned
                .iter()
                .map(|call| app_of_key(&call.facts.key))
                .collect())
        }
        "execute" => {
            let program = executor::plan_program(arguments)?;
            let named = program.tools.iter().map(|tool| app_of_key(&tool.key));
            Ok(named.chain(program.whole_apps).collect())
        }
        "describe" => arguments["paths"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|path| executor_app(path.as_str().unwrap_or_default()))
            .collect(),
        "search" => Ok(named("namespace")),
        "skills" => Ok(named("app")),
        _ => Ok(Vec::new()),
    }
}

/// `tools` as the chat gets them (`/api/listConnectorAgentTools`). Blocking.
pub(super) fn listed(
    state: &AppState,
    session: &AgentSession,
    tools: Vec<Value>,
) -> Result<Vec<Value>, DomainStateError> {
    let apps = SpaceApps::of_chat(&state.paths, &session.project_id, &session.session_id)?;
    Ok(match apps {
        Some(apps) => apps.narrow(state, &session.workspace, tools),
        None => tools,
    })
}

/// What an agent's call may do in its chat.
pub(super) enum Reach {
    Every,
    /// The answer is this instead: a refusal, or the search over the connections the chat uses.
    Answer(String, bool),
    /// Run it, then keep only the chat's apps of what it found.
    Found(Arc<SpaceApps>, BTreeSet<String>),
}

/// Looks at an agent's call before it runs. Blocking.
pub(super) fn reach(
    state: &AppState,
    session: &AgentSession,
    tool: &str,
    arguments: &Value,
) -> Reach {
    let (paths, workspace) = (&state.paths, session.workspace.as_str());
    let apps = match SpaceApps::of_chat(paths, &session.project_id, &session.session_id) {
        Ok(Some(apps)) => apps,
        Ok(None) => return Reach::Every,
        Err(error) => return Reach::Answer(error.message, true),
    };
    if let Some(refusal) = apps.refusal(paths, workspace, tool, arguments) {
        return Reach::Answer(refusal, true);
    }
    if tool == servers::SEARCH_TOOL {
        return match apps.search(paths, workspace, arguments) {
            Ok(found) => Reach::Answer(found, false),
            Err(message) => Reach::Answer(message, true),
        };
    }
    let finds = matches!(
        tool.strip_prefix(executor::TOOL_PREFIX),
        Some("search" | "skills")
    );
    if finds || tool == SEARCH_TOOLS {
        let known = apps.known(paths, workspace);
        return Reach::Found(Arc::new(apps), known);
    }
    Reach::Every
}

impl Reach {
    /// What the agent gets of a call that ran.
    pub(super) fn of(self, answer: Value) -> Value {
        match self {
            Self::Found(apps, known) => apps.found(&known, answer),
            _ => answer,
        }
    }
}

/// Why an agent's own `ghostex connectors call` is refused in its chat. Blocking.
pub(crate) fn refused_in_space(
    paths: &GxserverPaths,
    caller: &Principal,
    path: &str,
    params: &Map<String, Value>,
) -> Option<DomainStateError> {
    let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return None;
    };
    if path != "/api/callComposioTool" {
        return None;
    }
    let apps = match SpaceApps::of_chat(paths, project_id, session_id) {
        Ok(apps) => apps?,
        Err(error) => return Some(error),
    };
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let nothing = json!({});
    let arguments = params.get("arguments").unwrap_or(&nothing);
    apps.refusal(paths, text("workspaceId"), text("tool").trim(), arguments)
        .map(|message| DomainStateError {
            code: "forbidden",
            message,
        })
}

/// The app a variable of `cli/tools.rs` signs in to.
fn cli_app(variable: &str) -> &'static str {
    match variable {
        "GH_CONFIG_DIR" => "github",
        super::CLAUDE_SLACK_ENV => "slack",
        _ => "googleworkspace",
    }
}

/// Leaves out the sign-ins (`cli/tools.rs`) of the command line tools a chat of `chat` doesn't use.
pub(super) fn keep_cli_env(chat: Option<ChatSpace>, env: &mut Vec<(String, String)>) {
    if let Some(apps) = SpaceApps::of(chat) {
        env.retain(|(name, _)| apps.has(cli_app(name)));
    }
}

/// Leaves out the apps the chat doesn't use where its details list them (`session_details/`).
pub(crate) fn keep_listed_apps(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    rows: &mut Vec<Value>,
) {
    if let Ok(Some(apps)) = SpaceApps::of_chat(paths, project_id, session_id) {
        rows.retain(|row| {
            apps.has(match row["slug"].as_str().unwrap_or_default() {
                "gh" => "github",
                "gws" => "googleworkspace",
                slug => slug,
            })
        });
    }
}
