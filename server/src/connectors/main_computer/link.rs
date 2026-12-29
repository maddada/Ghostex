//! One call from this gxserver to the main computer's `/api/connectorsRemote`, over the link the
//! desktop app keeps to it (crate::connected_computers), with that computer's token for this one.

use std::time::Duration;

use serde_json::{json, Value};

use crate::connected_computers::ConnectedComputer;
use crate::constants::{GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION};

use super::peer::CONNECTORS_REMOTE_ENDPOINT;
use super::pick::{mark_older, offline_message};

/// Why a call to the main computer didn't give an answer.
pub(super) enum Failed {
    /// It didn't answer: the sentence for the agent and the page.
    Away(String),
    /// It runs a Ghostex without `/api/connectorsRemote`: use this computer's own connectors.
    Older,
    /// It answered with an error: its message.
    Refused(String),
}

impl Failed {
    pub(super) fn message(&self, name: &str) -> String {
        match self {
            Failed::Away(message) | Failed::Refused(message) => message.clone(),
            Failed::Older => format!(
                "{name} runs an older Ghostex that can't hold connectors for your other computers. Try again: this computer now uses its own connectors."
            ),
        }
    }
}

/// `op` on the main computer with `params`; its answer's `result`.
pub(super) fn call(
    computer: &ConnectedComputer,
    op: &str,
    mut params: Value,
    timeout: Duration,
) -> Result<Value, Failed> {
    let url = format!("{}{CONNECTORS_REMOTE_ENDPOINT}", computer.base_url);
    computer
        .check_listener(&url)
        .map_err(|foreign| Failed::Away(foreign.to_string()))?;
    params["op"] = json!(op);
    let body = json!({ "params": params, "protocolVersion": GXSERVER_PROTOCOL_VERSION });
    let response = crate::http_agent::answering_agent()
        .post(&url)
        .header("authorization", format!("Bearer {}", computer.token()))
        .header("content-type", "application/json")
        .header(
            GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .config()
        .timeout_global(Some(timeout))
        .build()
        .send(body.to_string())
        .map_err(|_| Failed::Away(offline_message(&computer.name)))?;
    let status = response.status();
    let envelope: Value = crate::http_agent::read_json(response).unwrap_or(Value::Null);
    if status.is_success() && envelope.get("ok").and_then(Value::as_bool) != Some(false) {
        return Ok(envelope.get("result").cloned().unwrap_or(Value::Null));
    }
    let code = envelope
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let message = envelope
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // An older gxserver doesn't know the endpoint, or its peer gate doesn't list it.
    let older = status.as_u16() == 404
        || code == "notFound"
        || (code == "forbidden" && message.contains(CONNECTORS_REMOTE_ENDPOINT));
    if older {
        mark_older(&computer.server_id);
        return Err(Failed::Older);
    }
    if code == "answerTooBig" || status.as_u16() == 413 {
        let limit_mib = ghostex_pair_route::MESSAGE_LIMIT / (1024 * 1024);
        return Err(Failed::Refused(format!(
            "{}'s connector answer was too large to send over the computer link (limit: {limit_mib} MiB). Ask for fewer items or a smaller range.",
            computer.name
        )));
    }
    if status.is_server_error() && message.is_empty() {
        return Err(Failed::Away(offline_message(&computer.name)));
    }
    Err(Failed::Refused(if message.is_empty() {
        format!("{} answered {status}.", computer.name)
    } else {
        format!("{}: {message}", computer.name)
    }))
}
