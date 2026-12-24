//! The line a finished secret request leaves in the chat ("Secret saved: SSH password"), placed in
//! the transcript by time and drawn as the model line's status row with a lock.
//!
//! CDXC:Secrets 2026-12-22 DECISION:
//! User: "after i answer or reject call for secret please don't show it as card above the chat box instead show it as line in the chat transcript itself like the one we show for when we change model for example but fitting design/icon". Only an open request is a card above the chat box (`extras::secret_requests::project`); once it ends, one status row says so where it happened: a lock with the done check for a secret that was saved or used again, a crossed lock with no badge for one that was declined, withdrawn or expired. The row holds the label and the outcome only. It stays in view like a model change while the turn's work folds around it, in Quiet view too. Supersedes, for a gxserver that sends `secretLines`, the 2026-11-30 saved card with its "Got it".
//! SEE-ALSO: server/src/secret_requests/lines.rs (what is stored), apps/desktop/src/app/native_chat/status_rows.rs and apps/mobile/app/src/chat/native/transcript/SystemRows.tsx (the glyphs for the `secret` and `secretClosed` subjects).

use ghostex_gx_protocol::{
    ChatBlock, ChatMessage, ChatRole, ChatSource, SecretLine, SecretLineOutcome,
};

use crate::state::ChatRow;

const SECRET_LINE_ID_PREFIX: &str = "secret-line:";

/// The row's words before its label.
fn lead(outcome: SecretLineOutcome) -> Option<&'static str> {
    Some(match outcome {
        SecretLineOutcome::Saved => "Secret saved",
        SecretLineOutcome::Declined => "Secret declined",
        SecretLineOutcome::Withdrawn => "Secret request withdrawn",
        SecretLineOutcome::Expired => "Secret request expired",
        SecretLineOutcome::Reused => "Saved secret used again",
        SecretLineOutcome::Unknown => return None,
    })
}

/// `transcript` with a row for each of `lines` (oldest first) after the last row written at or
/// before it. A line older than the first row shown belongs to history that is not loaded or was
/// cleared, so it is left out until that history is there.
pub fn with_secret_line_rows(transcript: Vec<ChatRow>, lines: &[SecretLine]) -> Vec<ChatRow> {
    if lines.is_empty() {
        return transcript;
    }
    let Some(first_at) = transcript.iter().find_map(|row| row.timestamp) else {
        return transcript;
    };
    let mut next = lines
        .iter()
        .filter(|line| line.at_ms >= first_at)
        .filter_map(secret_line_row)
        .peekable();
    if next.peek().is_none() {
        return transcript;
    }
    let mut out = Vec::with_capacity(transcript.len() + lines.len());
    for row in transcript {
        if let Some(time) = row.timestamp {
            while let Some(line) = next.next_if(|line| line.timestamp.is_some_and(|at| at < time)) {
                out.push(line);
            }
        }
        out.push(row);
    }
    out.extend(next);
    out
}

fn secret_line_row(line: &SecretLine) -> Option<ChatRow> {
    let lead = lead(line.outcome)?;
    Some(std::sync::Arc::new(ChatMessage {
        id: format!(
            "{SECRET_LINE_ID_PREFIX}{}:{}",
            line.outcome.as_str(),
            line.id
        ),
        role: ChatRole::System,
        blocks: vec![ChatBlock::Text {
            text: format!("{lead}: {}", line.label),
        }],
        async_questions: None,
        timestamp: Some(line.at_ms),
        source: ChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: None,
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction: None,
    }))
}

/// How the request behind a line's row ended, or `None` for any other row.
fn outcome_of(message: &ChatMessage) -> Option<SecretLineOutcome> {
    if message.role != ChatRole::System {
        return None;
    }
    let (outcome, _) = message
        .id
        .strip_prefix(SECRET_LINE_ID_PREFIX)?
        .split_once(':')?;
    Some(SecretLineOutcome::parse(outcome))
}

/// Whether `message` is a finished secret request's line.
pub fn is_secret_line(message: &ChatMessage) -> bool {
    outcome_of(message).is_some()
}

/// The status row's `(subject, tone)`: the glyph and the badge its renderers lead it with.
pub fn secret_line_look(message: &ChatMessage) -> Option<(&'static str, &'static str)> {
    Some(match outcome_of(message)? {
        SecretLineOutcome::Saved | SecretLineOutcome::Reused => ("secret", "ok"),
        _ => ("secretClosed", "neutral"),
    })
}
