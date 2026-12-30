//! `/api/connectorsRemote {op, …}`: what the user's other computers' gxservers ask the main
//! computer for connectors. Sent only by gxserver itself, never relayed (relay.rs), like
//! `/api/gbotsRemote`; answered only for a connected computer, and only while this computer is
//! the main one for connectors.
//!
//! | op | does |
//! | --- | --- |
//! | `status` | this computer's connectors revision, so the other computer notices a change |
//! | `tools` | the tools a workspace's agents get (`workspace`) |
//! | `composioCall` | runs one Composio tool (`tool`, `arguments`) |
//! | `executorPlanCalls`, `executorPlanProgram` | reads an Executor call or program (`arguments`) |
//! | `executorCall`, `executorResume` | runs an Executor tool, or answers its paused step |
//! | `read` | each workspace's Composio row and the Executor's, for Settings (`workspaces`) |
//! | `settings` | one of Settings' Composio actions (`path`, `params`) |
//! | `oauthFinish` | the browser's return from a Composio sign-in started there (`query`) |
//!
//! A workspace is named by its id and its name there (`workspace: {id, name}`): the same id
//! here, else the workspace with that name, else the default one when that is what it names.

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{json, Map, Value};

use crate::domain::{DomainStateError, DomainStateError as Error};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::workspaces::{workspaces_feature_enabled, DEFAULT_WORKSPACE_ID};

use super::super::agent::ToolFacts;
use super::super::api;
use super::super::composio;
use super::super::executor::agent::{self as executor, PlannedCall, PlannedProgram, Step};
use super::super::workspace::connector_workspaces;

pub(crate) const CONNECTORS_REMOTE_ENDPOINT: &str = "/api/connectorsRemote";

/// Settings' Composio actions another computer sends here (forward.rs).
pub(super) const SETTINGS_PATHS: [&str; 7] = [
    "/api/signInComposio",
    "/api/signOutComposio",
    "/api/refreshComposio",
    "/api/connectComposioApp",
    "/api/disconnectComposioApp",
    "/api/listComposioTools",
    "/api/callComposioTool",
];

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> &'a str {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

fn refused(code: &'static str, message: String) -> DomainStateError {
    Error { code, message }
}

/// The workspace here that `params.workspace` names.
fn workspace(state: &AppState, params: &Map<String, Value>) -> Result<String, DomainStateError> {
    if !workspaces_feature_enabled() {
        return Ok(DEFAULT_WORKSPACE_ID.to_string());
    }
    let named = params.get("workspace").cloned().unwrap_or(Value::Null);
    let id = named.get("id").and_then(Value::as_str).unwrap_or_default();
    let name = named
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let workspaces = connector_workspaces(&state.paths)?;
    if let Some(found) = workspaces.iter().find(|workspace| workspace.id == id) {
        return Ok(found.id.clone());
    }
    if let Some(found) = workspaces
        .iter()
        .find(|workspace| !name.is_empty() && workspace.name.eq_ignore_ascii_case(name))
    {
        return Ok(found.id.clone());
    }
    if id == DEFAULT_WORKSPACE_ID || id.is_empty() {
        return Ok(DEFAULT_WORKSPACE_ID.to_string());
    }
    Err(refused(
        "badRequest",
        format!(
            "{} has no workspace named {name}, so it has no connectors for it. Give the workspace the same name on both computers.",
            crate::connected_computers::this_computer_name()
        ),
    ))
}

pub(super) fn step_json(step: Step) -> Value {
    match step {
        Step::Done(result) => json!({ "done": result }),
        Step::Approval {
            request_id,
            key,
            label,
            input,
        } => json!({ "approval": {
            "requestId": request_id, "key": key, "label": label, "input": input,
        } }),
    }
}

pub(super) fn step_from(value: &Value) -> Result<Step, String> {
    if let Some(done) = value.get("done") {
        return Ok(Step::Done(done.clone()));
    }
    let approval = value
        .get("approval")
        .ok_or("The main computer's answer was unreadable.")?;
    let field = |key: &str| {
        approval
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Ok(Step::Approval {
        request_id: field("requestId"),
        key: field("key"),
        label: field("label"),
        input: approval.get("input").cloned().unwrap_or(Value::Null),
    })
}

pub(super) fn calls_json(calls: Vec<PlannedCall>) -> Value {
    Value::Array(
        calls
            .into_iter()
            .map(|call| json!({
                "key": call.facts.key, "facts": call.facts, "label": call.label, "input": call.input,
            }))
            .collect(),
    )
}

/// What the other computer said of the tool `key`. An older Ghostex sends no facts, so nothing is
/// known of it.
fn facts_from(facts: &Value, key: &Value) -> ToolFacts {
    let key = key.as_str().unwrap_or_default();
    serde_json::from_value::<ToolFacts>(facts.clone())
        .ok()
        .filter(|facts| facts.key == key)
        .unwrap_or_else(|| ToolFacts::unknown(key.to_string()))
}

pub(super) fn calls_from(value: &Value) -> Vec<PlannedCall> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|call| PlannedCall {
            facts: facts_from(&call["facts"], &call["key"]),
            label: call["label"].as_str().unwrap_or_default().to_string(),
            input: call.get("input").cloned().unwrap_or(Value::Null),
        })
        .collect()
}

pub(super) fn program_json(program: PlannedProgram) -> Value {
    json!({
        "code": program.code,
        "keys": program.tools.iter().map(|tool| &tool.key).collect::<Vec<_>>(),
        "facts": program.tools,
        "wholeApps": program.whole_apps,
        "labels": program.labels,
    })
}

pub(super) fn program_from(value: &Value) -> PlannedProgram {
    let list = |key: &str| -> Vec<String> {
        value[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    PlannedProgram {
        code: value["code"].as_str().unwrap_or_default().to_string(),
        tools: value["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, key)| facts_from(&value["facts"][index], key))
            .collect(),
        whole_apps: list("wholeApps"),
        labels: list("labels"),
    }
}

/// A provider's own failure goes back as `error`, so the other computer hands the agent its
/// words unchanged.
fn outcome<T>(result: Result<T, String>, ok: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => ok(value),
        Err(error) => json!({ "error": error }),
    }
}

/// A loopback `http` origin: where the other computer's own gxserver takes the browser's return.
fn loopback_origin(base: &str) -> bool {
    ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"]
        .iter()
        .any(|prefix| {
            base.strip_prefix(prefix)
                .is_some_and(|port| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()))
        })
}

fn settings(state: &AppState, params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let path = text(params, "path");
    if !SETTINGS_PATHS.contains(&path) {
        return Err(refused(
            "badRequest",
            "The main computer doesn't take that Connectors action.".to_string(),
        ));
    }
    let workspace = workspace(state, params)?;
    let mut forwarded = params
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    forwarded.insert("workspaceId".to_string(), json!(workspace));
    let answer = match path {
        "/api/signInComposio" => {
            let base = text(&forwarded, "redirectBase").to_string();
            if !loopback_origin(&base) {
                return Err(refused(
                    "badRequest",
                    "The sign-in's return address must be the other computer's own Ghostex."
                        .to_string(),
                ));
            }
            let url = composio::sign_in(&state.paths, &workspace, &base).map_err(api::failed)?;
            json!({ "workspaceId": workspace, "signInUrl": url })
        }
        "/api/signOutComposio" => api::sign_out_composio(state, &forwarded)?,
        "/api/refreshComposio" => api::refresh_composio(state, &forwarded)?,
        "/api/connectComposioApp" => api::connect_composio_app(state, &forwarded)?,
        "/api/disconnectComposioApp" => api::disconnect_composio_app(state, &forwarded)?,
        "/api/listComposioTools" => api::list_composio_tools(state, &forwarded)?,
        _ => api::call_composio_tool(state, &forwarded)?,
    };
    if matches!(
        path,
        "/api/signOutComposio" | "/api/refreshComposio" | "/api/disconnectComposioApp"
    ) {
        super::super::broadcast_connectors_changed(state, &workspace);
    }
    Ok(answer)
}

/// Each workspace's Composio row (or why it has none here) and the Executor's, for the other
/// computer's Settings.
fn read(state: &AppState, params: &Map<String, Value>) -> Value {
    let recheck = text(params, "recheckApps");
    let mut rows = Map::new();
    for named in params
        .get("workspaces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(asked_id) = named.get("id").and_then(Value::as_str) else {
            continue;
        };
        let mut one = Map::new();
        one.insert("workspace".to_string(), named.clone());
        let row = match workspace(state, &one) {
            Ok(workspace) => {
                match recheck {
                    "background" => composio::recheck_connected_soon(&state.paths, &workspace),
                    "wait" if composio::signed_in(&state.paths, &workspace) => {
                        let _ = composio::recheck_connected(&state.paths, &workspace);
                    }
                    _ => {}
                }
                api::composio_status(state, &workspace)
            }
            Err(error) => json!({ "error": error.message }),
        };
        rows.insert(asked_id.to_string(), row);
    }
    json!({
        "workspaces": rows,
        "executor": super::super::executor::status(&state.paths),
    })
}

fn run(state: &AppState, params: &Map<String, Value>) -> Result<Value, DomainStateError> {
    let main = super::pick::main_computer(state);
    if !main.this_computer {
        return Err(refused(
            "conflict",
            format!(
                "{} isn't your main computer for connectors: it uses {}. Pick the same main computer in Settings > Connectors on both computers.",
                crate::connected_computers::this_computer_name(),
                main.name
            ),
        ));
    }
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    Ok(match text(params, "op") {
        "status" => json!({
            "serverId": state.metadata.server_id,
            "name": crate::connected_computers::this_computer_name(),
            "revision": super::super::agent::tools_revision(),
        }),
        "tools" => json!({
            "tools": super::forward::local_workspace_tools(&state.paths, &workspace(state, params)?),
        }),
        "composioCall" => {
            let workspace = workspace(state, params)?;
            let whole_answer = params.get("wholeAnswer").and_then(Value::as_bool) == Some(true);
            outcome(
                composio::call_tool(&state.paths, &workspace, text(params, "tool"), &arguments),
                |text| json!({ "text": fit_composio_peer_answer(text, whole_answer) }),
            )
        }
        "executorPlanCalls" => outcome(
            executor::plan_calls(&arguments),
            |calls| json!({ "calls": calls_json(calls) }),
        ),
        "executorPlanProgram" => outcome(
            executor::plan_program(&arguments),
            |program| json!({ "program": program_json(program) }),
        ),
        "executorCall" => outcome(
            executor::call(text(params, "tool"), &arguments),
            |step| json!({ "step": step_json(step) }),
        ),
        "executorResume" => outcome(
            executor::resume(
                text(params, "requestId"),
                params.get("approve").and_then(Value::as_bool) == Some(true),
            ),
            |step| json!({ "step": step_json(step) }),
        ),
        "read" => read(state, params),
        "settings" => settings(state, params)?,
        _ => {
            return Err(refused(
                "badRequest",
                "The main computer doesn't know that connectors request.".to_string(),
            ))
        }
    })
}

/// The browser's return from a Composio sign-in another computer started for this one: the page
/// it shows, and its status.
async fn oauth_finish(state: Arc<AppState>, params: &Map<String, Value>) -> Value {
    let query = text(params, "query").to_string();
    let routed = super::super::serve_oauth_redirect(state, Some(query)).await;
    let status = routed.response.status().as_u16();
    let html = axum::body::to_bytes(routed.response.into_body(), 256 * 1024)
        .await
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    json!({ "status": status, "html": html })
}

/// Keeps the whole answer for a Ghostex that asked for it (`wholeAnswer: true`) and clips at
/// 30,000 characters for older computers that pass `composioCall` text straight to their agent.
fn fit_composio_peer_answer(text: String, whole_answer: bool) -> String {
    if whole_answer {
        text
    } else {
        composio::clip_legacy_output(&text)
    }
}

/// `/api/connectorsRemote` on the main computer: a call from another computer's gxserver.
pub(crate) async fn handle_connectors_remote(
    state: Arc<AppState>,
    caller: Principal,
    endpoint_path: String,
    request_id: String,
    params: Map<String, Value>,
) -> RoutedResponse {
    if !matches!(caller, Principal::Peer { .. }) {
        return domain_error_response(
            endpoint_path,
            request_id,
            refused(
                "forbidden",
                "Only another computer's Ghostex uses this.".to_string(),
            ),
        );
    }
    let outcome = if text(&params, "op") == "oauthFinish" {
        if super::pick::main_computer(&state).this_computer {
            Ok(oauth_finish(state.clone(), &params).await)
        } else {
            Err(refused(
                "conflict",
                "This computer isn't your main computer for connectors any more.".to_string(),
            ))
        }
    } else {
        let task_state = state.clone();
        tokio::task::spawn_blocking(move || run(&task_state, &params))
            .await
            .unwrap_or_else(|error| {
                Err(DomainStateError::corrupt_state(format!(
                    "Connectors stopped unexpectedly: {error}"
                )))
            })
    };
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composio_peer_answer_stays_whole_for_new_callers_and_clips_for_older_ones() {
        let long = "a".repeat(35_000);
        assert_eq!(fit_composio_peer_answer(long.clone(), true), long);
        let clipped = fit_composio_peer_answer(long, false);
        assert_eq!(
            clipped.chars().count(),
            30_000 + "…[truncated]".chars().count()
        );
        assert!(clipped.ends_with("…[truncated]"));

        let long_err = format!("Error: {}", "e".repeat(35_000));
        assert_eq!(fit_composio_peer_answer(long_err.clone(), true), long_err);
        let clipped_err = fit_composio_peer_answer(long_err, false);
        assert!(clipped_err.starts_with("Error: "));
        assert!(clipped_err.ends_with("…[truncated]"));
        assert_eq!(
            clipped_err.strip_prefix("Error: ").unwrap().chars().count(),
            30_000 + "…[truncated]".chars().count()
        );
    }
}
