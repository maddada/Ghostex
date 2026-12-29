//! The user's answer to a question about resets, from any Inbox on any device.

use chrono::Utc;
use rusqlite::Connection;
use serde_json::json;

use super::record::{self, Answer, Saved};
use super::{pass, plan, words};
use crate::accounts::{runtime, store};
use crate::logging::{GxserverLogInput, LogLevel};
use crate::server::AppState;

/// What an answer led to, for the client that gave it.
pub(crate) struct Answered {
    /// Ghostex took the answer itself, so no message about it goes to Ghostex AI.
    pub(crate) handled: bool,
}

/// Whether `tag` is such a question, answered or not. Only the user answers it or takes the answer
/// back.
pub(crate) fn is_question(db: &Connection, project_id: &str, session_id: &str, tag: &str) -> bool {
    record::read(db)
        .asks
        .iter()
        .any(|ask| ask.is(project_id, session_id, tag))
}

/// Marks an alert read once none of its questions waits.
pub(super) fn quiet_alert(state: &AppState, db: &Connection, saved: &Saved, id: Option<String>) {
    let Some(id) = id.filter(|id| !saved.is_in_alert(id)) else {
        return;
    };
    if crate::notification_feed::store::mark_notification_read(db, &id).unwrap_or(0) > 0 {
        crate::notification_feed::broadcast_notification_feed_changed(state);
    }
}

/// Records an answered or put-away question. `words` is empty for Not needed. `button` says the
/// user gave it as an answer, not inside a message to Ghostex AI, which never spends a reset. A
/// `note` beside a yes that is no yes itself makes the answer their own words, so the answer uses no reset.
/// `None` when the to-do is no such question.
pub(crate) fn note_answered(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    tag: &str,
    words: &str,
    note: &str,
    button: bool,
) -> Option<Answered> {
    let (ask, answer) = {
        let _lock = record::lock();
        let mut saved = record::read(db);
        let ask = saved
            .asks
            .iter_mut()
            .find(|ask| ask.is(project_id, session_id, tag))?;
        let answer = if words.trim().is_empty() {
            Answer::Dismissed
        } else {
            button
                .then(|| words::answer_of(words, ask.auto_redeem))
                .flatten()
                .filter(|answer| !answer.uses() || crate::coordinators::note_agrees(note))
                .unwrap_or(Answer::Words)
        };
        ask.answer = Some(answer);
        ask.answered_at = Some(Utc::now().to_rfc3339());
        let alert = ask.notification_id.take();
        let ask = ask.clone();
        quiet_alert(state, db, &saved, alert);
        record::write(db, &saved).ok()?;
        (ask, answer)
    };
    let mut failed = None;
    if answer == Answer::Plan {
        failed = store::read(db)
            .and_then(|registry| {
                let snapshot = runtime::current_snapshot();
                let shown = pass::shown_now(&ask, &registry, &snapshot, Utc::now());
                plan::prepare(state, db, &ask, &shown)
            })
            .err();
    }
    let _ = state.logger.log(GxserverLogInput {
        level: if failed.is_some() {
            LogLevel::Warn
        } else {
            LogLevel::Info
        },
        event: "accountResetAnswered".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: failed.map(|error| error.message),
        details: Some(json!({
            "provider": ask.provider,
            "resets": ask.resets.len(),
            "answer": answer,
        })),
    });
    // At a limit already: the yes is acted on now, not at the next 5-minute look.
    if answer.uses() {
        crate::accounts::reset_watch::look_now();
    }
    Some(Answered {
        handled: !matches!(answer, Answer::Words | Answer::Dismissed),
    })
}

/// Mark as unread on an answered question: it is open again, and its answer no longer holds.
pub(crate) fn note_restored(db: &Connection, project_id: &str, session_id: &str, tag: &str) {
    let _lock = record::lock();
    let mut saved = record::read(db);
    let Some(ask) = saved
        .asks
        .iter_mut()
        .find(|ask| ask.is(project_id, session_id, tag))
    else {
        return;
    };
    ask.answer = None;
    ask.answered_at = None;
    let _ = record::write(db, &saved);
}
