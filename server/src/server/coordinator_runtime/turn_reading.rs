//! Reads what a thread's transcript says about its newest turn.

use super::*;

/// How often a working thread's transcript is read for the line it is on (the board's Moving row).
pub(super) const ACTIVITY_READ_EVERY_MS: i64 = 6_000;
/// How many of a transcript's newest messages are read for a thread's newest turn and words.
const TURN_TAIL_MESSAGES: usize = 24;

/// What a thread's transcript says about its newest turn.
#[derive(Clone, Debug, Default)]
pub(super) struct TurnReading {
    /// The newest turn has not ended.
    pub(super) open: bool,
    /// When the newest turn started (ms), while it is open.
    pub(super) started_ms: Option<i64>,
    /// Its newest assistant words in that turn (the last turn's when it ended).
    pub(super) last_words: Option<String>,
    /// Timestamp (ms) of the assistant message that produced `last_words`.
    last_words_ms: Option<i64>,
    /// What started the open turn, in a few words, for a turn with no words of its own yet.
    pub(super) started_by: Option<String>,
    /// The newest prompt it took is Ghostex's stall nudge: with the turn ended, it answered the
    /// nudge and nothing new came after.
    pub(super) answered_stall_nudge: bool,
    /// The same for the reminder of a finished job.
    pub(super) answered_job_reminder: bool,
    /// The same for any reminder Ghostex sent by itself.
    pub(super) answered_reminder: bool,
    /// The newest turn answered words the user typed in this chat: they read the answer there.
    pub(super) answered_user: bool,
    /// Who the newest turn's prompt says to reply to, when another agent sent it.
    pub(super) prompt_reply_to: Option<String>,
}

/// BLOCKING (disk-only transcript tail read when the file changed since the last one; never asks
/// OpenCode over HTTP, because `opencode_mirrors.rs` keeps OpenCode mirrors fresh in the
/// background).
pub(super) fn read_turn(gate: &mut SessionChatTranscriptGate, session: &Value) -> TurnReading {
    use crate::session_chat::{SessionChatBlock, SessionChatRole, SessionChatTurnLifecycleState};
    let Some(tail) = gate.tail_local(session, TURN_TAIL_MESSAGES) else {
        return TurnReading::default();
    };
    let open = tail
        .lifecycle
        .as_ref()
        .is_some_and(|lifecycle| lifecycle.state == SessionChatTurnLifecycleState::Working);
    let started_ms = tail
        .lifecycle
        .as_ref()
        .filter(|_| open)
        .and_then(|lifecycle| lifecycle.timestamp);
    let (last_words, last_words_ms) = tail
        .messages
        .iter()
        .rev()
        .filter(|message| message.role == SessionChatRole::Assistant && !message.queued)
        .filter(|message| {
            started_ms.is_none_or(|started| message.timestamp.is_none_or(|at| at >= started))
        })
        .find_map(|message| {
            let text = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    SessionChatBlock::Text { text } => Some(text.trim()),
                    _ => None,
                })
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (!text.is_empty()).then_some((text, message.timestamp))
        })
        .map_or((None, None), |(text, ts)| (Some(text), ts));
    let started_by = started_ms.and_then(|started| {
        let prompt = tail
            .messages
            .iter()
            .rev()
            .filter(|message| message.role == SessionChatRole::User)
            .find(|message| message.timestamp.is_some_and(|at| at >= started))?;
        let text = prompt.blocks.iter().find_map(|block| match block {
            SessionChatBlock::Text { text } if !text.trim().is_empty() => Some(text.trim()),
            _ => None,
        })?;
        Some(if text.contains("<task-notification>") {
            "Reading a background job's result".to_string()
        } else {
            let line = text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty() && !line.starts_with('<'))
                .unwrap_or_default();
            format!("Picked up: {}", coordinators::report_headline(line, 120))
        })
    });
    let answered_prompt = (!open)
        .then(|| {
            tail.messages
                .iter()
                .rev()
                .filter(|message| message.role == SessionChatRole::User && !message.queued)
                .filter(|message| {
                    !message
                        .blocks
                        .iter()
                        .any(|block| matches!(block, SessionChatBlock::ToolResult { .. }))
                })
                .find_map(|message| {
                    message.blocks.iter().find_map(|block| match block {
                        SessionChatBlock::Text { text } if !text.trim().is_empty() => Some(text),
                        _ => None,
                    })
                })
        })
        .flatten();
    let answered = |is: fn(&str) -> bool| answered_prompt.is_some_and(|text| is(text));
    TurnReading {
        open,
        started_ms,
        last_words,
        last_words_ms,
        started_by,
        answered_stall_nudge: answered(coordinators::is_stall_nudge_text),
        answered_job_reminder: answered(coordinators::is_job_reminder_text),
        answered_reminder: answered(coordinators::is_reminder_text),
        answered_user: answered(coordinators::is_users_own_prompt),
        prompt_reply_to: answered_prompt.and_then(|text| coordinators::prompt_reply_to(text)),
    }
}

/// Reads a pending `Finished` report's newest reply text using the tick's cached `TurnReading`
/// when available (avoiding a second transcript read under the supervisor lock), falling back to
/// `finished_turn_reply` only when `last_words` is absent.
pub(super) fn finished_report_reply_text(
    report: &PendingReport,
    turns: &HashMap<SessionKey, TurnReading>,
) -> Option<String> {
    if !matches!(report.kind, ReportKind::Finished { .. }) {
        return None;
    }
    let reported_ms = report
        .thread
        .reported_at
        .as_deref()
        .and_then(parse_iso_ms_opt);
    if let Some(turn) = turns.get(&report.thread.key()) {
        if let Some(words) = turn.last_words.as_deref() {
            if matches!(
                (turn.last_words_ms, reported_ms),
                (Some(written), Some(reported)) if written <= reported
            ) {
                return None;
            }
            return Some(words.to_string());
        }
    }
    report.session.as_ref().and_then(|session| {
        match crate::notification_feed::body::finished_turn_reply_local(session, reported_ms) {
            crate::notification_feed::body::FinishedTurnReply::New(text) => Some(text),
            _ => None,
        }
    })
}
