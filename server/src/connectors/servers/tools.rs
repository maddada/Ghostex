//! A workspace's remote MCP servers as agents see them: two fixed hub tools, one that searches
//! every connected server's tools and one that calls one, so connecting a server never changes
//! the tool list an agent loaded (Codex reads it once).
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Connectors Hub, Q1096 A): "Keep the hub's tool list small and fixed (search, then call), so new apps show up without a reload, even in Codex." So a server's own tools are never listed one by one: `mcp_search_tools` finds them (with their input schemas) and `mcp_call_tool` runs one.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::paths::GxserverPaths;

use super::super::agent::{asks_on_its_own, AppRef, ToolFacts};
use super::super::composio::http::clip;
use super::connections::{self, Connection};
use super::signin::{self, RpcFailure};

pub(crate) const SEARCH_TOOL: &str = "mcp_search_tools";
pub(crate) const CALL_TOOL: &str = "mcp_call_tool";

const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const CALL_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long a failed `tools/list` waits before a read tries again on its own.
const LIST_RETRY_AFTER: Duration = Duration::from_secs(60);
const OUTPUT_LIMIT: usize = 30_000;
const SEARCH_LIMIT: usize = 20;

/// Lists connection `id`'s tools again (every page).
pub(super) fn refresh(paths: &GxserverPaths, workspace: &str, id: &str) -> Result<(), String> {
    connections::with_live(paths, id, |live| {
        live.list_attempted_at = Some(Instant::now())
    });
    let mut tools: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut failure = None;
    for _ in 0..20 {
        let params = match &cursor {
            Some(cursor) => json!({ "cursor": cursor }),
            None => json!({}),
        };
        match signin::rpc(paths, workspace, id, "tools/list", params, LIST_TIMEOUT) {
            Ok(result) => {
                if let Some(page) = result.get("tools").and_then(Value::as_array) {
                    tools.extend(page.iter().cloned());
                }
                cursor = result
                    .get("nextCursor")
                    .and_then(Value::as_str)
                    .filter(|cursor| !cursor.is_empty())
                    .map(str::to_string);
                if cursor.is_none() {
                    break;
                }
            }
            Err(error) => {
                failure = Some(error.message().to_string());
                break;
            }
        }
    }
    connections::with_live(paths, id, |live| match &failure {
        Some(error) => live.error = Some(error.clone()),
        None => {
            live.tools = tools;
            live.listed = true;
            live.error = None;
        }
    });
    connections::notify_changed(workspace);
    failure.map_or(Ok(()), Err)
}

/// Lists a connection's tools on a background thread (after a sign-in).
pub(super) fn refresh_soon(paths: &GxserverPaths, workspace: &str, id: &str) {
    let (paths, workspace, id) = (paths.clone(), workspace.to_string(), id.to_string());
    std::thread::spawn(move || {
        let _ = refresh(&paths, &workspace, &id);
    });
}

fn list_due(paths: &GxserverPaths, connection: &Connection) -> bool {
    connection.ready()
        && connections::with_live(paths, &connection.id, |live| {
            !live.listed
                && live
                    .list_attempted_at
                    .is_none_or(|at| at.elapsed() >= LIST_RETRY_AFTER)
        })
}

/// Connection's tools, listing them first when this process hasn't yet.
fn tools_of(paths: &GxserverPaths, workspace: &str, connection: &Connection) -> Vec<Value> {
    if list_due(paths, connection) {
        let _ = refresh(paths, workspace, &connection.id);
    }
    connections::with_live(paths, &connection.id, |live| live.tools.clone())
}

/// The workspace's usable connections.
fn usable(paths: &GxserverPaths, workspace: &str) -> Vec<Connection> {
    connections::list(paths, workspace)
        .into_iter()
        .filter(Connection::ready)
        .collect()
}

/// The two hub tools, while the workspace has a usable connection.
pub(crate) fn hub_tools(paths: &GxserverPaths, workspace: &str) -> Vec<Value> {
    let names: Vec<String> = connections::list(paths, workspace)
        .iter()
        .filter(|connection| connection.ready())
        .map(Connection::display_name)
        .collect();
    if names.is_empty() {
        return Vec::new();
    }
    vec![
        json!({
            "name": SEARCH_TOOL,
            "description": format!(
                "Search the tools of this workspace's connected MCP servers ({}). Returns matching tools with the connection to call them on and their input schema. Run it before {CALL_TOOL}.",
                names.join(", ")
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Words describing what you want to do, like \"create issue\". Empty lists every tool." },
                    "connection": { "type": "string", "description": "Only this connection (its name or id)." }
                }
            }
        }),
        json!({
            "name": CALL_TOOL,
            "description": format!(
                "Run one tool of a connected MCP server, found with {SEARCH_TOOL}. Tools that only read run at once; anything else follows this workspace's Connectors rules (Ghostex may ask the user first)."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "connection": { "type": "string", "description": "The connection's id or name, from mcp_search_tools." },
                    "tool": { "type": "string", "description": "The tool's name." },
                    "arguments": { "type": "object", "description": "The tool's arguments, matching its input schema." }
                },
                "required": ["connection", "tool"]
            }
        }),
    ]
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// `mcp_search_tools`: the tools matching `query` (every word of a tool's name, description or
/// connection counts), best first.
pub(crate) fn search(
    paths: &GxserverPaths,
    workspace: &str,
    arguments: &Value,
) -> Result<String, String> {
    let query = words(
        arguments
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let only = arguments
        .get("connection")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|only| !only.is_empty());
    let connections: Vec<Connection> = usable(paths, workspace)
        .into_iter()
        .filter(|connection| only.is_none_or(|only| connection.named(only)))
        .collect();
    if connections.is_empty() {
        return Err(match only {
            Some(only) => format!("No connected MCP server is named \"{only}\" in this workspace."),
            None => "This workspace has no connected MCP servers.".to_string(),
        });
    }
    let mut found: Vec<(usize, Value)> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for connection in &connections {
        let tools = tools_of(paths, workspace, connection);
        if tools.is_empty() {
            if let Some(error) =
                connections::with_live(paths, &connection.id, |live| live.error.clone())
            {
                failed.push(format!("{}: {error}", connection.display_name()));
            }
        }
        let name_words = words(&connection.display_name());
        for tool in tools {
            let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
            let description = tool
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let haystack: Vec<String> = words(name)
                .into_iter()
                .chain(words(description))
                .chain(name_words.iter().cloned())
                .collect();
            let score = query
                .iter()
                .filter(|word| haystack.iter().any(|hay| hay.starts_with(word.as_str())))
                .count();
            if !query.is_empty() && score == 0 {
                continue;
            }
            found.push((
                score,
                json!({
                    "connection": connection.id,
                    "connectionName": connection.display_name(),
                    "tool": name,
                    "description": clip(description, 600),
                    "readOnly": read_only(&tool),
                    "inputSchema": tool.get("inputSchema").cloned().unwrap_or_else(|| json!({ "type": "object" })),
                }),
            ));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let total = found.len();
    let tools: Vec<Value> = found
        .into_iter()
        .take(SEARCH_LIMIT)
        .map(|(_, tool)| tool)
        .collect();
    let mut answer = json!({ "tools": tools });
    if total > SEARCH_LIMIT {
        answer["more"] = json!(format!(
            "{} more matched; search with more words or name a connection.",
            total - SEARCH_LIMIT
        ));
    }
    if !failed.is_empty() {
        answer["unavailable"] = json!(failed);
    }
    Ok(serde_json::to_string_pretty(&answer).unwrap_or_default())
}

/// The server marks the tool as one that only reads (`annotations.readOnlyHint`).
pub(crate) fn read_only(tool: &Value) -> bool {
    tool.pointer("/annotations/readOnlyHint")
        .and_then(Value::as_bool)
        == Some(true)
}

/// What `mcp_call_tool` names: the connection, and the tool as its server lists it.
pub(crate) struct PlannedCall {
    pub(crate) connection: Connection,
    pub(crate) tool: String,
    pub(crate) read_only: bool,
    /// It deletes, shares, sends, posts or costs money (agent/whole_app.rs).
    asks_on_its_own: bool,
}

/// A connection as the workspace's rules name it.
fn app_ref(connection: &Connection) -> AppRef {
    AppRef {
        key: format!("mcp:{}", connection.id),
        name: connection.display_name(),
        prefix: format!("mcp:{}.", connection.id),
    }
}

/// The workspace's connections, for its rules in Settings.
pub(crate) fn apps(paths: &GxserverPaths, workspace: &str) -> Vec<AppRef> {
    connections::list(paths, workspace)
        .iter()
        .map(app_ref)
        .collect()
}

impl PlannedCall {
    /// What the workspace's rules need to know of the tool.
    pub(crate) fn facts(&self) -> ToolFacts {
        let app = app_ref(&self.connection);
        ToolFacts {
            key: format!("{}{}", app.prefix, self.tool),
            read_only: self.read_only,
            app: (!self.asks_on_its_own).then_some(app),
        }
    }
}

/// Finds the connection and tool a call names.
pub(crate) fn plan_call(
    paths: &GxserverPaths,
    workspace: &str,
    arguments: &Value,
) -> Result<PlannedCall, String> {
    let reference = arguments
        .get("connection")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let tool_name = arguments
        .get("tool")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if reference.is_empty() || tool_name.is_empty() {
        return Err(format!(
            "Name the connection and the tool: find them with {SEARCH_TOOL} first."
        ));
    }
    let connection = connections::find(paths, workspace, reference).ok_or_else(|| {
        format!("No MCP server connection is named \"{reference}\" in this workspace.")
    })?;
    let tools = tools_of(paths, workspace, &connection);
    let tool = tools
        .iter()
        .find(|tool| tool.get("name").and_then(Value::as_str) == Some(tool_name))
        .ok_or_else(|| {
            format!(
                "{} has no tool named \"{tool_name}\". Find it with {SEARCH_TOOL}.",
                connection.display_name()
            )
        })?;
    Ok(PlannedCall {
        read_only: read_only(tool),
        asks_on_its_own: asks_on_its_own(
            tool_name,
            tool.get("description")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            tool.pointer("/annotations/destructiveHint")
                .and_then(Value::as_bool)
                == Some(true),
        ),
        tool: tool_name.to_string(),
        connection,
    })
}

fn result_text(result: &Value) -> (String, bool) {
    let text = result
        .get("content")
        .and_then(Value::as_array)
        .map(|content| {
            content
                .iter()
                .map(|part| match part.get("type").and_then(Value::as_str) {
                    Some("text") => part
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    Some(kind) => format!("[{kind}]"),
                    None => String::new(),
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    let text = if text.is_empty() {
        result
            .get("structuredContent")
            .map(|value| serde_json::to_string_pretty(value).unwrap_or_default())
            .unwrap_or_else(|| "(no output)".to_string())
    } else {
        text
    };
    let is_error = result.get("isError").and_then(Value::as_bool) == Some(true);
    (clip(&text, OUTPUT_LIMIT), is_error)
}

/// Why a call has no answer.
pub(crate) struct CallFailure {
    pub(crate) text: String,
    /// It surely never went out. Any other failure may have come after the tool ran.
    pub(crate) did_not_run: bool,
}

impl From<RpcFailure> for CallFailure {
    fn from(failure: RpcFailure) -> Self {
        Self {
            text: failure.message().to_string(),
            did_not_run: matches!(failure, RpcFailure::NotRun(_)),
        }
    }
}

/// Runs a planned call (5 minute limit). Retried once only when the request never reached the
/// server, so a write is never sent twice.
pub(crate) fn call(
    paths: &GxserverPaths,
    workspace: &str,
    planned: &PlannedCall,
    arguments: &Value,
) -> Result<(String, bool), CallFailure> {
    let id = &planned.connection.id;
    let run = || {
        signin::rpc(
            paths,
            workspace,
            id,
            "tools/call",
            json!({ "name": planned.tool, "arguments": arguments }),
            CALL_TIMEOUT,
        )
        .map(|result| result_text(&result))
    };
    match run() {
        Ok(answer) => Ok(answer),
        Err(RpcFailure::Unreached(_)) => run().map_err(CallFailure::from),
        Err(failure) => Err(failure.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The agent repeats a call it is told did not run, and a write would then happen twice.
    #[test]
    fn only_a_call_that_never_went_out_is_said_not_to_have_run() {
        let failure = |failure: RpcFailure| {
            let failure = CallFailure::from(failure);
            (failure.text, failure.did_not_run)
        };
        let text = "Shop's connection broke.".to_string();
        assert_eq!(
            failure(RpcFailure::NotRun(text.clone())),
            (text.clone(), true)
        );
        assert_eq!(
            failure(RpcFailure::Failed(text.clone())),
            (text.clone(), false)
        );
        assert_eq!(failure(RpcFailure::Unreached(text.clone())), (text, false));
    }
}
