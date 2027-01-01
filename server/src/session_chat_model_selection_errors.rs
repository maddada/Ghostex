//! Classifying and wording model and effort change errors across Native (ACP) and terminal
//! drivers.
//!
//! CDXC:SessionChat 2026-12-27 WHY:
//! GitHub #2774: `acp::channel::set_model` wrapped every host failure as `code = "invalidParams"`,
//! which `session_chat_model_selection::sender` treated as retryable forever while
//! `session_chat_model_selection_alert` only raised the sidebar dot after 30 seconds without
//! marking the selection `failed`. A Claude 429 ("Usage credits are required for this model ·
//! model not changed") stayed `queued` indefinitely, never showed the "Model change failed" row,
//! and held every waiting message on "Changing model". User-solvable refusals (no credits, no
//! access, unknown/unsupported model or effort, signed out) now fail at once across all agents
//! and effort changes, while genuinely passing faults (busy, network, a 429 that is only rate
//! limiting / too many requests) retry within the 30-second window and fail cleanly when it ends.

use crate::domain::DomainStateError;
use crate::pi_chat_channel::ChannelError;
use crate::session_chat_codex_picker::UNSUPPORTED_SELECTION_CODE;

/// How a model or effort change error should be handled by the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelSelectionErrorKind {
    /// Only the user can solve this (no credits, no access, unknown/unsupported model or effort,
    /// signed out): fail at once so the red dot and "Model change failed" row appear and waiting
    /// messages go to the running model.
    Permanent,
    /// The agent is temporarily busy (running a turn, dialog open, unsent draft): retry within
    /// the 30-second window.
    Busy,
    /// The change timed out waiting for a reply: retry within the 30-second window.
    Timeout,
    /// Network, upstream 5xx, process restart, or a rate-limit 429 ("too many requests"): retry
    /// within the 30-second window.
    Transient,
}

const REDUNDANT_PREFIXES: &[&str] = &[
    "Native model change failed:",
    "Native option change failed:",
    "Could not update Claude effort level:",
    "Could not switch the Kiro agent:",
];

const REDUNDANT_SUFFIXES: &[&str] = &[
    " \u{b7} model not changed",
    " · model not changed",
    " - model not changed",
    " \u{b7} effort not changed",
    " · effort not changed",
    " - effort not changed",
];

fn strip_redundant_wrappers(raw: &str) -> &str {
    let mut text = raw.trim();
    loop {
        let mut stripped = false;
        for prefix in REDUNDANT_PREFIXES {
            if let Some(rest) = strip_ascii_prefix_ignore_case(text, prefix) {
                let rest = rest.trim();
                if !rest.is_empty() {
                    text = rest;
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    text
}

fn strip_ascii_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if text.len() < prefix.len() {
        return None;
    }
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// Strips a leading `API error: <status> ` prefix when meaningful wording follows it.
fn strip_api_error_prefix(text: &str) -> &str {
    let Some(rest) = strip_ascii_prefix_ignore_case(text, "API error:") else {
        return text;
    };
    let rest = rest.trim_start();
    let bytes = rest.as_bytes();
    if bytes.len() >= 4
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2].is_ascii_digit()
        && matches!(bytes[3], b' ' | b':' | b'-')
    {
        let after = rest[3..]
            .trim_start_matches([' ', ':', '-', '\u{b7}'])
            .trim();
        if !after.is_empty() {
            return after;
        }
    }
    if !rest.is_empty() {
        rest
    } else {
        text
    }
}

/// Produces a plain, user-facing failure reason from a raw agent/channel error message.
pub(crate) fn plain_reason(raw: &str) -> String {
    let mut text = strip_api_error_prefix(strip_redundant_wrappers(raw)).trim();
    for suffix in REDUNDANT_SUFFIXES {
        if text.len() > suffix.len() {
            let cut = text.len() - suffix.len();
            if let Some(tail) = text.get(cut..) {
                if tail.eq_ignore_ascii_case(suffix) {
                    let head = text[..cut].trim();
                    if !head.is_empty() {
                        text = head;
                        break;
                    }
                }
            }
        }
    }
    let cleaned = crate::session_chat_send_failure::displayable_reason(text);
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "The agent did not accept the change.".to_string()
    } else if cleaned.ends_with(['.', '!', '?']) {
        cleaned.to_string()
    } else {
        format!("{cleaned}.")
    }
}

fn contains_http_status(lower: &str, code: &str) -> bool {
    lower.contains(&format!("http {code}"))
        || lower.contains(&format!("status {code}"))
        || lower.contains(&format!("api error: {code}"))
        || lower.contains(&format!("({code})"))
        || lower
            .strip_prefix(code)
            .is_some_and(|rest| rest.starts_with([' ', ':', '-']))
}

fn looks_like_timeout(lower: &str) -> bool {
    lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("etimedout")
        || lower.contains("did not answer")
}

fn looks_like_busy(lower: &str) -> bool {
    lower.contains("agent busy")
        || lower.contains("is busy")
        || lower.contains("server busy")
        || lower.contains("currently busy")
        || lower.contains("already running")
        || lower.contains("turn is running")
        || lower.contains("wait for the current turn")
        || lower.contains("while command code is working")
        || lower.contains("cancelled by another action")
}

fn looks_like_transport_or_upstream_transient(lower: &str) -> bool {
    // Check DNS/socket/process/lifecycle phrases before permanent checks so errors like
    // `getaddrinfo ENOTFOUND` never trip the `"not found"` model check.
    lower.contains("enotfound")
        || lower.contains("getaddrinfo")
        || lower.contains("eai_again")
        || lower.contains("econnrefused")
        || lower.contains("econnreset")
        || lower.contains("econnaborted")
        || lower.contains("ehostunreach")
        || lower.contains("enetunreach")
        || lower.contains("epipe")
        || lower.contains("broken pipe")
        || lower.contains("connection refused")
        || lower.contains("connection reset")
        || lower.contains("connection closed")
        || lower.contains("connection error")
        || lower.contains("network error")
        || lower.contains("fetch failed")
        || lower.contains("socket hang up")
        || lower.contains("unexpected eof")
        || lower.contains("exited before answering")
        || lower.contains("stdin is closed")
        || lower.contains("failed writing to")
        || lower.contains("failed to connect")
        || lower.contains("could not connect")
        || lower.contains("could not reach")
        || lower.contains("not initialized")
        || lower.contains("not connected")
        || lower.contains("server is not running")
        || lower.contains("session is not running")
        || lower.contains("overloaded")
        || lower.contains("temporarily unavailable")
        || lower.contains("service unavailable")
        || lower.contains("internal server error")
        || lower.contains("bad gateway")
        || lower.contains("gateway timeout")
        || contains_http_status(lower, "500")
        || contains_http_status(lower, "502")
        || contains_http_status(lower, "503")
        || contains_http_status(lower, "504")
        || contains_http_status(lower, "529")
}

fn looks_like_credits_or_plan_error(lower: &str) -> bool {
    lower.contains("usage credits")
        || lower.contains("credits are required")
        || lower.contains("credit balance")
        || lower.contains("insufficient credits")
        || lower.contains("insufficient_quota")
        || lower.contains("out of credits")
        || lower.contains("no credits")
        || lower.contains("extra usage")
        || lower.contains("billing")
        || lower.contains("payment required")
        || lower.contains("upgrade your plan")
        || lower.contains("plan does not")
        || lower.contains("plan doesn't")
        || lower.contains("not included in your plan")
        || lower.contains("not available on your plan")
        || lower.contains("subscription required")
        || lower.contains("spending limit")
        || lower.contains("budget exceeded")
        || lower.contains("requires a pro")
        || lower.contains("requires a max")
        || lower.contains("requires a team")
        || lower.contains("requires an enterprise")
        || lower.contains("requires pro")
        || lower.contains("requires max")
        || lower.contains("requires team")
        || lower.contains("requires enterprise")
        || contains_http_status(lower, "402")
}

fn looks_like_access_error(lower: &str) -> bool {
    lower.contains("do not have access")
        || lower.contains("don't have access")
        || lower.contains("no access")
        || lower.contains("access denied")
        || lower.contains("permission denied")
        || lower.contains("not permitted")
        || lower.contains("not allowed")
        || lower.contains("not authorized")
        || lower.contains("not entitled")
        || lower.contains("forbidden")
        || lower.contains("disabled by your organization")
        || lower.contains("not enabled for your organization")
        || lower.contains("not enabled for this account")
        || lower.contains("restricted by your organization")
        || lower.contains("organization does not have access")
        || contains_http_status(lower, "403")
}

fn looks_like_signed_out_error(raw: &str, lower: &str) -> bool {
    crate::acp::startup_error::looks_like_auth_error(raw)
        || lower.contains("signed out")
        || lower.contains("please log in")
        || lower.contains("log in to")
        || lower.contains("unauthenticated")
        || lower.contains("expired token")
        || lower.contains("token expired")
        || lower.contains("invalid token")
        || contains_http_status(lower, "401")
}

fn looks_like_unknown_or_unsupported(lower: &str) -> bool {
    lower.contains("unknown model")
        || lower.contains("invalid model")
        || lower.contains("unsupported model")
        || lower.contains("unsupported codex model")
        || lower.contains("model not found")
        || lower.contains("no such model")
        || lower.contains("does not exist")
        || lower.contains("doesn't exist")
        || lower.contains("not found")
        || lower.contains("model is not available")
        || lower.contains("model unavailable")
        || lower.contains("not available for this account")
        || lower.contains("not available on this account")
        || lower.contains("not supported")
        || lower.contains("does not support")
        || lower.contains("doesn't support")
        || lower.contains("does not offer")
        || lower.contains("doesn't offer")
        || lower.contains("deprecated")
        || lower.contains("retired")
        || lower.contains("discontinued")
        || lower.contains("unknown effort")
        || lower.contains("invalid effort")
        || lower.contains("unsupported effort")
        || lower.contains("effort not supported")
        || lower.contains("unknown thinking level")
        || lower.contains("invalid thinking level")
        || lower.contains("unsupported thinking")
        || lower.contains("must include its provider")
        || lower.contains("picked as provider/id")
        || lower.contains("invalid_request_error")
        || lower.contains("invalid_argument")
        || lower.contains("bad request")
        || lower.contains("invalid params")
        || (lower.contains("has no ")
            && (lower.contains("effort") || lower.contains("level") || lower.contains("model")))
        || (lower.contains("offers ") && lower.contains(", not "))
        || contains_http_status(lower, "400")
        || contains_http_status(lower, "404")
}

/// Classifies an agent or host error string for model/effort selection.
///
/// Notice how 429 is handled: the status code alone never decides. A 429 whose wording says
/// credits, billing, plan, access, auth, or an unknown/unsupported model or effort is `Permanent`;
/// a 429 that only says "Too Many Requests" / rate limiting falls through to `Transient` and
/// retries within the 30-second window.
pub(crate) fn classify_error_message(raw: &str) -> ModelSelectionErrorKind {
    let inner = strip_redundant_wrappers(raw);
    let lower = inner.to_ascii_lowercase();
    if looks_like_timeout(&lower) {
        return ModelSelectionErrorKind::Timeout;
    }
    if looks_like_busy(&lower) {
        return ModelSelectionErrorKind::Busy;
    }
    if looks_like_transport_or_upstream_transient(&lower) {
        return ModelSelectionErrorKind::Transient;
    }
    if looks_like_credits_or_plan_error(&lower)
        || looks_like_access_error(&lower)
        || looks_like_signed_out_error(inner, &lower)
        || looks_like_unknown_or_unsupported(&lower)
    {
        return ModelSelectionErrorKind::Permanent;
    }
    ModelSelectionErrorKind::Transient
}

pub(crate) fn is_permanent_error_message(raw: &str) -> bool {
    classify_error_message(raw) == ModelSelectionErrorKind::Permanent
}

/// Converts a Native host `ChannelError` on a model, effort, or option change into the
/// corresponding `DomainStateError`, preserving whether it is permanent or retryable.
pub(crate) fn domain_error_from_channel(
    error: ChannelError,
    unavailable_message: &str,
    timeout_message: &str,
) -> DomainStateError {
    match error {
        ChannelError::Unavailable(_) => DomainStateError {
            code: "dependencyUnavailable",
            message: unavailable_message.to_string(),
        },
        ChannelError::NoAnswer => DomainStateError {
            code: "timeout",
            message: timeout_message.to_string(),
        },
        ChannelError::Unsupported(message) => DomainStateError {
            code: UNSUPPORTED_SELECTION_CODE,
            message: plain_reason(&message),
        },
        ChannelError::Failed(message) => {
            let code = match classify_error_message(&message) {
                ModelSelectionErrorKind::Permanent => UNSUPPORTED_SELECTION_CODE,
                ModelSelectionErrorKind::Busy => "agentBusy",
                ModelSelectionErrorKind::Timeout => "timeout",
                ModelSelectionErrorKind::Transient => "dependencyUnavailable",
            };
            DomainStateError {
                code,
                message: plain_reason(&message),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_permanent_429_from_rate_limit_429() {
        assert_eq!(
            classify_error_message(
                "Native model change failed: API error: 429 Usage credits are required for this model · model not changed"
            ),
            ModelSelectionErrorKind::Permanent
        );
        assert_eq!(
            classify_error_message("API error: 429 Extra usage is required for this model"),
            ModelSelectionErrorKind::Permanent
        );
        assert_eq!(
            classify_error_message("API error: 429 Your credit balance is too low"),
            ModelSelectionErrorKind::Permanent
        );
        assert_eq!(
            classify_error_message("API error: 429 You do not have access to this model"),
            ModelSelectionErrorKind::Permanent
        );
        assert_eq!(
            classify_error_message("API error: 429 Too Many Requests"),
            ModelSelectionErrorKind::Transient
        );
        assert_eq!(
            classify_error_message(
                "API error: 429 rate_limit_error: Too many requests per minute · model not changed"
            ),
            ModelSelectionErrorKind::Transient
        );
        assert_eq!(
            classify_error_message("HTTP 429"),
            ModelSelectionErrorKind::Transient
        );
    }

    #[test]
    fn classifies_permanent_and_transient_errors_across_agents_and_efforts() {
        for permanent in [
            "Model 'claude-fable-5-2' not found",
            "Unsupported Codex model: gpt-99",
            "Muse Code has no ultra effort.",
            "Could not update Claude effort level: Unsupported effort level: turbo",
            "Authentication required: Please sign in",
            "Not logged in · Please run /login",
            "HTTP 403 Forbidden: you don't have access to this model",
            "OpenCode POST /api/session/s1/model failed (HTTP 404).",
            "An OpenCode model must include its provider (provider/model).",
        ] {
            assert_eq!(
                classify_error_message(permanent),
                ModelSelectionErrorKind::Permanent,
                "expected Permanent for {permanent:?}"
            );
        }
        for transient in [
            "Error: getaddrinfo ENOTFOUND api.anthropic.com",
            "connection reset by peer",
            "Claude exited before answering the control request.",
            "Grok Native session is not initialized yet.",
            "OpenCode server is not running.",
            "API error: 529 Overloaded",
            "OpenCode POST /api/session/s1/model failed (HTTP 503).",
        ] {
            assert_eq!(
                classify_error_message(transient),
                ModelSelectionErrorKind::Transient,
                "expected Transient for {transient:?}"
            );
        }
        assert_eq!(
            classify_error_message("Claude control request timed out."),
            ModelSelectionErrorKind::Timeout
        );
        assert_eq!(
            classify_error_message("The agent is busy right now."),
            ModelSelectionErrorKind::Busy
        );
    }

    #[test]
    fn formats_plain_reason_without_redundant_wrappers() {
        assert_eq!(
            plain_reason(
                "Native model change failed: API error: 429 Usage credits are required for this model · model not changed"
            ),
            "Usage credits are required for this model."
        );
        assert_eq!(
            plain_reason("Could not update Claude effort level: API error: 400 Invalid effort"),
            "Invalid effort."
        );
        assert_eq!(
            plain_reason("Unsupported Codex model: gpt-99"),
            "Unsupported Codex model: gpt-99."
        );
    }
}
