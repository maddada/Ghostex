//! One gxserver-to-gxserver call to the main computer's `/api/mediaRemote`.

use std::time::Duration;

use serde_json::{json, Value};

use crate::connected_computers::ConnectedComputer;
use crate::constants::{GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION};

use super::peer::MEDIA_REMOTE_ENDPOINT;
use super::pick::{mark_older, offline_message};

pub(crate) enum Failed {
    Away(String),
    Older,
    Refused(String),
}

impl Failed {
    pub(crate) fn message(&self, name: &str) -> String {
        match self {
            Failed::Away(msg) | Failed::Refused(msg) => msg.clone(),
            Failed::Older => format!(
                "{name} runs an older Ghostex without Media Gen. This computer is using its own Media Gen setup instead."
            ),
        }
    }
}

pub(crate) fn call(
    computer: &ConnectedComputer,
    op: &str,
    mut params: Value,
    timeout: Duration,
) -> Result<Value, Failed> {
    let url = format!("{}{MEDIA_REMOTE_ENDPOINT}", computer.base_url);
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
    let older = status.as_u16() == 404
        || code == "notFound"
        || (code == "forbidden" && message.contains(MEDIA_REMOTE_ENDPOINT));
    if older {
        mark_older(&computer.server_id);
        return Err(Failed::Older);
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
