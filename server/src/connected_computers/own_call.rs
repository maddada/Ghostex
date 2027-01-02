//! A call gxserver itself makes to another computer's gxserver, for what no agent may ask over the
//! relay: over the saved connection, or over the approved link when there is none.

use std::time::Duration;

use serde_json::{json, Value};

use super::{pairs::Reply, registry, relay, user_acted, ConnectedComputer};
use crate::constants::{GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION};

const ANSWER_MAX: u64 = 16 * 1024 * 1024;

/// Why there is no answer, each with the sentence for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoAnswer {
    /// It isn't connected, or agents may not pass between the two computers.
    Closed(String),
    /// Its Ghostex doesn't know this call yet.
    Older(String),
    /// It can't be reached now, or its answer got lost.
    Away(String),
    /// It answered with an error.
    Refused(String),
}

impl NoAnswer {
    pub(crate) fn message(self) -> String {
        match self {
            Self::Closed(message)
            | Self::Older(message)
            | Self::Away(message)
            | Self::Refused(message) => message,
        }
    }
}

/// The one connected computer with this server id. Two that claim the same id are nobody's.
fn the_one(server_id: &str) -> Option<ConnectedComputer> {
    let all = registry::list();
    let mut named = all.into_iter().filter(|one| one.server_id == server_id);
    let computer = named.next()?;
    named.next().is_none().then_some(computer)
}

fn direct(
    computer: &ConnectedComputer,
    path: &str,
    body: &str,
    within: Duration,
) -> Result<Reply, ureq::Error> {
    let url = format!("{}{path}", computer.base_url);
    let response = crate::http_agent::answering_agent()
        .post(&url)
        .header("authorization", format!("Bearer {}", computer.token()))
        .header("content-type", "application/json")
        .header(
            GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        // gxserver's own call: the user didn't act.
        .header(user_acted::HEADER, user_acted::header_value(false))
        .config()
        .timeout_global(Some(within))
        .build()
        .send(body)?;
    let status = response.status().as_u16();
    let body = response
        .into_body()
        .into_with_config()
        .limit(ANSWER_MAX)
        .read_to_vec()?;
    Ok((status, None, body))
}

/// `result` of `path` on the computer `server_id`. Sent once: one that may have arrived is never
/// sent again another way. Blocking.
pub(crate) fn own_call(
    server_id: &str,
    path: &str,
    params: Value,
    within: Duration,
) -> Result<Value, NoAnswer> {
    let Some(computer) = the_one(server_id) else {
        let message = "That computer isn't connected to this one any more.";
        return Err(NoAnswer::Closed(message.into()));
    };
    if let Some(message) = computer.waiting_message() {
        return Err(NoAnswer::Closed(message));
    }
    if !computer.agent_access {
        return Err(NoAnswer::Closed(relay::access_off_message(&computer)));
    }
    let name = &computer.name;
    let away = || NoAnswer::Away(format!("{name} can't be reached right now."));
    let body = json!({ "params": params, "protocolVersion": GXSERVER_PROTOCOL_VERSION });
    let body = body.to_string();
    let over_link = || {
        let linked = registry::approved_links()
            .iter()
            .any(|link| link.server_id == server_id && link.agent_access);
        if !linked {
            return Err(away());
        }
        relay::send_over_link(server_id, path, body.as_bytes(), false).map_err(|_| away())
    };
    let is_ours = |computer: &ConnectedComputer| {
        let url = format!("{}{path}", computer.base_url);
        !computer.base_url.is_empty() && computer.check_listener(&url).is_ok()
    };
    let (status, _, answer) = if is_ours(&computer) {
        match direct(&computer, path, &body, within) {
            Ok(reply) => reply,
            Err(error) if crate::http_agent::never_connected(&error) => over_link()?,
            Err(_) => return Err(away()),
        }
    } else {
        over_link()?
    };
    read(name, path, status, &answer).unwrap_or_else(|| Err(away()))
}

fn read(name: &str, path: &str, status: u16, answer: &[u8]) -> Option<Result<Value, NoAnswer>> {
    let mut answer: Value = serde_json::from_slice(answer).ok()?;
    if (200..300).contains(&status) && answer["ok"] != false {
        return Some(Ok(answer["result"].take()));
    }
    let code = answer["error"].as_str().unwrap_or_default();
    let message = answer["message"].as_str().unwrap_or_default();
    let unknown = status == 404 || code == "forbidden" && message.contains(path);
    Some(Err(match code {
        "olderGhostex" => NoAnswer::Older(message.into()),
        _ if unknown => NoAnswer::Older(format!("Update Ghostex on {name} to use it here.")),
        "agentAccessOff" => NoAnswer::Closed(format!(
            "Agent access is off between this computer and {name}."
        )),
        _ if message.is_empty() => return None,
        _ => NoAnswer::Refused(message.into()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_says_why_there_is_none() {
        let path = "/api/outsideAppCall";
        let read = |status, body: Value| read("Mini", path, status, body.to_string().as_bytes());
        let good = read(200, json!({ "ok": true, "result": { "a": 1 } }));
        assert_eq!(good, Some(Ok(json!({ "a": 1 }))));
        let older = |answer| matches!(answer, Some(Err(NoAnswer::Older(_))));
        assert!(older(read(
            404,
            json!({ "error": "notFound", "message": "No." })
        )));
        let gate = format!("Agents on other computers can't use {path} on Mini.");
        assert!(older(read(
            403,
            json!({ "error": "forbidden", "message": gate })
        )));
        let link = json!({ "error": "olderGhostex", "message": "Update Ghostex on Mini." });
        assert!(older(read(426, link)));
        let off = read(403, json!({ "error": "agentAccessOff", "message": "Off." }));
        assert!(matches!(off, Some(Err(NoAnswer::Closed(_)))));
        let no = read(
            400,
            json!({ "error": "badRequest", "message": "Unknown tool" }),
        );
        assert_eq!(no, Some(Err(NoAnswer::Refused("Unknown tool".into()))));
        assert_eq!(read(502, json!({})), None);
    }

    #[test]
    fn a_computer_that_is_not_connected_gets_nothing() {
        let answer = own_call(
            "S999",
            "/api/outsideAppCall",
            json!({}),
            Duration::from_secs(1),
        );
        assert!(matches!(answer, Err(NoAnswer::Closed(_))));
    }
}
