//! A short-lived diagnostic mailbox. It never launches an agent or touches a user's sessions.
use super::ConnectedComputer;
use crate::{
    constants::{GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION},
    protocol::{rpc_error, rpc_success},
    security::Principal,
    server::{routed_json, RoutedResponse},
};
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use uuid::Uuid;

pub(crate) const ENDPOINT: &str = "/api/agentLinkProbe";

struct Mailbox {
    opened: Instant,
    message: Option<Uuid>,
}

/// CDXC:RemoteMachines 2026-12-12 WHY:
/// The probe goes through the existing peer grant on every step. It can exchange one random UUID only with its creator. It proves the agent channel, never permission to write to any particular chat or availability of a model.
pub(crate) fn answer(
    caller: &Principal,
    local: &str,
    request: String,
    body: &Value,
) -> RoutedResponse {
    let refuse = || {
        routed_json(
            Some(ENDPOINT.into()),
            StatusCode::FORBIDDEN,
            rpc_error(
                "forbidden",
                "No matching device check.",
                Some(request.clone()),
            ),
        )
    };
    let Principal::Peer { server_id, .. } = caller else {
        return refuse();
    };
    let p = &body["params"];
    // Never report a successful exchange if the corresponding actual operations
    // are outside either end's peer policy, even if this diagnostic is available.
    if p["target"] != local || !allowed() {
        return refuse();
    }
    static BOXES: OnceLock<Mutex<HashMap<(String, Uuid), Mailbox>>> = OnceLock::new();
    let mut boxes = BOXES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    boxes.retain(|_, b| b.opened.elapsed() < Duration::from_secs(20));
    let parse = |field: &str| p[field].as_str()?.parse::<Uuid>().ok();
    let result = match p["op"].as_str() {
        Some("start") if boxes.len() < 128 => {
            let id = Uuid::new_v4();
            boxes.insert(
                (server_id.clone(), id),
                Mailbox {
                    opened: Instant::now(),
                    message: None,
                },
            );
            json!({"id":id.to_string(),"platform":super::checks::platform()})
        }
        Some("message") => {
            let (Some(id), Some(value)) = (parse("id"), parse("value")) else {
                return refuse();
            };
            let Some(b) = boxes.get_mut(&(server_id.clone(), id)) else {
                return refuse();
            };
            if b.message.is_some() {
                return refuse();
            }
            b.message = Some(value);
            json!({"accepted":true})
        }
        Some("read") => {
            let Some(id) = parse("id") else {
                return refuse();
            };
            let Some(value) = boxes
                .remove(&(server_id.clone(), id))
                .and_then(|b| b.message)
            else {
                return refuse();
            };
            json!({"value":value.to_string()})
        }
        _ => return refuse(),
    };
    routed_json(
        Some(ENDPOINT.into()),
        StatusCode::OK,
        rpc_success(request, result),
    )
}

fn allowed() -> bool {
    [
        "/api/createAgentSession",
        "/api/sendSessionChatMessage",
        "/api/readSessionChat",
    ]
    .into_iter()
    .all(super::relay::relay_forwards)
}

fn call(c: &ConnectedComputer, path: &str, params: Value) -> Result<Value, &'static str> {
    let current = super::find(&c.server_id)
        .filter(|x| {
            x.agent_access
                && x.waiting.is_none()
                && x.base_url == c.base_url
                && x.token() == c.token()
        })
        .ok_or("changed")?;
    current
        .check_listener(&c.base_url)
        .map_err(|_| "listener")?;
    let mut res = crate::http_agent::answering_agent()
        .post(format!("{}{path}", c.base_url))
        .header("authorization", format!("Bearer {}", c.token()))
        .header("content-type", "application/json")
        .header(
            GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .config()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .send(json!({"params":params,"protocolVersion":GXSERVER_PROTOCOL_VERSION}).to_string())
        .map_err(|_| "unreachable")?;
    match res.status().as_u16() {
        401 | 403 => return Err("refused"),
        404 | 426 => return Err("unsupported"),
        200 => {}
        _ => return Err("noResult"),
    }
    let response: Value = res
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_json()
        .map_err(|_| "noResult")?;
    if response["result"].is_object() {
        Ok(response["result"].clone())
    } else {
        Err("noResult")
    }
}

pub(super) fn run(c: &ConnectedComputer, row: &mut Value) {
    // A read through the real peer session-list operation works with older servers too.
    // Discard the entire list. Neither project nor session data belong in this report.
    let result = call(
        c,
        "/api/listSessions",
        json!({"includeStopped":false,"slim":true}),
    );
    if !matches!(&result,Ok(v) if v["sessions"].is_array()) {
        let (state, reason, fix) = match result.err() {
            Some("refused") => (
                "failed",
                "Access refused",
                "Check Agent access in Settings › Remote on both computers. Reconnect the approved link and recheck.",
            ),
            Some("unreachable") => (
                "failed",
                "No response",
                "Check that Ghostex is running there and reconnect the saved route.",
            ),
            Some("listener") => (
                "unknown",
                "Unverified tunnel",
                "Reopen the connection in Remote before checking again.",
            ),
            _ => (
                "unknown",
                "No check result",
                "Check the connection and Ghostex versions on both computers.",
            ),
        };
        row["state"] = json!(state);
        row["agents"] = json!(reason);
        row["fix"] = json!(fix);
        return;
    }
    row["lastSeen"] = json!(super::checks::now());
    row["sessionList"] = json!(true);
    row["agents"] = json!("List verified");
    row["state"] = json!("partial");
    row["detail"]=json!("The session list responded. This peer did not confirm support for the diagnostic exchange.");
    if !allowed() {
        row["detail"] = json!("This computer does not allow all three agent operations.");
        return;
    }
    let Ok(start) = call(c, ENDPOINT, json!({"target":c.server_id,"op":"start"})) else {
        return;
    };
    let Some(id) = start["id"].as_str().filter(|id| id.parse::<Uuid>().is_ok()) else {
        return;
    };
    if let Some(platform) = start["platform"]
        .as_str()
        .filter(|s| matches!(*s, "Windows" | "WSL" | "Linux" | "macOS"))
    {
        row["platform"] = json!(platform);
    }
    row["probe"]["start"] = json!(true);
    let value = Uuid::new_v4().to_string();
    let sent = call(
        c,
        ENDPOINT,
        json!({"target":c.server_id,"op":"message","id":id,"value":value}),
    );
    if !matches!(sent,Ok(ref v) if v["accepted"]==true) {
        row["agents"] = json!("Send unconfirmed");
        row["detail"]=json!("The diagnostic inbox opened but did not acknowledge the message. It expires in 20 seconds.");
    } else {
        row["probe"]["message"] = json!(true);
        let read = call(
            c,
            ENDPOINT,
            json!({"target":c.server_id,"op":"read","id":id}),
        );
        if matches!(read,Ok(ref v) if v["value"]==value) {
            row["probe"]["read"] = json!(true);
            row["state"] = json!("live");
            row["agents"] = json!("Channel live");
            row["detail"]=json!("The peer allows starting, messaging and reading. Ghostex read the session list and verified a message in a temporary diagnostic inbox.");
            return;
        }
        row["agents"] = json!("Read unconfirmed");
        row["detail"] =
            json!("The diagnostic message was accepted but its readback could not be verified.");
    }
    row["state"] = json!("failed");
    row["fix"] = json!("Check the connection on both sides and retry the full exchange.");
}
