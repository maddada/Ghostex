//! What this computer sends to the main computer for connectors when that is another one: its
//! agents' tool lists and the provider work of their calls (the card and the rules stay here, in
//! connectors/agent/calls.rs), Settings' Composio rows and actions, and the browser's return from
//! a Composio sign-in started here.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::server::AppState;

use super::super::composio;
use super::super::executor::agent as executor;
use super::super::gate::connectors_enabled;
use super::super::list_retry::RETRIES;
use super::super::workspace::connector_workspaces;
use super::link::{self, Failed};
use super::peer::SETTINGS_PATHS;
use super::pick::{self, Route};

/// A Settings action, or the browser's return from a sign-in.
const QUICK: Duration = Duration::from_secs(60);
/// An agent's tool list: the helper gives up on its own after a little longer.
const LIST: Duration = Duration::from_secs(20);
/// This computer's services for a tool list, within `LIST`. A first start of Executor takes about 12.
const SERVICES_WITHIN: Duration = Duration::from_secs(15);
/// Executor in [`RETRIES`].
const EXECUTOR_SOURCE: &str = "executor";
/// Settings' read: the page waits 15 seconds for its whole answer.
const READ: Duration = Duration::from_secs(8);
/// A tool call: Executor ends a program after 5 minutes, and Composio's slowest tools take a few.
const LONG: Duration = Duration::from_secs(7 * 60);

/// The tools a workspace's agents get from this computer's own connectors. Blocking.
///
/// CDXC:Connectors 2026-12-30 WHY:
/// One answer carries every connector's tools, so a silent service must not hold back the others'. Codex gives a server 30 seconds to start and list its tools and by default takes no later ones (codex-cli 0.180.0), and another computer waits [`LIST`]: both services are asked at once and share one limit. The retries announce what comes later.
pub(crate) fn local_workspace_tools(paths: &GxserverPaths, workspace: &str) -> Vec<Value> {
    let asked = Instant::now();
    let composio_source = format!("composio {workspace}");
    let composio_within = RETRIES.patience(&composio_source, SERVICES_WITHIN);
    let executor_within = RETRIES.patience(EXECUTOR_SOURCE, SERVICES_WITHIN);
    let from_composio = {
        let (paths, workspace) = (paths.clone(), workspace.to_string());
        // A late list announces itself.
        in_background(move || composio::mcp_tools(&paths, &workspace), |_| ())
    };
    let from_executor = in_background(
        || match executor::enabled() {
            true => executor::agent_tools(),
            false => Ok(Vec::new()),
        },
        |late| {
            if late.is_ok() {
                RETRIES.answered_late(EXECUTOR_SOURCE);
            }
        },
    );
    let left = |within: Duration| within.saturating_sub(asked.elapsed());
    let mut tools = from_composio
        .recv_timeout(left(composio_within))
        .unwrap_or_default();
    if composio::list_missing(paths, workspace) {
        let (paths, workspace) = (paths.clone(), workspace.to_string());
        RETRIES.ask_again(&composio_source, move || {
            !connectors_enabled(&paths) || composio::retry_list(&paths, &workspace)
        });
    }
    match from_executor.recv_timeout(left(executor_within)) {
        Ok(Ok(executor_tools)) => tools.extend(executor_tools),
        _ => {
            let paths = paths.clone();
            RETRIES.ask_again(EXECUTOR_SOURCE, move || {
                !connectors_enabled(&paths) || executor::retry_list()
            });
        }
    }
    tools
}

/// Runs `read` on a thread of its own, and `late` when nobody waited for its answer any more.
/// Without a thread the receiver ends at once.
fn in_background<T: Send + 'static>(
    read: impl FnOnce() -> T + Send + 'static,
    late: impl FnOnce(T) + Send + 'static,
) -> Receiver<T> {
    let (done, finished) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("connector-tools".into())
        .spawn(move || {
            if let Err(mpsc::SendError(answer)) = done.send(read()) {
                late(answer);
            }
        });
    finished
}

/// `{id, name}`: how the main computer finds the workspace (peer.rs).
fn workspace_ref(paths: &GxserverPaths, workspace: &str) -> Value {
    let name = connector_workspaces(paths)
        .ok()
        .and_then(|all| all.into_iter().find(|one| one.id == workspace))
        .map(|one| one.name)
        .unwrap_or_default();
    json!({ "id": workspace, "name": name })
}

static LAST_TOOLS: Mutex<Option<HashMap<String, Vec<Value>>>> = Mutex::new(None);

fn last_tools_path(paths: &GxserverPaths, workspace: &str) -> PathBuf {
    paths
        .root_dir
        .join("connectors")
        .join("main-computer-tools")
        .join(format!(
            "{}.json",
            super::super::store::file_stem(workspace)
        ))
}

/// The main computer's last tool list for `workspace`, so an agent here still sees its tools
/// while the main computer is away and its calls say why they pause.
fn last_tools(paths: &GxserverPaths, workspace: &str) -> Vec<Value> {
    if let Some(tools) = LAST_TOOLS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(workspace))
    {
        return tools.clone();
    }
    fs::read_to_string(last_tools_path(paths, workspace))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn keep_tools(paths: &GxserverPaths, workspace: &str, tools: &[Value]) {
    let mut last = LAST_TOOLS.lock().unwrap_or_else(PoisonError::into_inner);
    let all = last.get_or_insert_with(HashMap::new);
    if all.get(workspace).is_some_and(|known| known == tools) {
        return;
    }
    all.insert(workspace.to_string(), tools.to_vec());
    let path = last_tools_path(paths, workspace);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(tools) {
        let _ = fs::write(path, bytes);
    }
}

/// The tools a workspace's agents get: this computer's own, or the main computer's. Blocking.
pub(crate) fn workspace_tools(state: &AppState, workspace: &str) -> Vec<Value> {
    match pick::route(state) {
        Route::Here => local_workspace_tools(&state.paths, workspace),
        Route::Paused(..) => last_tools(&state.paths, workspace),
        Route::There(computer, _) => {
            let asked = link::call(
                &computer,
                "tools",
                json!({ "workspace": workspace_ref(&state.paths, workspace) }),
                LIST,
            );
            match asked {
                Ok(answer) => {
                    let tools: Vec<Value> = answer
                        .get("tools")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    keep_tools(&state.paths, workspace, &tools);
                    tools
                }
                Err(Failed::Older) => local_workspace_tools(&state.paths, workspace),
                Err(_) => last_tools(&state.paths, workspace),
            }
        }
    }
}

/// Where a call that only has the paths goes: `None` for this computer's own connectors.
fn remote() -> Result<Option<(crate::connected_computers::ConnectedComputer, String)>, String> {
    let Some(state) = pick::app_state() else {
        return Ok(None);
    };
    match pick::route(&state) {
        Route::Here => Ok(None),
        Route::Paused(message, _) => Err(message),
        Route::There(computer, main) => Ok(Some((computer, main.name))),
    }
}

/// `op` on the main computer; `Ok(None)` when it runs an older Ghostex (use this computer's own
/// connectors), its `error` answer as the call's error.
fn ask_main(
    computer: &crate::connected_computers::ConnectedComputer,
    name: &str,
    op: &str,
    params: Value,
    timeout: Duration,
) -> Result<Option<Value>, String> {
    match link::call(computer, op, params, timeout) {
        Ok(answer) => match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_string()),
            None => Ok(Some(answer)),
        },
        Err(Failed::Older) => Ok(None),
        Err(failed) => Err(failed.message(name)),
    }
}

/// What connectors/agent/calls.rs reaches its providers through: the same functions as
/// `connectors::composio` and `connectors::executor::agent`, sent to the main computer for
/// connectors when that is another one.
pub(crate) mod source {
    pub(crate) mod composio {
        use serde_json::{json, Value};

        use crate::paths::GxserverPaths;

        // Everything else is Composio's own; `call_tool` below shadows its namesake.
        pub(crate) use crate::connectors::composio::*;

        /// Runs one Composio tool here or on the main computer, returning the answer text and
        /// `Some(main_computer_name)` when a remote main computer answered. Blocking.
        pub(crate) fn call_tool(
            paths: &GxserverPaths,
            workspace: &str,
            tool: &str,
            arguments: &Value,
        ) -> Result<(String, Option<String>), String> {
            if let Some((computer, name)) = super::super::remote()? {
                let params = json!({
                    "workspace": super::super::workspace_ref(paths, workspace),
                    "tool": tool,
                    "arguments": arguments,
                    "wholeAnswer": true,
                });
                if let Some(answer) = super::super::ask_main(
                    &computer,
                    &name,
                    "composioCall",
                    params,
                    super::super::LONG,
                )? {
                    return Ok((
                        answer["text"].as_str().unwrap_or_default().to_string(),
                        Some(name),
                    ));
                }
            }
            crate::connectors::composio::call_tool(paths, workspace, tool, arguments)
                .map(|text| (text, None))
        }
    }

    pub(crate) mod executor {
        use serde_json::{json, Value};

        use super::super::super::super::executor::agent as local;
        use super::super::super::peer;
        // Everything else is the local Executor's; the functions below shadow their namesakes.
        pub(crate) use local::*;

        fn ask(op: &str, params: Value) -> Result<Option<Value>, String> {
            match super::super::remote()? {
                Some((computer, name)) => {
                    super::super::ask_main(&computer, &name, op, params, super::super::LONG)
                }
                None => Ok(None),
            }
        }

        pub(crate) fn plan_calls(arguments: &Value) -> Result<Vec<PlannedCall>, String> {
            match ask("executorPlanCalls", json!({ "arguments": arguments }))? {
                Some(answer) => Ok(peer::calls_from(&answer["calls"])),
                None => local::plan_calls(arguments),
            }
        }

        pub(crate) fn plan_program(arguments: &Value) -> Result<PlannedProgram, String> {
            match ask("executorPlanProgram", json!({ "arguments": arguments }))? {
                Some(answer) => Ok(peer::program_from(&answer["program"])),
                None => local::plan_program(arguments),
            }
        }

        pub(crate) fn call(tool: &str, arguments: &Value) -> Result<Step, String> {
            match ask(
                "executorCall",
                json!({ "tool": tool, "arguments": arguments }),
            )? {
                Some(answer) => peer::step_from(&answer["step"]),
                None => local::call(tool, arguments),
            }
        }

        pub(crate) fn resume(request_id: &str, approve: bool) -> Result<Step, String> {
            match ask(
                "executorResume",
                json!({ "requestId": request_id, "approve": approve }),
            )? {
                Some(answer) => peer::step_from(&answer["step"]),
                None => local::resume(request_id, approve),
            }
        }
    }
}

/// gxserver's own origin on this computer, where Composio sends the browser back.
fn redirect_base(state: &AppState) -> String {
    format!(
        "http://{}:{}",
        state.config.listeners.local.host, state.config.listeners.local.port
    )
}

/// The Composio rows and the Executor's in `/api/readConnectors`, from the main computer, and
/// `connectorsMain`, the row that says which computer that is.
fn patch_read(state: &AppState, answer: &mut Value, params: &Map<String, Value>) {
    let mut failure = None;
    if let Route::There(computer, main) = pick::route(state) {
        let workspaces: Vec<Value> = answer["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| json!({ "id": row["workspaceId"], "name": row["name"] }))
            .collect();
        let asked = link::call(
            &computer,
            "read",
            json!({
                "workspaces": workspaces,
                "recheckApps": params.get("recheckApps").cloned().unwrap_or(Value::Null),
            }),
            if params.get("recheckApps").and_then(Value::as_str) == Some("wait") {
                QUICK
            } else {
                READ
            },
        );
        match asked {
            Ok(there) => {
                for row in answer["workspaces"].as_array_mut().into_iter().flatten() {
                    let id = row["workspaceId"].as_str().unwrap_or_default().to_string();
                    match there["workspaces"].get(&id) {
                        Some(found) if found.get("error").is_some() => {
                            row["composio"]["mainError"] = found["error"].clone();
                        }
                        Some(found) => row["composio"] = found.clone(),
                        None => {}
                    }
                }
                if !there["executor"].is_null() {
                    answer["executor"] = there["executor"].clone();
                }
            }
            Err(Failed::Older) => {}
            Err(failed) => failure = Some(failed.message(&main.name)),
        }
    }
    answer["connectorsMain"] = pick::view(state, failure.as_deref());
}

/// Runs one of Settings' Connectors actions (route_http/connectors.rs): the Composio ones on the
/// main computer when that is another one, and `/api/readConnectors` with the main computer's
/// rows. Blocking.
pub(crate) fn run_settings_action(
    state: &AppState,
    path: &str,
    action: fn(&AppState, &Map<String, Value>) -> Result<Value, DomainStateError>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    if path == "/api/readConnectors" {
        let mut answer = action(state, params)?;
        patch_read(state, &mut answer, params);
        return Ok(answer);
    }
    if !SETTINGS_PATHS.contains(&path) {
        return action(state, params);
    }
    let (computer, main) = match pick::route(state) {
        Route::Here => return action(state, params),
        Route::Paused(message, _) => return Err(DomainStateError::bad_request(message)),
        Route::There(computer, main) => (computer, main),
    };
    let workspace = super::super::api::workspace_param(state, params)?;
    let mut forwarded = params.clone();
    forwarded.remove("workspaceId");
    if path == "/api/signInComposio" {
        forwarded.insert("redirectBase".to_string(), json!(redirect_base(state)));
    }
    let asked = link::call(
        &computer,
        "settings",
        json!({
            "path": path,
            "workspace": workspace_ref(&state.paths, &workspace),
            "params": forwarded,
        }),
        if path == "/api/callComposioTool" {
            LONG
        } else {
            QUICK
        },
    );
    match asked {
        Ok(mut answer) => {
            // Settings here knows the workspace by this computer's id.
            if answer.get("workspaceId").is_some() {
                answer["workspaceId"] = json!(workspace);
            }
            if path != "/api/listComposioTools" && path != "/api/callComposioTool" {
                super::super::broadcast_connectors_changed(state, &workspace);
            }
            Ok(answer)
        }
        Err(Failed::Older) => action(state, params),
        Err(failed) => Err(DomainStateError::bad_request(failed.message(&main.name))),
    }
}

/// The browser came back from a Composio sign-in this computer doesn't know: one this computer
/// started for the main computer. The page to show, and its status, when the main computer
/// finished (or refused) it.
pub(crate) async fn finish_oauth_elsewhere(
    state: &std::sync::Arc<AppState>,
    query: String,
) -> Option<(u16, String)> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let Route::There(computer, _) = pick::route(&state) else {
            return None;
        };
        let answer = link::call(&computer, "oauthFinish", json!({ "query": query }), QUICK).ok()?;
        let status = answer["status"].as_u64().unwrap_or(400) as u16;
        if status == 200 {
            super::super::broadcast_connectors_changed(
                &state,
                crate::workspaces::DEFAULT_WORKSPACE_ID,
            );
        }
        Some((status, answer["html"].as_str()?.to_string()))
    })
    .await
    .ok()
    .flatten()
}
