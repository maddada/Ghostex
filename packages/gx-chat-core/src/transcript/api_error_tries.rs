//! The tries of one failed call as one line, "Claude was busy. Ghostex tried again 5 times.", which
//! opens onto each try's time and the agent's own words.
//!
//! CDXC:SessionChat 2026-12-25 DECISION:
//! User, of a chat where every try left its own "Worked for 2s" and "The API is overloaded" behind:
//! "One line for all tries. "Claude was busy. Ghostex tried again 5 times." A click opens the
//! details." Extends the 2026-10-15 decision in api_errors.rs (the card becomes one quiet line once
//! the chat goes on) to all tries of one failure. While Ghostex still waits, the newest failure
//! keeps its card and only the tries before it fold into the line.
//!
//! One failure is a failed call and the ones after it with nothing between them but the message
//! Ghostex types to carry on (`continue_prompt` in server/src/accounts/recovery.rs). A try that got
//! further than its error ends it, as does the user's own message, so tries of two messages never
//! join.
//! SEE-ALSO: apps/desktop/src/app/native_chat/api_error_card.rs and
//! apps/mobile/app/src/chat/native/cards/ApiErrorCard.tsx draw the line; its sentences are listed
//! for translation in packages/i18n/src/sent.rs and the phone's src/copy/chatNotes.ts.

use crate::document::TranscriptItem;
use crate::state::{ChatContext, ChatRow};
use crate::transcript::api_errors::{classify_api_error, is_transient, message_text};
use crate::transcript::internal_wake::is_error_retry;
use crate::transcript::message_time::message_time;
use ghostex_gx_protocol::ChatRole;
use serde_json::json;

/// One failure Ghostex tried again.
#[derive(Clone, Debug, PartialEq)]
pub struct Tries {
    /// The row the line stands in for: the first failed call.
    pub id: String,
    /// How often Ghostex tried again, a try still running included.
    pub again: usize,
    /// The failed calls the line covers, oldest first.
    pub failed: Vec<ChatRow>,
}

/// Leaves of each failure's tries only the first failed row, for the line, and the last carry-on
/// message, whose turn holds what came of it; `open` (`api_errors::open_failure`) is the row the
/// card replaces, which stays as well.
pub(crate) fn fold_tries(rows: Vec<ChatRow>, open: Option<&str>) -> (Vec<ChatRow>, Vec<Tries>) {
    let failed = |at: usize| rows.get(at).is_some_and(|row| is_transient(row));
    let retried = |at: usize| rows.get(at).is_some_and(|row| is_error_retry(row));
    let mut tries: Vec<Tries> = Vec::new();
    let mut dropped = vec![false; rows.len()];
    let mut at = 0;
    while at < rows.len() {
        if !(failed(at) && retried(at + 1)) {
            at += 1;
            continue;
        }
        // The run is failed, retry, failed, retry, …: `end` is its last row.
        let mut end = at + 1;
        while failed(end + 1) {
            end += 1;
            if !retried(end + 1) {
                break;
            }
            end += 1;
        }
        let card = failed(end) && open == Some(rows[end].id.as_str());
        let covered: Vec<usize> = (at..=end)
            .step_by(2)
            .filter(|row| !(card && *row == end))
            .collect();
        tries.push(Tries {
            id: rows[at].id.clone(),
            again: (end - at).div_ceil(2),
            failed: covered.iter().map(|row| rows[*row].clone()).collect(),
        });
        let last_retry = if failed(end) { end - 1 } else { end };
        for (row, gone) in dropped.iter_mut().enumerate().take(end + 1).skip(at + 1) {
            *gone = row != last_retry && !(card && row == end);
        }
        at = end + 1;
    }
    if tries.is_empty() {
        return (rows, tries);
    }
    let mut gone = dropped.into_iter();
    let kept = rows
        .into_iter()
        .filter(|_| !gone.next().unwrap_or(false))
        .collect();
    (kept, tries)
}

/// Whether a turn is a failed call and nothing else: there is no work to fold behind a "Worked for"
/// line, and the failure's own line or card says what happened.
pub(crate) fn is_only_a_failure(turn: &[ChatRow]) -> bool {
    turn.iter().any(|row| is_transient(row))
        && turn
            .iter()
            .all(|row| is_transient(row) || matches!(row.role, ChatRole::User | ChatRole::System))
}

/// The line's sentences, by what stopped the calls it covers.
fn sentence(tries: &Tries, agent: &str) -> String {
    let mut kinds: Vec<&str> = tries
        .failed
        .iter()
        .map(|row| classify_api_error(&message_text(row)).0)
        .collect();
    kinds.dedup();
    let what = match kinds.as_slice() {
        ["overloaded"] => format!("{agent} was busy."),
        ["offline"] | ["refused"] => format!("{agent} couldn't be reached."),
        ["lost"] => format!("The connection to {agent} dropped."),
        ["stalled"] => format!("{agent}'s reply stopped arriving."),
        ["server"] => format!("{agent}'s service had a problem."),
        _ => format!("{agent} couldn't answer."),
    };
    match tries.again {
        1 => format!("{what} Ghostex tried again once."),
        again => format!("{what} Ghostex tried again {again} times."),
    }
}

/// `apiError.tries` on the drawn row of each failure's line: its sentences (`label`), and the times
/// and the agent's own words of the calls it covers (`details`).
pub(crate) fn draw_tries(
    items: &mut [TranscriptItem],
    tries: &[Tries],
    agent: &str,
    masked: bool,
    context: &ChatContext,
) {
    if tries.is_empty() {
        return;
    }
    for message in items
        .iter_mut()
        .flat_map(crate::transcript::sent_message::messages_mut)
    {
        let Some(tries) = message["id"]
            .as_str()
            .and_then(|id| tries.iter().find(|tries| tries.id == id))
        else {
            continue;
        };
        if !message["apiError"].is_object() {
            continue;
        }
        // Calls that failed in the same words share them, behind the times they failed at.
        let mut told: Vec<(Vec<String>, String)> = Vec::new();
        for row in &tries.failed {
            let time = message_time(row.timestamp, context)["label"]
                .as_str()
                .map(str::to_string);
            let words = message_text(row);
            match told.last_mut() {
                Some((times, last)) if *last == words => times.extend(time),
                _ => told.push((time.into_iter().collect(), words)),
            }
        }
        let details: Vec<String> = told
            .into_iter()
            .map(|(times, words)| match times.as_slice() {
                [] => words,
                times => format!("{}\n{words}", times.join(", ")),
            })
            .collect();
        let mut drawn = json!({ "label": sentence(tries, agent), "details": details });
        if masked {
            crate::transcript::screen_mask::mask_model(&mut drawn);
        }
        std::sync::Arc::make_mut(message)["apiError"]["tries"] = drawn;
    }
}
