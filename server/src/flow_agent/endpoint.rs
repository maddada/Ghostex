//! `/api/flowAgent`: `{ op: "status" | "open" | "newChat" | "find" | "elsewhere", name?, lanes?,
//! path? }`.
//!
//! - `status`: whether Flow organizes this computer by itself (never any more), and its chat.
//! - `open`: its chat, made when there is none; `newChat` starts over.
//! - `find`: what fits a lane called `name`, among the lanes of `lanes` when given.
//! - `elsewhere`: why the caller may not ask another computer for `path` (`limits.rs`). The CLI
//!   asks before a request of an agent leaves without passing this gxserver.
//!
//! Its merge suggestions are in the lanes' document and are answered with `/api/updateFlowLanes`
//! (`suggestions`), like every change of the lanes.

use std::collections::HashSet;

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};

use super::{chat, find, limits, store};

pub(crate) const FLOW_AGENT_ENDPOINT: &str = "/api/flowAgent";

/// A shorter name says too little about the lane.
const SHORTEST_NAME: usize = 3;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Params {
    op: String,
    name: String,
    lanes: Option<HashSet<String>>,
    path: String,
}

pub(crate) async fn handle_flow_agent_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    match answer(state, caller, body).await {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

async fn answer(
    state: &AppState,
    caller: &Principal,
    body: &Value,
) -> Result<Value, DomainStateError> {
    let params = read_domain_rpc_params(body)?;
    let params: Params = serde_json::from_value(Value::Object(params))
        .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
    if params.op == "elsewhere" {
        return Ok(json!({ "refused": limits::refused_elsewhere(state, caller, &params.path) }));
    }
    crate::flow_lanes::refuse_while_off(state)?;
    let failed = DomainStateError::bad_request;
    match params.op.as_str() {
        "status" | "" => store::blocking(state, status).await.map_err(failed),
        "open" | "newChat" => {
            // Like Ghostex AI's: an agent can't start Flow's chat, only the user.
            if !crate::chief::may_change_chief(caller) {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Only the user can open the chat with Flow, from Ghostex Flow."
                        .to_string(),
                });
            }
            let fresh = params.op == "newChat";
            store::blocking(state, move |state| chat::open_chat(state, fresh))
                .await
                .map_err(failed)
        }
        "find" if params.name.trim().chars().count() < SHORTEST_NAME => Ok(json!({ "finds": [] })),
        "find" => find::find(state, params.name, params.lanes)
            .await
            .map_err(failed),
        other => Err(failed(format!(
            "Unknown op {other}: use status, open, newChat or find."
        ))),
    }
}

/// CDXC:Islands 2026-12-25 WHY:
/// `organizes` is always `false`: the user went back to one strip per project (Q135, `FlowDocument::for_strips` in gx-core), so no window shows the lanes Flow filed chats into, and it would go on moving chats where nobody sees it. 14.2.0 and older still ask.
fn status(state: &AppState) -> Result<Value, DomainStateError> {
    let db = store::open(state)?;
    let server_id = &state.metadata.server_id;
    let chat = chat::current(&db, &DomainRepository::new(&db, server_id), server_id)?;
    Ok(json!({
        "organizes": false,
        "chat": chat.map(|(project, session)| json!({
            "projectId": project,
            "sessionId": session,
        })),
    }))
}
