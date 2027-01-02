//! Notices for API errors that reject part of the chat's input (for example, an audio tool
//! result under ChatGPT subscription sharing, an audio clip that is too long, or an unsupported
//! input modality).
//!
//! CDXC:AgentProviders 2026-12-28 WHY:
//! Codex stores tool results (including native `input_audio`) in its thread history and replays
//! them on every later message. When the upstream API rejects an input type with HTTP 400 (such
//! as OpenAI's `subscription_sharing_unsupported_capability`, `audio_input_unavailable`, or
//! `"The audio input is too long"`), Native chats used to fall through to generic `agentError`
//! ("Try sending again") and Terminal chats matched `unexpected status <DDD>` as `streamError`
//! ("Codex lost its connection"). Both hid the supported input types and started automatic retry
//! loops that hammered the same rejected history forever. A dedicated `inputRejected` kind keeps
//! manual input open (for Rewind or `/clear`), stops queued follow-ups from firing into the bad
//! history, never auto-retries, and surfaces the clean reason while keeping the full raw payload
//! under Details.
//!
//! Guard invariant: any passing/transient or retryable failure (usage/rate/quota limit, network
//! or DNS outage, stream disconnect, server busy/overloaded/5xx, auth/OAuth error, context-window
//! overflow, or Codex's `late_interrupt` websocket race) MUST return `None` here so it keeps its
//! normal retry or account-switch path (a full chat: refused_request.rs).

use super::*;

/// The API rejected part of the chat's input; retrying the same history as-is will fail again.
pub const SESSION_CHAT_NOTICE_INPUT_REJECTED: &str = "inputRejected";

/// One-click Rewind button id on an `inputRejected` notice card (`restartAgent` lane).
pub const SESSION_CHAT_NOTICE_ACTION_REWIND_LAST_MESSAGE: &str = "rewindLastMessage";

/// Whether a chat's agent family supports rewinding the last message from an `inputRejected` card.
pub(crate) fn family_supports_input_rejected_rewind(family: &str) -> bool {
    matches!(
        family,
        "codex" | "claude" | "openclaude" | "opencode" | "pi"
    )
}

/// Maximum continuation lines read below a matched Terminal 400 banner line so wrapped JSON
/// payloads stay intact in Details and can be parsed cleanly.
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
pub(super) struct ExtractedApiError {
    pub(super) status: Option<u16>,
    pub(super) status_tag: Option<String>,
    message: Option<String>,
    pub(super) code: Option<String>,
    pub(super) error_type: Option<String>,
    param: Option<String>,
}

/// Classifies an agent API error when the upstream specifically rejected an input type or content
/// item. Returns `None` for any passing/transient, rate-limit, network, server-busy/5xx, auth,
/// context-window, or generic error so retries and account switching are never suppressed.
pub(crate) fn classify_input_rejected_error(
    code: Option<&str>,
    message: &str,
    family: &str,
    agent_label: &str,
) -> Option<InputRejectedNotice> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = extract_json_error(trimmed);
    classify_with_parsed(code, trimmed, parsed.as_ref(), family, agent_label)
}

fn classify_with_parsed(
    code: Option<&str>,
    trimmed: &str,
    parsed: Option<&ExtractedApiError>,
    family: &str,
    agent_label: &str,
) -> Option<InputRejectedNotice> {
    let lower_full = trimmed.to_ascii_lowercase();
    let compact_full = compact_ascii_lower(trimmed);
    let lower_code = compact_ascii_lower(code.unwrap_or_default());
    let parsed_code = parsed
        .and_then(|err| err.code.as_deref())
        .map(compact_ascii_lower)
        .unwrap_or_default();
    let parsed_type = parsed
        .and_then(|err| err.error_type.as_deref())
        .map(compact_ascii_lower)
        .unwrap_or_default();
    let parsed_param = parsed
        .and_then(|err| err.param.as_deref())
        .map(compact_ascii_lower)
        .unwrap_or_default();
    let parsed_status = parsed.and_then(|err| err.status);
    let parsed_status_tag = parsed
        .and_then(|err| err.status_tag.as_deref())
        .map(compact_ascii_lower)
        .unwrap_or_default();

    // Negative guard: never capture any transient, limit, network, 5xx, auth, or context-window
    // error as `inputRejected`, even if its text mentions audio or input.
    if is_non_input_error(
        &lower_code,
        &parsed_code,
        &parsed_type,
        &parsed_status_tag,
        parsed_status,
        &lower_full,
    ) {
        return None;
    }

    let is_bad_request = parsed_status == Some(400)
        || matches!(lower_code.as_str(), "badrequest" | "bad_request")
        || parsed_type == "invalid_request_error"
        || lower_full.contains("invalid_request_error")
        || has_http_status_token(&lower_full, 400);

    let human_source = parsed
        .and_then(|err| err.message.as_deref())
        .unwrap_or(trimmed);
    let lower_msg = human_source.to_ascii_lowercase();

    let is_subscription_sharing = parsed_code == "subscription_sharing_unsupported_capability"
        || lower_code == "subscription_sharing_unsupported_capability"
        || compact_full.contains("subscription_sharing_unsupported_capability")
        || lower_full.contains("user subscription sharing supports")
        || lower_full.contains("chatgpt sharing supports");

    let is_audio_rejected = parsed_code == "audio_input_unavailable"
        || lower_code == "audio_input_unavailable"
        || compact_full.contains("audio_input_unavailable")
        || lower_full.contains("the audio input is too long")
        || (is_bad_request
            && (lower_full.contains("audio input is too long")
                || lower_full.contains("audio input is not available")
                || lower_full.contains("audio input is not supported")
                || lower_full.contains("does not support audio")
                || lower_full.contains("doesn't support audio")
                || lower_full.contains("unsupported input_audio")
                || (lower_full.contains("input_audio")
                    && (lower_full.contains("unsupported")
                        || lower_full.contains("not supported")
                        || lower_full.contains("too long")))));

    let is_unsupported_input = is_bad_request
        && (lower_full.contains("remove unsupported content")
            || lower_full.contains("unsupported content")
            || (parsed_param == "input"
                && (lower_msg.contains("unsupported")
                    || lower_msg.contains("not supported")
                    || lower_msg.contains("audio")
                    || lower_msg.contains("modality")
                    || lower_msg.contains("media type")
                    || lower_msg.contains("mime type"))));

    if !is_subscription_sharing && !is_audio_rejected && !is_unsupported_input {
        return None;
    }

    let reason = clean_reason_sentence(human_source).unwrap_or_else(|| {
        if is_subscription_sharing {
            "ChatGPT subscription sharing only accepts text, images, and files.".to_string()
        } else {
            "This chat sent an input type the model can't accept.".to_string()
        }
    });

    Some(InputRejectedNotice {
        title: format!("{agent_label} rejected an input"),
        detail: format!("{reason} {}", recovery_action_sentence(family)),
    })
}

fn recovery_action_sentence(family: &str) -> &'static str {
    match family {
        "codex" | "claude" | "openclaude" => {
            "Rewind the last message to drop it, or send /clear to start fresh."
        }
        "opencode" | "pi" => "Rewind the last message to drop it, or start a new chat.",
        _ => "Start a new chat without that input.",
    }
}

/// Returns `true` when any code, HTTP status, or phrase indicates a transient, server-busy,
/// network, rate-limit, auth/OAuth, context-window, or `late_interrupt` failure that must stay on
/// its normal retry/account-switch path instead of `inputRejected`.
pub(super) fn is_non_input_error(
    lower_code: &str,
    parsed_code: &str,
    parsed_type: &str,
    parsed_status_tag: &str,
    parsed_status: Option<u16>,
    lower_full: &str,
) -> bool {
    if parsed_status.is_some_and(|status| status != 400) {
        return true;
    }

    const NON_INPUT_CODES: &[&str] = &[
        "server_error",
        "servererror",
        "api_error",
        "serveroverloaded",
        "server_overloaded",
        "internalservererror",
        "internal_server_error",
        "internal",
        "httpconnectionfailed",
        "http_connection_failed",
        "responsestreamdisconnected",
        "response_stream_disconnected",
        "responsestreamconnectionfailed",
        "response_stream_connection_failed",
        "ratelimit",
        "rate_limit",
        "rate_limit_exceeded",
        "usagelimit",
        "usage_limit",
        "usagelimitexceeded",
        "usage_limit_exceeded",
        "quotaexceeded",
        "quota_exceeded",
        "insufficient_quota",
        "billing_hard_limit_reached",
        "resource_exhausted",
        "toomanyrequests",
        "too_many_requests",
        "unauthorized",
        "authentication_failed",
        "invalid_grant",
        "refresh_token_reused",
        "token_expired",
        "contextwindowexceeded",
        "context_window_exceeded",
        "context_length_exceeded",
        "timeout",
        "timed_out",
        "deadline_exceeded",
        "service_unavailable",
        "unavailable",
        "bad_gateway",
        "gateway_timeout",
        "overloaded",
        "overloaded_error",
    ];
    if [lower_code, parsed_code, parsed_type, parsed_status_tag]
        .iter()
        .any(|tag| !tag.is_empty() && NON_INPUT_CODES.contains(tag))
    {
        return true;
    }

    // Any non-400 HTTP error status (401, 403, 429, 500, 502, 503, 504, 529) in the error text.
    if [401u16, 403, 429, 500, 502, 503, 504, 529]
        .iter()
        .any(|status| has_http_status_token(lower_full, *status))
    {
        return true;
    }

    const NON_INPUT_PHRASES: &[&str] = &[
        "no active upstream websocket for response.interrupt",
        "rate limit",
        "too many requests",
        "quota",
        "usage limit",
        "spend cap",
        "out of credits",
        "credit balance",
        "overloaded",
        "at capacity",
        "high demand",
        "bad gateway",
        "service unavailable",
        "gateway timeout",
        "internal server error",
        "stream disconnected",
        "connection refused",
        "connection reset",
        "connection lost",
        "connection closed",
        "request timed out",
        "timed out",
        "econnrefused",
        "econnreset",
        "etimedout",
        "eai_again",
        "getaddrinfo",
        "enotfound",
        "enetunreach",
        "ehostunreach",
        "invalid_grant",
        "refresh_token_reused",
        "access token",
        "login expired",
        "unauthorized",
        "not authenticated",
        "context_length_exceeded",
        "context window",
        "maximum context length",
        "previous_response_id",
    ];
    NON_INPUT_PHRASES
        .iter()
        .any(|phrase| lower_full.contains(phrase))
}

/// Checks whether `lower_text` contains an HTTP status phrase naming `status` with exact token
/// boundaries (so `"status 4000"` or `"status 400ms"` never matches `400`).
pub(super) fn has_http_status_token(lower_text: &str, status: u16) -> bool {
    let digits = status.to_string();
    let bytes = lower_text.as_bytes();
    for (at, _) in lower_text.match_indices(&digits) {
        let before_ok = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
        let after = at + digits.len();
        let after_ok = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
        if !before_ok || !after_ok {
            continue;
        }
        let prefix_raw = lower_text[..at].trim_end();
        let prefix = prefix_raw
            .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | '"' | '\''));
        let suffix = lower_text[after..].trim_start();
        let preceded_by_http_marker = prefix.ends_with("status")
            || prefix.ends_with("http")
            || prefix.ends_with("http/1.0")
            || prefix.ends_with("http/1.1")
            || prefix.ends_with("http/2")
            || prefix.ends_with("http/2.0")
            || prefix.ends_with("http/3")
            || prefix.ends_with("error")
            || prefix.ends_with("code")
            || prefix_raw.is_empty();
        let followed_by_reason = matches!(
            status,
            400 if suffix.starts_with("bad request")
        ) || matches!(
            status,
            401 if suffix.starts_with("unauthorized")
        ) || matches!(
            status,
            403 if suffix.starts_with("forbidden")
        ) || matches!(
            status,
            429 if suffix.starts_with("too many")
        ) || matches!(
            status,
            500 if suffix.starts_with("internal server")
        ) || matches!(
            status,
            502 if suffix.starts_with("bad gateway")
        ) || matches!(
            status,
            503 if suffix.starts_with("service unavailable")
        ) || matches!(
            status,
            504 if suffix.starts_with("gateway timeout")
        );
        if preceded_by_http_marker || followed_by_reason {
            return true;
        }
    }
    false
}

/// Upgrades a Terminal Codex `streamError` notice to `inputRejected` ONLY when:
/// 1. The newest (bottom-most) Codex error banner in the 15-line banner window is a `■`-framed
///    `unexpected status 400` line (never unframed scrollback/prose/composer text, and never
///    shadowing a newer 5xx/disconnect/overloaded/rate-limit banner below it), AND
/// 2. Its full unwrapped payload positively matches [`classify_input_rejected_error`].
///
/// Otherwise returns `notice` unchanged so every passing/retryable error keeps its existing path.
pub(super) fn maybe_upgrade_codex_stream_to_input_rejected(
    screen: &NoticeScreen,
    stream_rule: &NoticeRule,
    mut notice: SessionChatTerminalNotice,
) -> SessionChatTerminalNotice {
    let start = screen.folded.len().saturating_sub(NOTICE_BANNER_SCAN_LINES);
    let Some(rel_400) = (start..screen.folded.len()).rev().find(|&idx| {
        screen
            .display
            .get(idx)
            .is_some_and(|line| line.trim_start().starts_with('■'))
            && has_http_status_token(&screen.folded[idx].to_ascii_lowercase(), 400)
            && screen.folded[idx]
                .to_ascii_lowercase()
                .contains("unexpected status")
    }) else {
        return notice;
    };

    let (lines, next_row) = collect_banner_block(screen, rel_400);
    // If ANY stream-error banner appears below this 400 block (for example 502, stream
    // disconnected, at capacity, high demand, timeout, or rate limit exceeded), that newer error
    // owns the notice and must stay retryable `streamError`.
    if next_row < screen.folded.len() {
        let after = screen.folded[next_row..].join(" ");
        if stream_rule
            .signatures
            .iter()
            .any(|sig| matches_parts(&after, sig.parts))
        {
            return notice;
        }
    }

    let Some(rejected) = classify_wrapped_codex_lines(&lines) else {
        return notice;
    };

    notice.kind = SESSION_CHAT_NOTICE_INPUT_REJECTED.to_string();
    notice.severity = SessionChatTerminalNoticeSeverity::Error;
    notice.title = rejected.title;
    notice = notice.with_detail(rejected.detail);
    let mut actions = vec![SessionChatTerminalNoticeAction::rewind_last_message()];
    actions.extend(
        notice
            .actions
            .into_iter()
            .filter(|action| action.kind == SessionChatTerminalNoticeActionKind::SwitchToTerminal),
    );
    notice.actions = actions;
    let full_details = cap_chars_from_start(&lines.join("\n"), TERMINAL_400_DETAILS_MAX_CHARS);
    if !full_details.is_empty() {
        notice = notice.with_details(Some(full_details));
    }
    notice
}

/// Parses a wrapped Terminal Codex 400 banner block: reads English prose from space-joined lines
/// while mending wrapped JSON tokens (`"co\n de"`, `"subscription_sharing_\n unsupported_capability"`)
/// via a zero-space pass so structured error codes survive any terminal width.
fn classify_wrapped_codex_lines(lines: &[String]) -> Option<InputRejectedNotice> {
    let joined_space = lines.join(" ");
    let joined_tight = lines.join("");
    let parsed_space = extract_json_error(&joined_space);
    let parsed_tight = extract_json_error(&joined_tight);
    let merged = match (parsed_space, parsed_tight) {
        (Some(mut space), Some(tight)) => {
            if space.status.is_none() {
                space.status = tight.status;
            }
            if space.status_tag.is_none()
                || space
                    .status_tag
                    .as_deref()
                    .is_some_and(|t| t.chars().any(char::is_whitespace))
            {
                space.status_tag = tight.status_tag.or(space.status_tag);
            }
            if space.code.is_none()
                || space
                    .code
                    .as_deref()
                    .is_some_and(|c| c.chars().any(char::is_whitespace))
            {
                space.code = tight.code.or(space.code);
            }
            if space.error_type.is_none()
                || space
                    .error_type
                    .as_deref()
                    .is_some_and(|t| t.chars().any(char::is_whitespace))
            {
                space.error_type = tight.error_type.or(space.error_type);
            }
            if space.param.is_none()
                || space
                    .param
                    .as_deref()
                    .is_some_and(|p| p.chars().any(char::is_whitespace))
            {
                space.param = tight.param.or(space.param);
            }
            if space.message.is_none() {
                space.message = tight.message;
            }
            Some(space)
        }
        (Some(space), None) => Some(space),
        (None, Some(tight)) => Some(tight),
        (None, None) => None,
    };
    classify_with_parsed(None, &joined_space, merged.as_ref(), "codex", "Codex")
}

fn collect_banner_block(screen: &NoticeScreen, row: usize) -> (Vec<String>, usize) {
    let mut lines = vec![screen.display[row].trim().to_string()];
    let mut next_row = row + 1;
    let limit = (row + 1 + TERMINAL_400_CONTINUATION_LINES).min(screen.display.len());
    while next_row < limit {
        let trimmed = screen.display[next_row].trim();
        if is_terminal_400_stop_line(trimmed) {
            break;
        }
        lines.push(trimmed.to_string());
        next_row += 1;
    }
    (lines, next_row)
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

/// Scans `text` for an OpenAI/API JSON error envelope. Prefers the last `{"error": {...}}`
/// envelope (so a log/500 line quoting an earlier request payload never masks the real error),
/// and only falls back to a flat JSON object when the entire payload (or suffix after a status
/// prefix) is that JSON object.
pub(super) fn extract_json_error(text: &str) -> Option<ExtractedApiError> {
    let mut last_envelope: Option<ExtractedApiError> = None;
    let mut top_level_fallback: Option<ExtractedApiError> = None;

    let stripped_after_prefix =
        strip_status_prefix(text.trim().trim_start_matches(['■', '●', '•', '⚠', ' ']))
            .map(str::trim)
            .unwrap_or_else(|| text.trim());

    let mut cursor = 0usize;
    let mut attempts = 0usize;
    for (start, _) in text.match_indices('{') {
        if start < cursor {
            continue;
        }
        if attempts >= 8 {
            break;
        }
        attempts += 1;
        let Some(end) = balanced_json_object_end(&text[start..]) else {
            continue;
        };
        let slice = &text[start..start + end];
        let Ok(value) = serde_json::from_str::<Value>(slice) else {
            continue;
        };
        cursor = start + end;
        let top_status = parse_http_status_value(value.get("status"));
        let top_status_tag = value
            .get("status")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(err_obj) = value.get("error").and_then(Value::as_object) {
            if let Some(extracted) = extract_error_fields(err_obj, top_status, top_status_tag) {
                last_envelope = Some(extracted);
            }
        } else if let Some(err_str) = value.get("error").and_then(Value::as_str) {
            // OAuth RFC 6749 shape: `{"error":"invalid_grant","error_description":"..."}`.
            let err_str = err_str.trim();
            if !err_str.is_empty() {
                let desc = value
                    .get("error_description")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                last_envelope = Some(ExtractedApiError {
                    status: top_status,
                    status_tag: top_status_tag,
                    message: desc,
                    code: Some(err_str.to_string()),
                    error_type: None,
                    param: None,
                });
            }
        } else if slice == stripped_after_prefix {
            if let Some(obj) = value.as_object() {
                if let Some(extracted) = extract_error_fields(obj, top_status, top_status_tag) {
                    top_level_fallback = Some(extracted);
                }
            }
        }
    }
    last_envelope.or(top_level_fallback)
}

fn parse_http_status_value(value: Option<&Value>) -> Option<u16> {
    let n = value.and_then(Value::as_u64)?;
    (100..=599).contains(&n).then_some(n as u16)
}

fn extract_error_fields(
    obj: &serde_json::Map<String, Value>,
    top_status: Option<u16>,
    top_status_tag: Option<String>,
) -> Option<ExtractedApiError> {
    let status = top_status
        .or_else(|| parse_http_status_value(obj.get("status")))
        .or_else(|| parse_http_status_value(obj.get("code")));
    let status_tag = obj
        .get("status")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(top_status_tag);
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
    if status.is_some()
        || status_tag.is_some()
        || message.is_some()
        || code.is_some()
        || error_type.is_some()
        || param.is_some()
    {
        Some(ExtractedApiError {
            status,
            status_tag,
            message,
            code,
            error_type,
            param,
        })
    } else {
        None
    }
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
        let notice = classify_input_rejected_error(
            Some("badRequest"),
            SUBSCRIPTION_SHARING_JSON,
            "codex",
            "Codex",
        )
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
    fn classifies_wrapped_status_and_plain_audio_rejections_with_family_recovery_text() {
        let too_long = classify_input_rejected_error(
            Some("badRequest"),
            "The audio input is too long. Please remove or replace the affected audio attachment and try again.",
            "codex",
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
            "codex",
            "Codex",
        )
        .expect("audio_input_unavailable should classify");
        assert_eq!(
            unavailable.detail,
            "Audio input is not available. Rewind the last message to drop it, or send /clear to start fresh."
        );

        let antigravity = classify_input_rejected_error(
            Some("badRequest"),
            "The audio input is too long.",
            "antigravity",
            "Antigravity",
        )
        .expect("non-codex audio rejection should classify");
        assert_eq!(
            antigravity.detail,
            "The audio input is too long. Start a new chat without that input."
        );
    }

    #[test]
    fn never_misclassifies_passing_transient_limit_network_auth_or_context_errors() {
        let passing_cases = [
            // Codex late_interrupt
            (
                Some("other"),
                r#"{"type":"error","status":400,"error":{"type":"invalid_request_error","message":"no active upstream websocket for response.interrupt"}}"#,
            ),
            // Native Claude transient server_error mentioning audio
            (
                Some("server_error"),
                "API Error: 503 Service Unavailable: audio input is not available right now, please retry",
            ),
            // Native Codex serverOverloaded mentioning input_audio
            (
                Some("serverOverloaded"),
                "502 Bad Gateway: upstream returned invalid frame while streaming input_audio",
            ),
            // 500 quoting request JSON before the real server_error envelope
            (
                Some("other"),
                r#"500 Internal Server Error for {"type":"invalid_request_error","param":"input"} -> {"error":{"type":"server_error","message":"backend crashed"}}"#,
            ),
            // Context window exceeded on param "input"
            (
                Some("contextWindowExceeded"),
                r#"{"error":{"message":"Your input exceeds the context window of this model.","type":"invalid_request_error","param":"input","code":"context_length_exceeded"}}"#,
            ),
            // Substring collision on "status 4000"
            (
                Some("other"),
                "502 Bad Gateway: proxy status 4000 (unsupported content decoder timeout)",
            ),
            // 429 quota mentioning audio
            (
                Some("other"),
                "HTTP 429 Too Many Requests: audio input is not available on your current quota tier",
            ),
            // OAuth RFC 6749 400 errors
            (
                Some("badRequest"),
                r#"{"error":"invalid_grant","error_description":"Refresh token has expired or been revoked"}"#,
            ),
            (
                Some("badRequest"),
                r#"{"error":{"code":"refresh_token_reused","message":"Refresh token has already been used"}}"#,
            ),
            // Generic badRequest without unsupported-input signal
            (
                Some("badRequest"),
                r#"{"error":{"message":"previous_response_id not found","type":"invalid_request_error","param":"input"}}"#,
            ),
            // Google/Gemini/Antigravity JSON shapes (numeric code + gRPC status)
            (
                None,
                r#"{"error":{"code":503,"message":"The audio input is too long.","status":"UNAVAILABLE"}}"#,
            ),
            (
                None,
                r#"{"error":{"code":429,"message":"The audio input is too long.","status":"RESOURCE_EXHAUSTED"}}"#,
            ),
            (
                None,
                r#"{"error":{"status":503,"message":"The audio input is too long."}}"#,
            ),
            // HTTP/1.1 and HTTP/2 status prefixes
            (None, "HTTP/1.1 503: The audio input is too long."),
            (None, "HTTP/2 429: The audio input is too long."),
            (None, "HTTP/1.1 529: audio_input_unavailable"),
            // Nested error object inside outer 502 server_error must not overwrite outer envelope
            (
                None,
                r#"{"status":502,"error":{"type":"server_error","details":{"error":{"code":"audio_input_unavailable","message":"Audio input is not available"}}}}"#,
            ),
        ];
        for (code, message) in passing_cases {
            assert!(
                classify_input_rejected_error(code, message, "codex", "Codex").is_none(),
                "must NOT classify passing/non-input error as inputRejected: code={code:?} msg={message}"
            );
        }
    }

    #[test]
    fn terminal_codex_400_audio_rejection_survives_mid_token_wrap_and_keeps_full_details() {
        let wrapped_screen = "\
■ unexpected status 400 Bad Request: {\"error\":{\"message\":\"User subscription
  sharing supports text, image, and file input. Remove unsupported content or
  use an API key instead.\",\"type\":\"invalid_request_error\",\"param\":\"input\",\"co
  de\":\"subscription_sharing_unsupported_capabil
  ity\"}}
› ";
        let notice = classify_session_chat_terminal_notice(Some("codex"), wrapped_screen)
            .expect("terminal 400 audio rejection should emit notice");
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
        assert_eq!(
            notice
                .actions
                .first()
                .map(|a| (a.id.as_str(), a.label.as_str(), a.kind)),
            Some((
                SESSION_CHAT_NOTICE_ACTION_REWIND_LAST_MESSAGE,
                "Rewind last message",
                SessionChatTerminalNoticeActionKind::RestartAgent,
            ))
        );
        assert!(notice
            .actions
            .iter()
            .any(|a| a.kind == SessionChatTerminalNoticeActionKind::SwitchToTerminal));
    }

    #[test]
    fn terminal_codex_newer_passing_errors_are_never_shadowed_by_earlier_400() {
        for newer_line in [
            "■ unexpected status 502 Bad Gateway",
            "■ stream disconnected before completion: connection reset by peer",
            "■ Selected model is at capacity",
            "■ We're currently experiencing high demand",
            "■ request timed out",
            "■ exceeded retry limit, last status: 503 Service Unavailable",
            "■ rate limit exceeded: retry in 30s",
        ] {
            let screen = format!(
                "■ unexpected status 400 Bad Request: {{\"error\":{{\"message\":\"The audio input is too long.\"}}}}\n› Summarize without audio\n{newer_line}\n› "
            );
            let notice = classify_session_chat_terminal_notice(Some("codex"), &screen)
                .expect("newer error should still emit notice");
            assert_eq!(
                notice.kind, SESSION_CHAT_NOTICE_STREAM_ERROR,
                "newer error must stay retryable streamError, not inputRejected: {newer_line}"
            );
            assert!(crate::accounts::recovery::retryable(&notice));
        }
    }

    #[test]
    fn terminal_codex_transient_400s_oauth_400s_and_unframed_scrollback_never_become_input_rejected(
    ) {
        let never_input_rejected = [
            // late_interrupt
            "■ unexpected status 400 Bad Request: {\"type\":\"error\",\"status\":400,\"error\":{\"type\":\"invalid_request_error\",\"message\":\"no active upstream websocket for response.interrupt\"}}\n› ",
            // bare exceeded retry limit last status 400
            "■ exceeded retry limit, last status: 400 Bad Request\n› ",
            // OAuth RFC 6749 400
            "■ unexpected status 400 Bad Request: {\"error\":\"invalid_grant\",\"error_description\":\"Refresh token has expired or been revoked\"}\n› ",
            "■ unexpected status 400 Bad Request: {\"error\":{\"code\":\"refresh_token_reused\",\"message\":\"Refresh token has already been used\"}}\n› ",
            // Proxy 400 rate limit / HTML
            "■ unexpected status 400 Bad Request: rate limit exceeded: retry in 30s\n› ",
            "■ unexpected status 400 Bad Request: <html>400 Bad Request</html>\n› ",
            // Unframed scrollback / test output / composer prompt
            "• Ran cargo test\n  logged: unexpected status 400 Bad Request: The audio input is too long.\n• All tests passed.\n› ",
            "› Can you check why curl returned last status: 400?\n",
        ];
        for screen in never_input_rejected {
            if let Some(notice) = classify_session_chat_terminal_notice(Some("codex"), screen) {
                assert_ne!(
                    notice.kind, SESSION_CHAT_NOTICE_INPUT_REJECTED,
                    "screen must NOT become inputRejected: {screen}"
                );
            }
        }
    }
}
