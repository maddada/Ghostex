//! Errors where the service refused the request itself: a chat that is full, and a request it calls
//! invalid. The same request sent again is refused again.
//!
//! CDXC:AgentProviders 2026-12-30 WHY:
//! GitHub #3474: "Prompt is too long" read as a generic `agentError`, so recovery typed Continue into a full Claude chat 16 times in 13 hours. Codex's full-chat error took the same path. Both keep the `agentError` kind, which every installed client knows, and carry the reason here for the server's own decisions.
//! SEE-ALSO: server/src/accounts/refused_request.rs (what recovery does about each).

use super::input_rejected::{extract_json_error, has_http_status_token, is_non_input_error};
use super::*;

/// The title of every full-chat card.
pub(crate) const CHAT_FULL_TITLE: &str = "This chat is full";

/// The button on a full-chat card that compacts it and goes on (`restartAgent` lane).
pub const SESSION_CHAT_NOTICE_ACTION_COMPACT_FULL_CHAT: &str = "compactFullChat";

/// Why sending the same thing again can't work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusedRequest {
    /// The conversation no longer fits the model. Compacting can help.
    ChatFull,
    /// The conversation is full although it was just compacted.
    ChatFullAfterCompacting,
    /// The service called the request invalid.
    Invalid,
}

impl RefusedRequest {
    pub(crate) fn chat_full(self) -> bool {
        matches!(self, Self::ChatFull | Self::ChatFullAfterCompacting)
    }
}

/// Whether an agent's error says its service refused the request itself. `None` for everything
/// another try can get past (a busy service, a lost connection, a limit, a sign-in) and for an
/// error that says too little.
pub(crate) fn classify_refused_request(
    code: Option<&str>,
    message: &str,
) -> Option<RefusedRequest> {
    let code = code.unwrap_or_default().trim().to_ascii_lowercase();
    let text = message.trim().to_ascii_lowercase();
    if [401u16, 403, 429, 500, 502, 503, 504, 529]
        .iter()
        .any(|status| has_http_status_token(&text, *status))
    {
        return None;
    }
    let says = |phrases: &[&str]| phrases.iter().any(|phrase| text.contains(phrase));
    if code == "rapid_refill_breaker"
        || says(&[
            "this chat got long again right after compacting",
            // "Prompt is too long · compacted, but …"
            "compacted, but",
        ])
    {
        return Some(RefusedRequest::ChatFullAfterCompacting);
    }
    if matches!(
        code.as_str(),
        "blocking_limit"
            | "prompt_too_long"
            | "contextwindowexceeded"
            | "context_window_exceeded"
            | "context_length_exceeded"
    ) || says(&[
        // Claude Code, which adds " · automatic compaction failed: …" when it tried by itself.
        "prompt is too long",
        "context limit reached",
        "conversation too long",
        "this chat is full.",
        // Codex, and the API's own words it passes on.
        "ran out of room in the model's context window",
        "ran out of room in the model\u{2019}s context window",
        "exceeds the context window",
        "context_length_exceeded",
        "maximum context length",
    ]) {
        return Some(RefusedRequest::ChatFull);
    }
    let parsed = extract_json_error(message.trim());
    let tag = |value: Option<&String>| {
        value
            .map(|value| value.trim().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let (parsed_code, parsed_type, parsed_status_tag, parsed_status) =
        parsed.as_ref().map_or_else(Default::default, |error| {
            (
                tag(error.code.as_ref()),
                tag(error.error_type.as_ref()),
                tag(error.status_tag.as_ref()),
                error.status,
            )
        });
    if is_non_input_error(
        &code,
        &parsed_code,
        &parsed_type,
        &parsed_status_tag,
        parsed_status,
        &text,
    ) {
        return None;
    }
    (matches!(
        code.as_str(),
        "badrequest" | "bad_request" | "invalid_request" | "invalid_request_error"
    ) || parsed_status == Some(400)
        || text.contains("invalid_request_error")
        || [400u16, 413, 422]
            .iter()
            .any(|status| has_http_status_token(&text, *status)))
    .then_some(RefusedRequest::Invalid)
}

/// An error's words without what differs between two refusals of one request: numbers and the
/// service's own request ids.
pub(crate) fn refusal_words(message: &str) -> String {
    message
        .split(|ch: char| {
            ch.is_whitespace() || matches!(ch, '"' | '\'' | '(' | ')' | ',' | '{' | '}')
        })
        .filter(|word| !word.is_empty() && !word.starts_with("req_"))
        .map(|word| {
            word.chars()
                .filter(|ch| !ch.is_ascii_digit())
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(400)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_chat_and_a_refused_request_are_told_from_errors_that_pass() {
        use RefusedRequest::*;
        let cases: &[(Option<&str>, &str, Option<RefusedRequest>)] = &[
            (Some("invalid_request"), "Prompt is too long", Some(ChatFull)),
            (
                Some("invalid_request"),
                "Prompt is too long \u{b7} automatic compaction failed: overloaded",
                Some(ChatFull),
            ),
            (
                Some("invalid_request"),
                "Prompt is too long \u{b7} compacted, but the last message is still too big",
                Some(ChatFullAfterCompacting),
            ),
            (Some("prompt_too_long"), "anything", Some(ChatFull)),
            (Some("rapid_refill_breaker"), "anything", Some(ChatFullAfterCompacting)),
            (
                Some("contextWindowExceeded"),
                "Codex ran out of room in the model's context window. Start a new thread or clear earlier history before retrying.",
                Some(ChatFull),
            ),
            (
                Some("other"),
                r#"{"error":{"message":"Your input exceeds the context window of this model.","type":"invalid_request_error","param":"input","code":"context_length_exceeded"}}"#,
                Some(ChatFull),
            ),
            (
                Some("invalid_request"),
                "API Error: 400 messages.3.content.0: unexpected block",
                Some(Invalid),
            ),
            (Some("badRequest"), "Unsupported parameter: foo", Some(Invalid)),
            (
                None,
                r#"{"type":"error","status":400,"error":{"type":"invalid_request_error","message":"bad"}}"#,
                Some(Invalid),
            ),
            // What another try, another account or a sign-in gets past.
            (Some("server_error"), "API Error: 500 Internal server error", None),
            (Some("invalid_request"), "API Error: 529 Overloaded", None),
            (Some("invalid_request"), "Your credit balance is too low", None),
            (Some("rate_limit"), "You've hit your session limit", None),
            (None, "stream disconnected before completion", None),
            (
                Some("badRequest"),
                "no active upstream websocket for response.interrupt",
                None,
            ),
            // Says too little to call it a refusal.
            (None, "Claude API call failed.", None),
            (Some("model_error"), "Claude stopped: the model returned an error.", None),
        ];
        for (code, message, expected) in cases {
            assert_eq!(
                classify_refused_request(*code, message),
                *expected,
                "code={code:?} message={message}"
            );
        }
    }

    #[test]
    fn two_refusals_of_one_request_read_the_same() {
        let refusal = |tokens: &str, id: &str| {
            refusal_words(&format!(
                "API Error: 400 too many bytes: {tokens} > 1000 (request_id: \"{id}\")"
            ))
        };
        assert_eq!(refusal("1200", "req_01A"), refusal("1301", "req_9Zb"));
        assert_ne!(
            refusal("1200", "req_01A"),
            refusal_words("API Error: 400 tools.0: unknown field")
        );
    }
}
