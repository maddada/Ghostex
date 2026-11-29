//! A row picked on the chat's card for Antigravity's permission panel (`terminalChoice`): which
//! panel the pick may reach, and how its send-queue guard settles it. The answer route itself is
//! answer_http.rs, the panel's reader is session_chat_antigravity_permission.rs.
//!
//! CDXC:SessionChat 2026-11-29 WHY: The panel was read when the pick arrived and the row's digit was written later from the send queue, so a digit picked for one request ("1" on `echo hi`) landed on whatever the screen showed by then: the next request's "Yes, run command", or the first option of a question panel. The pick now carries the panel it was made on (its question, every line of its request and its rows), and the queue reads the screen again and types the digit only while that panel is still up; otherwise, or when the screen cannot be read, it types nothing and the answer says so, which is why the answer waits for the queue. When the card names itself (`noticeDetectedAt`), its request must also be the one on the screen.

use super::*;
use crate::session_chat_antigravity_permission::{
    antigravity_row_answer_key, antigravity_row_pick,
    detect_antigravity_permission_picker_with_command, AntigravityRowPick,
};

/// Why a row picked on Antigravity's approval card typed nothing: the panel on screen is not the
/// one the pick was made on.
pub const ANTIGRAVITY_APPROVAL_CHANGED: &str = "Antigravity's approval changed before your answer was typed, so nothing was sent. Answer the one showing now.";
/// Why it typed nothing: the screen could not be read when the key was due.
pub const ANTIGRAVITY_APPROVAL_UNREAD: &str = "Antigravity's screen could not be read, so your answer was not typed. Answer it in the terminal.";

/// The pick of row `choice_index` on Antigravity's permission panel, when `screen` shows one.
/// `None` when it shows none: the session's other prompts (folder trust) have readers of their
/// own. An error when the panel has no such row, or when the card the pick names (`verified`)
/// shows another request than the screen.
pub(crate) fn antigravity_row_pick_on_screen(
    screen: Option<&str>,
    choice_index: usize,
    verified: Option<&crate::session_chat_notice::SessionChatTerminalNotice>,
) -> Option<Result<AntigravityRowPick, DomainStateError>> {
    let text = screen?;
    let (_, command) = detect_antigravity_permission_picker_with_command(text)?;
    let on_screen = command
        .as_ref()
        .map(|command| command.text.as_str())
        .filter(|text| !text.trim().is_empty());
    if verified.is_some_and(|card| {
        card.approval_command.is_some() && card.approval_command.as_deref() != on_screen
    }) {
        return Some(Err(prompt_changed()));
    }
    Some(
        antigravity_row_pick(text, choice_index).ok_or_else(|| DomainStateError {
            code: "invalidState",
            message: "The picker on screen no longer offers that option.".to_string(),
        }),
    )
}

/// Types the picked row's digit through the send queue's guard and waits for it, so a pick the
/// guard stops reaches the card as an error instead of an answer that was taken and never typed.
pub(crate) async fn answer_antigravity_row(
    target: &SessionChatSendTarget,
    pick: AntigravityRowPick,
) -> Result<(), DomainStateError> {
    let error = match execute_session_chat_send(
        &target.project_id,
        &target.session_id,
        &target.zmx_name,
        "session-chat-answer",
        vec![SessionChatSendStep::GuardAntigravityApprovalRow(pick)],
    )
    .await
    {
        Ok(_) => return Ok(()),
        Err(error) => error,
    };
    let code = if error.message == ANTIGRAVITY_APPROVAL_UNREAD {
        ANSWER_IN_TERMINAL
    } else if error.failure == SessionChatSendFailure::Write {
        "internalError"
    } else {
        "invalidState"
    };
    Err(DomainStateError {
        code,
        message: error.message,
    })
}

/// The guard itself, at the front of the send queue: reads the screen and types the digit that
/// same capture gives for `pick`; types nothing when the screen cannot be read
/// (`ANTIGRAVITY_APPROVAL_UNREAD`) or no longer shows the pick's panel
/// (`ANTIGRAVITY_APPROVAL_CHANGED`).
pub(super) async fn write_antigravity_row_key(
    project_id: &str,
    session_id: &str,
    zmx_name: &str,
    source: &str,
    pick: &AntigravityRowPick,
) -> Result<(), SessionChatSendError> {
    let Some(screen) = capture_session_terminal_text(zmx_name).await else {
        return Err(SessionChatSendError::not_attempted(
            ANTIGRAVITY_APPROVAL_UNREAD.to_string(),
        ));
    };
    let key = antigravity_row_answer_key(&screen, pick).ok_or_else(|| {
        SessionChatSendError::not_attempted(ANTIGRAVITY_APPROVAL_CHANGED.to_string())
    })?;
    write_session_chat_payload(project_id, session_id, zmx_name, source, &key)
        .await
        .map_err(|error| SessionChatSendError::new(SessionChatSendFailure::Write, error))
}
