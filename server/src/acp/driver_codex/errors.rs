//! Codex's own errors in words: startup failures, a login that ended, a missing method.

use super::*;

/// Why Codex did not start, for the failed-start card and the log: what Codex printed on stderr
/// first (so the log's first line is Codex's own words), then whether it exited or why
/// `initialize` failed.
///
/// CDXC:AgentProviders 2026-11-27 WHY:
/// GitHub #782: a Codex Native chat that could not start reported only "Codex RPC `initialize`
/// timed out", because a Codex that exits at once leaves `initialize` waiting out its 30 seconds;
/// what Codex itself printed (its config error, a missing library, a refused flag) went only to
/// the host's spool. The card and the `piChatChannel.startupError` log line now carry it.
pub(super) fn startup_failure_message(
    init_error: &str,
    exited: Option<std::process::ExitStatus>,
    stderr_head: &str,
) -> String {
    let lead = match exited {
        Some(status) => format!(
            "Codex app-server{}({status})",
            crate::acp::startup_error::STOPPED
        ),
        None => format!(
            "Codex app-server{}{init_error}",
            crate::acp::startup_error::INITIALIZE_FAILED
        ),
    };
    let said = stderr_head.trim();
    if said.is_empty() {
        lead
    } else {
        format!("{said}\n{lead}")
    }
}

pub(super) fn codex_error_info_code(info: Option<&Value>) -> Option<String> {
    match info? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Object(map) => map.keys().next().cloned(),
        _ => None,
    }
}

/// The text of a Codex `TurnError` (`message`, then `additionalDetails` when Codex gave any).
pub(super) fn codex_error_text(err: &Value) -> Option<String> {
    let msg = err
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())?;
    match err
        .get("additionalDetails")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|d| !d.is_empty() && !msg.contains(*d))
    {
        Some(details) => Some(format!("{msg}\n{details}")),
        None => Some(msg.to_string()),
    }
}

/// The failed-start message of a Codex too old for this chat; the card for it offers Update Codex
/// (`startup_error::CODEX_TOO_OLD_TAIL`).
pub(super) fn codex_too_old_message(why: &str) -> String {
    format!(
        "The Codex installed here is too old {why}, so the chat was not started. {}",
        super::startup_error::CODEX_TOO_OLD_TAIL
    )
}

/// Codex's refusal to resume or fork an archived thread ("session <id> is archived", or its
/// advice to run `codex unarchive`).
pub(super) fn codex_thread_is_archived_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    if lower.contains("codex unarchive") {
        return true;
    }
    lower.match_indices("session ").any(|(at, word)| {
        let mut words = lower[at + word.len()..].split_whitespace();
        words.next().is_some()
            && words.next() == Some("is")
            && words
                .next()
                .is_some_and(|w| w.trim_end_matches(|c: char| !c.is_alphanumeric()) == "archived")
    })
}

/// Codex's error text as a card or the host's terminal may show it: its first line, without
/// words that hold a secret.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security reviews of PR #890 (finding 3) and PR #893 (finding 5): Codex's error for a config it cannot read quotes the file. A parse error quotes the whole line on its second line; a wrong type or an unknown choice puts the value on the first (`invalid type: string "sk-..."`). The text reached the "Chat started read-only" card, the failed-start card and the host's terminal as it came. All three now show the first line only, passed through the filter every other reason shown in the chat goes through.
pub(super) fn shown_codex_error(error: &str) -> String {
    if let Some(reason) = recovery::policy_message(error) {
        return reason.to_string();
    }
    crate::session_chat_send_failure::displayable_reason(
        error.split(['\n', '\r']).next().unwrap_or_default(),
    )
}

/// Why a Codex that `account/read` reports signed out did not start. "sign in" makes the host
/// report it as a sign-in failure (`looks_like_auth_error`).
pub(super) const CODEX_SIGNED_OUT_MESSAGE: &str =
    "Codex isn't signed in on this computer (account/read: no account). Codex needs you to sign in.";

/// Whether Codex says it has no account and needs an OpenAI sign-in. `false` when it can't tell.
pub(super) fn codex_signed_out(transport: &CodexTransport) -> bool {
    transport
        .call(
            "account/read",
            json!({ "refreshToken": false }),
            CODEX_RPC_TIMEOUT,
        )
        .is_ok_and(|answer| {
            answer.get("account").is_some_and(Value::is_null)
                && answer.get("requiresOpenaiAuth").and_then(Value::as_bool) == Some(true)
        })
}
