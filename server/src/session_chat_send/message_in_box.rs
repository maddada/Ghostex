//! A chat message an earlier try left in Claude's input box: submitted as it is, never cleared and
//! typed again.
//!
//! CDXC:SessionChat 2026-12-26 WHY:
//! GitHub #2347: a Claude that had run for hours took keys seconds late, so a message was typed but
//! its Return came too late for the check, and the send ended Not sent with the message still in the
//! input box. The next try read Ghostex's own message as somebody's draft and pressed Ctrl+C, which
//! the slow Claude did not act on inside the clear's window either: composerNotCleared, again and
//! again, and for a coordinator (never restarted) for good. A box that holds exactly the message
//! being sent only needs its Return. The rules that keep it from going out twice or taking a draft
//! with it:
//! - Exactly: the box's whole text is the message, or Claude's `[Pasted text #1 +N lines]` for as
//!   many lines as the message has when an unfinished try of this same message had already typed it.
//!   A box scrolled past its start, or one with anything else in it, is cleared as before.
//! - The transcript is read first, from the start of the first unfinished try: a message Claude took
//!   after all is delivered, and no key is pressed.
//! - No Ctrl+C on this path, and no Return once the clear step has pressed its own Ctrl+C.
//! - The send then waits for Claude's transcript to record the message (`send_recorded` in
//!   session_chat_watchdog), since keys of the earlier try may still empty the box first.
//!
//! Claude only: the other agents' boxes keep the clear, which nobody has seen fail this way.

use super::*;
use std::sync::atomic::AtomicBool;

/// What a sender is told when the message left Claude's input box and Claude never recorded it.
pub(crate) const UNFINISHED_MESSAGE_NOT_TAKEN: &str =
    "Claude Code did not take the message from its input box, so it was not sent.";

/// The chat message a send job types, for the steps that must tell it from a stranger's draft.
#[derive(Clone, Debug)]
pub struct OutgoingMessage {
    pub(crate) agent: String,
    pub(crate) text: String,
    /// The session's row, whose transcript says whether Claude already took the message.
    pub(crate) session: Value,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    /// Set once the job pressed Return on the message as it stood in the box.
    pub(crate) submitted_in_box: Arc<AtomicBool>,
}

impl PartialEq for OutgoingMessage {
    fn eq(&self, other: &Self) -> bool {
        self.agent == other.agent
            && self.text == other.text
            && self.project_id == other.project_id
            && self.session_id == other.session_id
    }
}

impl Eq for OutgoingMessage {}

/// Whether a message to `agent` may be submitted from the input box as it stands: Claude, words
/// that can be compared, and no pictures (the box shows none of their paths).
pub(crate) fn is_submittable_in_box(
    agent: Option<&str>,
    text: &str,
    image_paths: &[String],
) -> Option<String> {
    crate::agents::identity::normalize_agent_id(agent)
        .filter(|agent| matches!(agent.as_str(), "claude" | "openclaude"))
        .filter(|_| image_paths.is_empty() && !session_chat_paste_needles(text).is_empty())
}

impl OutgoingMessage {
    /// Whether the input box on `screen` holds this message and nothing else.
    pub(crate) fn is_alone_in(&self, agent: &str, screen: &str) -> bool {
        let shown = normalize_session_chat_screen_text(&session_chat_input_box_text(agent, screen));
        if shown.is_empty() {
            return false;
        }
        let typed = sanitize_bracketed_paste_text(&disambiguate_agent_tui_submit_text(&self.text));
        shown == normalize_session_chat_screen_text(&typed)
            || (is_collapsed_paste_of(&shown, &self.text)
                && crate::session_chat_returned_prompt::unfinished_session_chat_send(
                    &self.project_id,
                    &self.session_id,
                    &self.text,
                )
                .is_some_and(|send| send.typed))
    }
}

/// Whether `shown` (an input box's text without its spaces) is Claude's stand-in for one collapsed
/// paste of as many lines as `text` has. Claude counts the line breaks (2.1.358: four lines read
/// `[Pasted text #1 +3 lines]`) and numbers the pastes of a session. A long single line is drawn
/// `[Pasted text #1]`, which says nothing about what it holds, so it never matches.
fn is_collapsed_paste_of(shown: &str, text: &str) -> bool {
    let breaks = normalize_terminal_paste_line_endings(text)
        .matches('\r')
        .count();
    breaks > 0
        && shown
            .strip_prefix("[Pastedtext#")
            .and_then(|rest| rest.strip_suffix("lines]"))
            .and_then(|rest| rest.split_once('+'))
            .is_some_and(|(number, lines)| {
                !number.is_empty()
                    && number.chars().all(|ch| ch.is_ascii_digit())
                    && lines == breaks.to_string()
            })
}

/// Submits `message`, which the input box holds alone, unless Claude's transcript already has it.
/// Nothing is written when the box changed since it was read.
#[allow(clippy::too_many_arguments)]
pub(super) async fn submit_message_in_box(
    message: &OutgoingMessage,
    project_id: &str,
    session_id: &str,
    zmx_name: &str,
    source: &str,
    cancelled: &(dyn Fn() -> bool + Send + Sync),
    mid_turn: Option<&AgentMidTurnProbe>,
    since: Instant,
) -> Result<(), SessionChatSendError> {
    let screen = capture_session_terminal_text_vt(zmx_name)
        .await
        .map(|screen| crate::session_chat_send_diagnostics::styled_screen_tail(&screen))
        .unwrap_or_default();
    let unfinished = crate::session_chat_returned_prompt::unfinished_session_chat_send(
        project_id,
        session_id,
        &message.text,
    );
    if let Some(unfinished) = unfinished {
        if crate::session_chat_queue_runtime::paste_already_recorded(
            &message.session,
            &message.text,
            unfinished.started_at_ms,
        )
        .await
        {
            crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
                "sessionChatSendMessageInBoxRecorded",
                project_id,
                session_id,
                "The input box still showed the message, but the agent's transcript already records it; no key was pressed.",
                &screen,
            );
            return Ok(());
        }
    }
    if cancelled() {
        return Err(SessionChatSendError::not_attempted(
            SESSION_CHAT_SEND_CANCELLED.to_string(),
        ));
    }
    write_session_chat_payload_guarded(
        project_id,
        session_id,
        zmx_name,
        source,
        Some(&message.agent),
        &InputGuard::HoldsOutgoing(Box::new(message.clone())),
        SESSION_CHAT_SUBMIT,
        since,
    )
    .await?;
    message.submitted_in_box.store(true, Ordering::SeqCst);
    crate::session_chat_send_diagnostics::record_send_recovery_from_worker(
        "sessionChatSendSubmittedMessageInBox",
        project_id,
        session_id,
        "The input box already held exactly this message, so it was submitted as it was; nothing was cleared or typed again.",
        &screen,
    );
    crate::session_chat_send_submit::confirm_submitted(
        &message.agent,
        project_id,
        session_id,
        zmx_name,
        source,
        &message.text,
        SESSION_CHAT_SUBMIT,
        cancelled,
        mid_turn,
        since,
    )
    .await
}

#[cfg(test)]
#[path = "message_in_box_tests.rs"]
mod tests;
