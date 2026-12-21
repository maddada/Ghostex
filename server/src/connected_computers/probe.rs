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
pub(crate) async fn answer(
    caller: &Principal,
    state: &crate::server::AppState,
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
    if p["target"] != state.metadata.server_id || !allowed() {
        return refuse();
    }
    // CDXC:RemoteMachines 2026-12-12 WHY: /api/listSessions runs due session
    // repairs even for slim reads. Check actual list access through a read-only
    // connection. Never return session data or fall back to a repairing endpoint.
    if p["op"] == "route" {
        return routed_json(
            Some(ENDPOINT.into()),
            StatusCode::OK,
            rpc_success(request, json!({"reached":state.metadata.server_id})),
        );
    }
    if p["op"] == "list" {
        let path = state.paths.state_db_file.clone();
        let readable = tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
            let db = super::checks::open_read_only(&path)?;
            db.query_row("SELECT EXISTS(SELECT 1 FROM sessions LIMIT 1)", [], |r| {
                r.get::<_, bool>(0)
            })?;
            Ok(())
        })
        .await;
        return routed_json(
            Some(ENDPOINT.into()),
            StatusCode::OK,
            rpc_success(
                request,
                json!({"listReadable":matches!(readable,Ok(Ok(())))}),
            ),
        );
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
        "/api/listSessions",
        "/api/createAgentSession",
        "/api/sendSessionChatMessage",
        "/api/readSessionChat",
    ]
    .into_iter()
    .all(super::relay::relay_forwards)
}

fn call(c: &ConnectedComputer, params: Value) -> Result<Value, &'static str> {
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
        .post(format!("{}{ENDPOINT}", c.base_url))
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
        .limit(4096)
        .read_json()
        .map_err(|_| "noResult")?;
    if response["result"].is_object() {
        Ok(response["result"].clone())
    } else {
        Err("noResult")
    }
}

pub(super) fn run(c: &ConnectedComputer, row: &mut Value) {
    if !allowed() {
        row["detail"] = json!("This computer does not allow all three agent operations.");
        return;
    }
    // CDXC:RemoteMachines 2026-12-13 WHY: independently confirm the registered
    // path before testing list access. No caller-supplied hosts or fresh SSH logins.
    // An older peer may reject this operation but still support the list read.
    let route = call(c, json!({"target":c.server_id,"op":"route"}));
    row["routeResult"] = json!(match &route {
        Ok(v) if v["reached"] == c.server_id => "Reached",
        Err("unreachable") => "No response",
        _ => "Unverified",
    });
    let result = call(c, json!({"target":c.server_id,"op":"list"}));
    if !matches!(&result, Ok(v) if v["listReadable"] == true) {
        if matches!(&result, Err("refused" | "unreachable") | Ok(_)) {
            row["sessionList"] = json!(false);
        }
        let (state, reason, fix) = match result.err() {
            Some("unsupported") => (
                "unknown",
                "Check unavailable",
                "Update Ghostex on this computer to enable read-only checks.",
            ),
            Some("refused") => (
                "failed",
                "Access refused",
                "Check Agent access in Settings › Devices on both computers. Reconnect the approved link and recheck.",
            ),
            Some("unreachable") => (
                "failed",
                "No response",
                "Check that Ghostex is running there and reconnect the saved route.",
            ),
            Some("listener") => (
                "unknown",
                "Unverified tunnel",
                "Reopen the connection in Devices before checking again.",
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
    row["routeResult"] = json!("Reached");
    row["agents"] = json!("List verified");
    row["state"] = json!("partial");
    let start = match call(c, json!({"target":c.server_id,"op":"start"})) {
        Ok(start) => start,
        Err(reason) => {
            row["detail"] = json!(match reason {
                "refused" => "The list was readable, but the peer refused the diagnostic inbox. Check Agent access on both computers.",
                "unsupported" => "The list was readable. This version does not support the diagnostic inbox.",
                _ => "The list was readable. The diagnostic inbox did not respond. Recheck the link.",
            });
            return;
        }
    };
    row["detail"] =
        json!("The list was readable. The peer returned an invalid diagnostic response.");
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
        json!({"target":c.server_id,"op":"message","id":id,"value":value}),
    );
    if !matches!(sent,Ok(ref v) if v["accepted"]==true) {
        row["probe"]["message"] = json!(false);
        row["agents"] = json!("Send unconfirmed");
        row["detail"]=json!("The diagnostic inbox opened but did not acknowledge the message. It expires in 20 seconds.");
    } else {
        row["probe"]["message"] = json!(true);
        let read = call(c, json!({"target":c.server_id,"op":"read","id":id}));
        if matches!(read,Ok(ref v) if v["value"]==value) {
            row["probe"]["read"] = json!(true);
            row["state"] = json!("live");
            row["agents"] = json!("Channel live");
            row["detail"]=json!("The peer allows starting, messaging and reading. Ghostex verified read access to the session list and exchanged a temporary diagnostic message.");
            return;
        }
        row["probe"]["read"] = json!(false);
        row["agents"] = json!("Read unconfirmed");
        row["detail"] =
            json!("The diagnostic message was accepted but its readback could not be verified.");
    }
    row["state"] = json!("failed");
    row["fix"] = json!("Check the connection on both sides and retry the full exchange.");
}

/// The backup path is an existing local forward. Never send credentials,
/// start a tunnel, accept redirects or take a host/port from the requester.
pub(super) fn health(url: &str) -> Option<bool> {
    ghostex_paths::loopback_owner::check_url(url).ok()?;
    let Ok(mut response) = crate::http_agent::answering_agent()
        .get(format!("{url}/api/health"))
        .config()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .call()
    else {
        return Some(false);
    };
    let body: Value = response
        .body_mut()
        .with_config()
        .limit(4096)
        .read_json()
        .ok()?;
    if body["product"] != crate::constants::GXSERVER_PRODUCT {
        return None;
    }
    Some(body["ok"] == true)
}
