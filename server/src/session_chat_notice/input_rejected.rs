//! Notices for API errors that reject part of the chat's input (for example, an audio tool
//! result under ChatGPT subscription sharing, an audio clip that is too long, or an HTTP 400 bad
//! request).
//!
//! CDXC:AgentProviders 2026-12-28 WHY:
//! Codex stores tool results (including native `input_audio`) in its thread history and replays
//! them on every later message. When the upstream API rejects an input type with HTTP 400 (such
//! as OpenAI's `subscription_sharing_unsupported_capability`, `audio_input_unavailable`, or
//! `"The audio input is too long"`), Native chats used to fall through to generic `agentError`
//! ("Try sending again") and Terminal chats matched `unexpected status <DDD>` as `streamError`
//! ("Codex lost its connection"). Both hid the supported input types and started automatic retry
//! loops that hammered the same rejected history forever. A dedicated `inputRejected` kind keeps
//! manual input open (for Rewind or `/clear`), pauses queued follow-up messages, never auto-retries,
//! and surfaces the clean reason while keeping the full raw payload under Details.

use super::*;

/// The API rejected part of the chat's input; retrying the same history as-is will fail again.
pub const SESSION_CHAT_NOTICE_INPUT_REJECTED: &str = "inputRejected";

/// Maximum continuation lines read below a matched Terminal 400 line so wrapped JSON payloads stay
/// intact in Details and can be parsed cleanly.
const TERMINAL_400_CONTINUATION_LINES: usize = 8;

/// Maximum length of the verbatim Terminal 400 evidence kept under Details.
const TERMINAL_400_DETAILS_MAX_CHARS: usize = 1200;

/// Maximum length of the single human reason sentence shown in the card body.
const REASON_SENTENCE_MAX_CHARS: usize = 180;

/// Plain-words title and body for a rejected-input notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InputRejectedNotice {
    pub(crate) title: String,
    pub(crate) detail: String,
}

#[derive(Default)]
struct ExtractedApiError {
    message: Option<String>,
    code: Option<String>,
    error_type: Option<String>,
    param: Option<String>,
}

/// Classifies an agent API error when the upstream rejected an input type or content item.
/// Returns `None` for unrelated failures (network outages, rate limits, auth errors, server 5xx,
/// or Codex's `late_interrupt` websocket race).
pub(crate) fn classify_input_rejected_error(
    code: Option<&str>,
    message: &str,
    agent_label: &str,
) -> Option<InputRejectedNotice> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower_full = trimmed.to_ascii_lowercase();
    if lower_full.contains("no active upstream websocket for response.interrupt") {
        return None;
    }

    let parsed = extract_json_error(trimmed);
    let lower_code = compact_ascii_lower(code.unwrap_or_default());
    let parsed_code = parsed
        .as_ref()
        .and_then(|err| err.code.as_deref())
        .map(compact_ascii_lower)
        .unwrap_or_default();
    let parsed_type = parsed
        .as_ref()
        .and_then(|err| err.error_type.as_deref())
        .map(compact_ascii_lower)
        .unwrap_or_default();
    let parsed_param = parsed
        .as_ref()
        .and_then(|err| err.param.as_deref())
        .map(compact_ascii_lower)
        .unwrap_or_default();

    let is_subscription_sharing = parsed_code == "subscription_sharing_unsupported_capability"
        || lower_code == "subscription_sharing_unsupported_capability"
        || lower_full.contains("subscription_sharing_unsupported_capability")
        || lower_full.contains("subscription sharing supports")
        || lower_full.contains("chatgpt sharing supports");

    let is_audio_rejected = parsed_code == "audio_input_unavailable"
        || lower_code == "audio_input_unavailable"
        || lower_full.contains("audio_input_unavailable")
        || lower_full.contains("audio input is too long")
        || lower_full.contains("audio input is not available")
        || lower_full.contains("audio input is not supported")
        || lower_full.contains("does not support audio")
        || lower_full.contains("doesn't support audio")
        || lower_full.contains("unsupported input_audio")
        || (lower_full.contains("input_audio")
            && (lower_full.contains("unsupported")
                || lower_full.contains("not supported")
                || lower_full.contains("invalid")
                || lower_full.contains("too long")));

    let is_bad_request = matches!(lower_code.as_str(), "badrequest" | "bad_request")
        || parsed_type == "invalid_request_error"
        || lower_full.contains("invalid_request_error")
        || lower_full.contains("status 400");

    let is_unsupported_input = lower_full.contains("remove unsupported content")
        || (parsed_param == "input" && is_bad_request)
        || (lower_full.contains("unsupported content") && is_bad_request);

    if !is_subscription_sharing && !is_audio_rejected && !is_unsupported_input {
        return None;
    }

    let human_source = parsed
        .as_ref()
        .and_then(|err| err.message.as_deref())
        .unwrap_or(trimmed);
    let reason = clean_reason_sentence(human_source).unwrap_or_else(|| {
        if is_subscription_sharing {
            "ChatGPT subscription sharing only accepts text, images, and files.".to_string()
        } else {
            "This chat sent an input type the model can't accept.".to_string()
        }
    });

    Some(InputRejectedNotice {
        title: format!("{agent_label} rejected an input"),
        detail: format!(
            "{reason} Rewind the last message to drop it, or send /clear to start fresh."
        ),
    })
}

/// Refines a Terminal Codex HTTP 400 rule match: gathers immediate wrapped continuation lines so
/// Details keeps the full error text (not a 240-char single-line cut), and upgrades the card title
/// and detail when the payload names a rejected input type.
pub(super) fn refine_terminal_400_notice(
    screen: &NoticeScreen,
    needle: Option<&str>,
    mut notice: SessionChatTerminalNotice,
) -> SessionChatTerminalNotice {
    let Some(lines) = matched_400_lines(screen, needle) else {
        return notice;
    };
    let joined_space = lines.join(" ");
    let full_details = cap_chars_from_start(&lines.join("\n"), TERMINAL_400_DETAILS_MAX_CHARS);
    if !full_details.is_empty() {
        notice = notice.with_details(Some(full_details));
    }
    if let Some(rejected) = classify_input_rejected_error(None, &joined_space, "Codex") {
        notice.title = rejected.title;
        notice = notice.with_detail(rejected.detail);
    }
    notice
}

fn matched_400_lines(screen: &NoticeScreen, needle: Option<&str>) -> Option<Vec<String>> {
    let needle = needle?;
    let index = screen
        .folded
        .iter()
        .rposition(|line| line.contains(needle))?;
    let first = screen.display.get(index)?.trim();
    if first.is_empty() {
        return None;
    }
    let mut lines = vec![first.to_string()];
    for line in screen
        .display
        .iter()
        .skip(index + 1)
        .take(TERMINAL_400_CONTINUATION_LINES)
    {
        let trimmed = line.trim();
        if is_terminal_400_stop_line(trimmed) {
            break;
        }
        lines.push(trimmed.to_string());
    }
    Some(lines)
}

fn is_terminal_400_stop_line(trimmed: &str) -> bool {
    trimmed.is_empty()
        || is_decoration_line(trimmed)
        || trimmed.starts_with('›')
        || trimmed.starts_with('❯')
        || trimmed.starts_with('•')
        || trimmed.starts_with('●')
        || trimmed.starts_with('■')
        || trimmed.starts_with('⏺')
        || trimmed.starts_with("? for ")
}

fn compact_ascii_lower(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_whitespace())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

/// Scans `text` for the first valid JSON object carrying OpenAI/API error metadata (`error.message`,
/// `error.code`, `error.type`, `error.param`, or top-level equivalents).
fn extract_json_error(text: &str) -> Option<ExtractedApiError> {
    for (start, _) in text.match_indices('{').take(8) {
        let Some(end) = balanced_json_object_end(&text[start..]) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text[start..start + end]) else {
            continue;
        };
        let obj = value
            .get("error")
            .and_then(Value::as_object)
            .or_else(|| value.as_object());
        let Some(obj) = obj else {
            continue;
        };
        let message = obj
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let code = obj
            .get("code")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let error_type = obj
            .get("type")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let param = obj
            .get("param")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if message.is_some() || code.is_some() || error_type.is_some() || param.is_some() {
            return Some(ExtractedApiError {
                message,
                code,
                error_type,
                param,
            });
        }
    }
    None
}

fn balanced_json_object_end(slice: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escape = false;
    for (idx, ch) in slice.char_indices() {
        if in_string {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(idx + ch.len_utf8());
                }
            }
            _ => {}
        }
    }
    None
}

fn clean_reason_sentence(raw: &str) -> Option<String> {
    let mut text = raw.trim();
    text = text.trim_start_matches(['■', '●', '•', '⚠', ' ']);
    if let Some(rest) = strip_status_prefix(text) {
        text = rest.trim();
    }
    if text.is_empty() || text.starts_with('{') {
        return None;
    }
    let safe = crate::session_chat_send_failure::displayable_reason(text);
    let safe = safe.trim();
    if safe.is_empty() || safe.starts_with('{') {
        return None;
    }
    let first = match safe.find(". ") {
        Some(end) if end >= 12 => &safe[..=end],
        _ => safe,
    };
    let mut sentence = first.trim().to_string();
    if sentence.chars().count() > REASON_SENTENCE_MAX_CHARS {
        sentence = sentence
            .chars()
            .take(REASON_SENTENCE_MAX_CHARS - 1)
            .collect();
        sentence.push('…');
    } else if !sentence.ends_with(['.', '!', '?', '…']) {
        sentence.push('.');
    }
    Some(sentence)
}

fn strip_status_prefix(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    for prefix in ["unexpected status ", "error: ", "api error: "] {
        if lower.starts_with(prefix) {
            if let Some((_, rest)) = text.split_once(':') {
                return Some(rest);
            }
        }
    }
    None
}

fn cap_chars_from_start(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max_chars - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUBSCRIPTION_SHARING_JSON: &str = r#"{"error":{"message":"User subscription sharing supports text, image, and file input. Remove unsupported content or use an API key instead.","type":"invalid_request_error","param":"input","code":"subscription_sharing_unsupported_capability"}}"#;

    #[test]
    fn classifies_subscription_sharing_json_and_preserves_supported_inputs() {
        let notice =
            classify_input_rejected_error(Some("badRequest"), SUBSCRIPTION_SHARING_JSON, "Codex")
                .expect("subscription sharing rejection should classify");
        assert_eq!(notice.title, "Codex rejected an input");
        assert!(
            notice
                .detail
                .contains("User subscription sharing supports text, image, and file input."),
            "detail should name supported input types: {}",
            notice.detail
        );
        assert!(notice.detail.contains("Rewind"));
        assert!(notice.detail.contains("/clear"));
        assert!(!notice.detail.contains('\u{2014}'));
    }

    #[test]
    fn classifies_wrapped_status_and_plain_audio_rejections() {
        let too_long = classify_input_rejected_error(
            Some("badRequest"),
            "The audio input is too long. Please remove or replace the affected audio attachment and try again.",
            "Codex",
        )
        .expect("too-long audio should classify");
        assert_eq!(
            too_long.detail,
            "The audio input is too long. Rewind the last message to drop it, or send /clear to start fresh."
        );

        let unavailable = classify_input_rejected_error(
            None,
            r#"{"type":"error","status":400,"error":{"message":"Audio input is not available.","type":"invalid_request_error","code":"audio_input_unavailable"}}"#,
            "Codex",
        )
        .expect("audio_input_unavailable should classify");
        assert_eq!(
            unavailable.detail,
            "Audio input is not available. Rewind the last message to drop it, or send /clear to start fresh."
        );

        let plain_sharing = classify_input_rejected_error(
            None,
            "ChatGPT sharing supports text, images, and files. Remove unsupported content.",
            "Codex",
        )
        .expect("plain sharing text should classify");
        assert!(plain_sharing
            .detail
            .contains("ChatGPT sharing supports text, images, and files."));

        let param_input = classify_input_rejected_error(
            Some("badRequest"),
            r#"{"error":{"message":"Invalid input item in conversation history.","type":"invalid_request_error","param":"input"}}"#,
            "Codex",
        )
        .expect("invalid_request_error on input param should classify");
        assert!(param_input
            .detail
            .contains("Invalid input item in conversation history."));
    }

    #[test]
    fn ignores_unrelated_errors_and_late_interrupt() {
        assert!(classify_input_rejected_error(
            Some("other"),
            r#"{"type":"error","status":400,"error":{"type":"invalid_request_error","message":"no active upstream websocket for response.interrupt"}}"#,
            "Codex",
        )
        .is_none());
        assert!(classify_input_rejected_error(
            Some("serverOverloaded"),
            "Selected model is at capacity",
            "Codex",
        )
        .is_none());
        assert!(classify_input_rejected_error(
            Some("other"),
            "Something went wrong while contacting the server.",
            "Codex",
        )
        .is_none());
    }

    #[test]
    fn terminal_codex_400_is_input_rejected_not_stream_error_and_not_retryable() {
        let wrapped_screen = "\
■ unexpected status 400 Bad Request: {\"error\":{\"message\":\"User subscription
  sharing supports text, image, and file input. Remove unsupported content or
  use an API key instead.\",\"type\":\"invalid_request_error\",\"param\":\"input\",\"co
  de\":\"subscription_sharing_unsupported_capability\"}}
› ";
        let notice = classify_session_chat_terminal_notice(Some("codex"), wrapped_screen)
            .expect("terminal 400 should emit notice");
        assert_eq!(notice.kind, SESSION_CHAT_NOTICE_INPUT_REJECTED);
        assert_eq!(notice.title, "Codex rejected an input");
        assert!(
            notice
                .detail
                .as_deref()
                .unwrap_or_default()
                .contains("User subscription sharing supports text, image, and file input."),
            "detail was: {:?}",
            notice.detail
        );
        let details = notice.details.as_deref().unwrap_or_default();
        assert!(
            details.contains("use an API key instead."),
            "details should keep wrapped lines whole: {details}"
        );
        assert!(!notice.blocks_input());
        assert!(notice.blocks_queued_delivery());
        assert!(!crate::accounts::recovery::retryable(&notice));
    }

    #[test]
    fn terminal_codex_generic_400_never_triggers_stream_error_retry_while_502_still_does() {
        let generic_400 = "■ unexpected status 400 Bad Request: malformed request body\n› ";
        let notice_400 = classify_session_chat_terminal_notice(Some("codex"), generic_400)
            .expect("generic 400 should emit notice");
        assert_eq!(notice_400.kind, SESSION_CHAT_NOTICE_INPUT_REJECTED);
        assert_eq!(notice_400.title, "Codex rejected the request");
        assert!(!crate::accounts::recovery::retryable(&notice_400));

        let last_400 = "■ exceeded retry limit, last status: 400 Bad Request\n› ";
        let notice_last_400 = classify_session_chat_terminal_notice(Some("codex"), last_400)
            .expect("last status 400 should emit notice");
        assert_eq!(notice_last_400.kind, SESSION_CHAT_NOTICE_INPUT_REJECTED);
        assert!(!crate::accounts::recovery::retryable(&notice_last_400));

        let err_502 = "■ unexpected status 502 Bad Gateway\n› ";
        let notice_502 = classify_session_chat_terminal_notice(Some("codex"), err_502)
            .expect("502 should still emit streamError");
        assert_eq!(notice_502.kind, SESSION_CHAT_NOTICE_STREAM_ERROR);
        assert!(crate::accounts::recovery::retryable(&notice_502));
    }
}
