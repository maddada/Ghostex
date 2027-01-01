use super::{error, form_prompt, invalidate, safe_id, snapshot, Client, Snapshot};
use crate::{domain::DomainStateError, session_chat::*};
use serde_json::{json, Map, Value};

pub(crate) fn interactive_prompt(snapshot: &Snapshot) -> Option<SessionChatInteractivePrompt> {
    if let Some(permission) = snapshot.permissions.first() {
        return Some(approval_prompt(permission));
    }
    form_prompt(snapshot.forms.first()?)
}

/// The card for one OpenCode approval request (a `/permission` row, or a `permission.asked`
/// event, which carries the same fields).
pub(crate) fn approval_prompt(permission: &Value) -> SessionChatInteractivePrompt {
    let resources = permission["resources"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    // Its start and its end around a count of what is left out, as every approval summary is cut
    // (session_chat_approval_cut.rs): a megabyte of resources made a card too big to draw.
    let (summary, cut) = crate::session_chat_approval_cut::head_and_tail_chars_cut(
        &resources,
        crate::session_chat_interactive::APPROVAL_SUMMARY_MAX_CHARS,
        "\n",
    );
    SessionChatInteractivePrompt::Approval {
        tool: permission["action"]
            .as_str()
            .unwrap_or("OpenCode permission")
            .into(),
        summary: Some(summary),
        tool_use_id: permission["id"].as_str().map(str::to_string),
        reason: None,
        summary_cut_at: cut.map(|cut| cut.at),
        summary_omitted_chars: cut.map(|cut| cut.omitted),
        why: None,
        note: None,
        plain: None,
    }
}

pub(crate) fn answer(id: &str, params: &Map<String, Value>) -> Result<(), DomainStateError> {
    invalidate(id);
    let current = snapshot(id)?;
    // An answer bound to its question (`questionBind`) names one reason whenever that question no
    // longer waits, also when it went away after question_binding.rs checked it.
    let bound = crate::session_chat_send::is_bound(params);
    let changed = |message: &str| match bound {
        true => crate::session_chat_send::prompt_changed(),
        false => error(message),
    };
    let prompt = interactive_prompt(&current)
        .ok_or_else(|| changed("OpenCode isn't waiting for this answer any more."))?;
    if let Some(expected) = params.get("toolUseId").and_then(Value::as_str) {
        if prompt.tool_use_id() != Some(expected) {
            return Err(changed(
                "The OpenCode question has changed. Read it again before answering.",
            ));
        }
    }
    let request_id = prompt
        .tool_use_id()
        .filter(|id| safe_id(id))
        .ok_or_else(|| error("Invalid OpenCode prompt ID."))?
        .to_string();
    let client = Client::discover()?;
    match prompt {
        SessionChatInteractivePrompt::Approval { .. } => {
            if params.get("kind").and_then(Value::as_str) != Some("approval") {
                return Err(error("OpenCode is waiting for a permission decision."));
            }
            let decision = match params
                .get("approvalSend")
                .and_then(Value::as_str)
                .unwrap_or("")
            {
                "1" | "y" | "y\r" | "once" => "once",
                "2" | "always" => "always",
                "" | "n" | "n\r" | "\u{1b}" | "reject" => "reject",
                _ => return Err(error("Unknown OpenCode permission decision.")),
            };
            client.session(
                id,
                &format!("/permission/{request_id}/reply"),
                "POST",
                Some(json!({"decision":decision})),
            )?;
        }
        SessionChatInteractivePrompt::Question { .. } => {
            if params.get("kind").and_then(Value::as_str) != Some("question") {
                return Err(error("OpenCode is waiting for a question answer."));
            }
            let selections: Vec<SessionChatQuestionSelection> =
                serde_json::from_value(params.get("selections").cloned().unwrap_or(Value::Null))
                    .map_err(|_| error("Invalid question selections."))?;
            let reply = super::form_reply(&current.forms[0], &selections).map_err(error)?;
            let sent = match reply {
                super::FormReply::Answer(body) => client.try_request(
                    "POST",
                    &format!("/api/session/{id}/form/{request_id}/reply"),
                    Some(body),
                ),
                super::FormReply::Cancel => client.try_request(
                    "DELETE",
                    &format!("/api/session/{id}/form/{request_id}"),
                    None,
                ),
            };
            if let Err(failure) = sent {
                // Only a 4xx says the answer was not taken; after any other failure it may have been.
                let refused = failure.status.is_some_and(|s| (400..500).contains(&s));
                if bound && refused && !form_may_wait(&client, id, &request_id) {
                    return Err(crate::session_chat_send::prompt_changed());
                }
                return Err(failure.error);
            }
        }
    }
    invalidate(id);
    Ok(())
}

/// Whether OpenCode still lists form `form_id` as waiting; a read that fails counts as yes.
fn form_may_wait(client: &Client, id: &str, form_id: &str) -> bool {
    client
        .session(id, "/form", "GET", None)
        .ok()
        .and_then(|waiting| {
            let forms = waiting["data"].as_array()?;
            Some(forms.iter().any(|form| form["id"] == form_id))
        })
        .unwrap_or(true)
}

pub(crate) fn interrupt(id: &str, prompt_id: Option<&str>) -> Result<(), DomainStateError> {
    let client = Client::discover()?;
    if let Some(prompt_id) = prompt_id {
        invalidate(id);
        let current = snapshot(id)?;
        if !safe_id(prompt_id) || !current.forms.iter().any(|form| form["id"] == prompt_id) {
            return Err(error(
                "The OpenCode question has changed. Read it again before cancelling.",
            ));
        }
        client.session(id, &format!("/form/{prompt_id}"), "DELETE", None)?;
    } else {
        client.session(id, "/interrupt", "POST", None)?;
        stop_session_shells_with_client(&client, id)?;
    }
    invalidate(id);
    Ok(())
}

/// Stops any running shells belonging to OpenCode conversation `id` (both `!` shell messages and
/// tool-started background shells in `/api/shell`).
pub(crate) fn stop_session_shells(id: &str) -> Result<(), DomainStateError> {
    if !safe_id(id) {
        return Err(error("Invalid OpenCode session ID."));
    }
    let client = Client::discover()?;
    stop_session_shells_with_client(&client, id)?;
    invalidate(id);
    Ok(())
}

fn stop_session_shells_with_client(client: &Client, id: &str) -> Result<(), DomainStateError> {
    // A shell belongs to the session's project folder, and the service ends it only when the
    // delete names that folder (client.rs `request_in`); without it the delete answered 204 and
    // the shell kept running.
    let directory = client.session(id, "", "GET", None)?["data"]["location"]["directory"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| error("OpenCode didn't say where this session runs."))?;
    let mut shell_ids: Vec<String> = Vec::new();
    for message in client.messages(id)? {
        if message["type"] == "shell" && message["status"] == "running" {
            if let Some(shell) = message["shellID"].as_str().filter(|id| safe_id(id)) {
                if !shell_ids.iter().any(|existing| existing == shell) {
                    shell_ids.push(shell.to_string());
                }
            }
        }
    }
    if let Ok(shells) = client.request_in("GET", "/api/shell", &directory) {
        for shell in shells["data"].as_array().into_iter().flatten() {
            if shell.pointer("/metadata/sessionID").and_then(Value::as_str) == Some(id)
                && shell["status"] == "running"
            {
                if let Some(shell_id) = shell["id"].as_str().filter(|shell_id| safe_id(shell_id)) {
                    if !shell_ids.iter().any(|existing| existing == shell_id) {
                        shell_ids.push(shell_id.to_string());
                    }
                }
            }
        }
    }
    for shell in shell_ids {
        client.request_in("DELETE", &format!("/api/shell/{shell}"), &directory)?;
    }
    Ok(())
}
