//! What an MCP server asks the person through Claude (`elicitation`): a form, a page to open or a
//! plain yes or no, shown as the chat's question card and answered with the card's choices.
//!
//! CDXC:SessionChat 2026-12-27 WHY:
//! Claude Code sends the server's request as a control request and passes the answer
//! (`{action: accept|decline|cancel, content?}`) on to it unchecked (seen with 2.1.358), so the
//! answers are checked here: a required one missing, or words where a number belongs, brings the
//! card back with the reason. Until 2026-12-27 every such request was cancelled, and the person
//! never saw that a tool had asked. What the card can't show is declined, and the chat says so.
//! SEE-ALSO: acp/elicitation.rs (the form's fields), session_chat_opencode/forms.rs (OpenCode's
//! own forms, the same card).

use super::super::elicitation::{parse_elicitation_request, PendingElicitation};
use super::*;

/// The options of a page to open, and of a form without fields.
const FINISHED: usize = 0;

/// One request of an MCP server that the card can show.
#[derive(Clone, Debug)]
pub(super) enum ClaudeElicitation {
    Form(PendingElicitation),
    /// A page to open and finish at (`mode: "url"`), with the id its server announces it done by.
    Page {
        question: String,
        server: String,
        id: Option<String>,
    },
    /// A form without fields: the server only asks whether to go on.
    Confirm {
        question: String,
        server: String,
    },
}

fn text<'a>(request: &'a Value, key: &str) -> Option<&'a str> {
    request[key]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn server_name(request: &Value) -> String {
    text(request, "display_name")
        .or_else(|| text(request, "mcp_server_name"))
        .unwrap_or("A tool")
        .to_string()
}

impl ClaudeElicitation {
    /// `None` when the card can't show it.
    fn parse(request: &Value) -> Option<Self> {
        let server = server_name(request);
        let question = match text(request, "message") {
            Some(message) => format!("{server}: {message}"),
            None => format!("{server} needs your answer to go on."),
        };
        if text(request, "mode") == Some("url") {
            let url = text(request, "url")
                .filter(|url| url.starts_with("https://") || url.starts_with("http://"))?;
            return Some(Self::Page {
                question: format!("{question}\n{url}"),
                server,
                id: text(request, "elicitation_id").map(str::to_string),
            });
        }
        let schema = &request["requested_schema"];
        if schema["properties"]
            .as_object()
            .is_none_or(|fields| fields.is_empty())
        {
            return Some(Self::Confirm { question, server });
        }
        let mut form = parse_elicitation_request(&json!({
            "mode": text(request, "mode").unwrap_or("form"),
            "message": question,
            "requestedSchema": schema,
        }))?;
        form.take_listed_choices_only();
        Some(Self::Form(form))
    }

    pub(super) fn to_ghostex_prompt(&self, tool_use_id: Option<&str>) -> Value {
        let (question, server, options) = match self {
            Self::Form(form) => return form.to_ghostex_prompt(tool_use_id),
            Self::Page {
                question, server, ..
            } => (
                question,
                server,
                json!([
                    { "label": "Done", "description": "I finished on that page" },
                    { "label": "Cancel" },
                ]),
            ),
            Self::Confirm { question, server } => (
                question,
                server,
                json!([{ "label": "Accept" }, { "label": "Decline" }]),
            ),
        };
        json!({
            "kind": "question",
            "toolUseId": tool_use_id,
            "questions": [{
                "question": question,
                "header": server,
                "multiSelect": false,
                "allowCustom": false,
                "options": options,
            }],
        })
    }

    /// The card's `selections` as Claude's answer; `Err` says what is still needed.
    pub(super) fn answer(&self, selections: &[Value]) -> Result<Value, String> {
        let picked = selections
            .first()
            .and_then(|selection| selection["indices"].get(0))
            .and_then(Value::as_u64)
            .map(|index| index as usize);
        match self {
            Self::Form(form) => {
                form.check(selections)?;
                Ok(form.build_response(selections))
            }
            Self::Page { .. } => match picked {
                Some(FINISHED) => Ok(json!({ "action": "accept" })),
                Some(_) => Ok(cancelled()),
                None => Err("Open the page, then choose Done or Cancel.".to_string()),
            },
            Self::Confirm { .. } => match picked {
                Some(FINISHED) => Ok(json!({ "action": "accept", "content": {} })),
                Some(_) => Ok(json!({ "action": "decline" })),
                None => Err("Choose Accept or Decline.".to_string()),
            },
        }
    }
}

/// The answer to a request nobody answered: the server goes on without one.
pub(super) fn cancelled() -> Value {
    json!({ "action": "cancel" })
}

/// The chat's note that a request was declined, until the next one or until it is closed
/// (`dismiss_notice`).
#[derive(Clone, Debug)]
pub(super) struct DeclinedElicitation {
    server: String,
    asked: Option<String>,
    at: String,
}

impl DeclinedElicitation {
    /// The Native state's `notices` (session_chat_options/detection.rs `acp_terminal_notice`).
    pub(super) fn to_json(note: Option<&Self>) -> Value {
        json!(note
            .map(|note| json!({
                "severity": "warning",
                "title": "Couldn't show a question",
                "detail": format!(
                    "{} asked for something this chat can't show, so it was declined. If Claude needs the answer, send it as a message.",
                    note.server
                ),
                "details": note.asked,
                "detectedAt": note.at,
            }))
            .into_iter()
            .collect::<Vec<_>>())
    }
}

/// An MCP server's request arrived: the card asks it, or it is declined and the chat says so.
pub(super) fn on_request(
    transport: &ClaudeTransport,
    state: &Mutex<ClaudeState>,
    activity: &ClaudeActivityReporter,
    request_id: String,
    request: &Value,
) {
    let Some(elicitation) = ClaudeElicitation::parse(request) else {
        let _ = transport.control_respond_dialog(&request_id, json!({ "action": "decline" }));
        println!("\r\n[Claude Native] Declined a tool's question this chat can't show.");
        let _ = std::io::stdout().flush();
        state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .declined_elicitation = Some(DeclinedElicitation {
            server: server_name(request),
            asked: text(request, "message").map(str::to_string),
            at: now_iso_rfc3339(),
        });
        activity.sync();
        return;
    };
    println!("\r\n[Claude Native] A tool asks a question. Waiting for the answer.");
    let _ = std::io::stdout().flush();
    let pending = PendingClaudeRequest {
        tool_use_id: Some(format!("elicitation-{request_id}")),
        request_id,
        tool_name: "AskUserQuestion".to_string(),
        summary: text(request, "message").unwrap_or_default().to_string(),
        raw_input: Value::Null,
        reason: None,
        is_question: true,
        elicitation: Some(elicitation),
    };
    state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .pending_requests
        .push_back(pending);
    activity.sync();
}

/// The server says its page is finished (`elicitation_complete`): the card needs no Done.
pub(super) fn on_page_finished(
    transport: &ClaudeTransport,
    state: &Mutex<ClaudeState>,
    activity: &ClaudeActivityReporter,
    message: &Value,
) {
    let Some(finished) = text(message, "elicitation_id") else {
        return;
    };
    let request = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let position = s.pending_requests.iter().position(|request| {
            matches!(&request.elicitation, Some(ClaudeElicitation::Page { id: Some(id), .. }) if id == finished)
        });
        position.and_then(|position| s.pending_requests.remove(position))
    };
    if let Some(request) = request {
        let _ =
            transport.control_respond_dialog(&request.request_id, json!({ "action": "accept" }));
        activity.sync();
    }
}
