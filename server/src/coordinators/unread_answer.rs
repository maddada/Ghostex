//! An answer the user has not opened yet stays unread while its chat works on a message that is
//! not the user's (a thread's report, a note) and ends that turn quietly.
//!
//! CDXC:Notifications 2026-12-30 DECISION: the user's yes to GitHub #3376 ("your answer stays in view when reports arrive") comes with: an answer to the user is never marked as seen by a report. The turn a report starts takes the chat out of its unread state, and its quiet end (quiet_turn_end.rs) stored the chat as seen, so the dot and the unread Notifications row of the answer before it were gone. The chat now goes back to the same unread turn: the attention keeps its id, so no client rings for it again. It is over when the user opens the chat, writes to it or stops it, or when a new finished turn is announced.
//! SEE-ALSO: server/src/agents/idle_compaction.rs `quiet_compaction_turn_end` (the same for a compaction Ghostex starts), server/src/notification_feed/producer.rs.

use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::session_status::{
    is_turn_complete_attention, parse_iso_ms, working_started_ms, ActivityUpdate,
    TURN_COMPLETE_ATTENTION_SOURCE,
};

/// The session's runtime setting `{ "eventId"?, "since", "sentAt" }`: the unread turn's attention,
/// when the first message that is not the user's went out over it, and the newest one. Without
/// `eventId` the user wrote meanwhile, which counts as seen.
const UNREAD_ANSWER_KEY: &str = "unreadAnswer";
/// How long after the newest such message the turn it starts may begin.
const TURN_START_WINDOW_MS: i64 = 60_000;
/// Room between gxserver's clock at the send and the agent's own report of its start.
const CLOCK_SLACK_MS: i64 = 2_000;

fn mark(session: &Value) -> Option<&Value> {
    session
        .pointer("/runtimeSettings")?
        .get(UNREAD_ANSWER_KEY)
        .filter(|mark| mark.is_object())
}

/// The unread turn's attention id, for a turn that began at `started_ms`.
fn unread_event(session: &Value, started_ms: i64) -> Option<&str> {
    let mark = mark(session)?;
    let ms = |key: &str| mark.get(key)?.as_str().and_then(parse_iso_ms);
    let (since, sent) = (ms("since")?, ms("sentAt")?);
    (started_ms >= since - CLOCK_SLACK_MS && started_ms <= sent + TURN_START_WINDOW_MS)
        .then(|| mark.get("eventId")?.as_str())
        .flatten()
}

/// What the mark becomes when a message goes to `session` at `now`; `None` leaves it as it is.
fn mark_after_send(session: &Value, users: bool, internal: bool, now: &str) -> Option<Value> {
    let held = mark(session);
    if users {
        return held.map(|_| json!({ "since": now, "sentAt": now }));
    }
    if !internal {
        return None;
    }
    let activity = session.pointer("/runtimeSettings/agentActivity");
    if is_turn_complete_attention(activity) {
        let id = activity?.get("attentionEventId")?.as_str()?;
        return Some(json!({ "eventId": id, "since": now, "sentAt": now }));
    }
    // One more while the chat works on the last: it may get a turn of its own after it.
    let mut held = held.filter(|mark| mark.get("eventId").is_some())?.clone();
    held["sentAt"] = json!(now);
    Some(held)
}

/// Called right before `text` goes to the agent of `session`. `users`: one of the user's own
/// callers sent it. The mark is written alone, so a turn end stored at the same moment keeps its
/// own change. Returns whether the user wrote to a chat whose unread answer was still held, which
/// makes its Notifications row read.
pub(crate) fn note_send(db: &Connection, session: &Value, text: &str, users: bool) -> bool {
    let internal = !users && super::is_internal_coordinator_wake_text(text);
    let Some(mark) = mark_after_send(session, users, internal, &crate::domain::now_iso()) else {
        return false;
    };
    let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let _ = db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{}'), ?3, json(?4)) WHERE projectId = ?1 AND sessionId = ?2",
        params![
            id("projectId"),
            id("sessionId"),
            format!("$.{UNREAD_ANSWER_KEY}"),
            mark.to_string()
        ],
    );
    users
}

/// Puts a chat whose turn `update` ends quietly back to the unread turn it was in before. Called
/// after everything that may store that end as seen.
pub(crate) fn keep_answer_unread(session: &Value, update: &mut ActivityUpdate) {
    let is = |value: &Value, key: &str| value.get(key) == Some(&Value::Bool(true));
    let stored = session.pointer("/runtimeSettings/agentActivity");
    if update.previous_activity != "working"
        || update.activity.get("activity").and_then(Value::as_str) != Some("idle")
        || update.activity.get("sessionChatPrompt").is_some()
        || is(&update.activity, "userInterrupted")
        || stored.is_some_and(|stored| is(stored, "userInterrupted"))
    {
        return;
    }
    let Some(id) = working_started_ms(stored).and_then(|at| unread_event(session, at)) else {
        return;
    };
    if let Some(activity) = update.activity.as_object_mut() {
        activity.insert("activity".to_string(), json!("attention"));
        activity.insert("attentionEventId".to_string(), json!(id));
        activity.insert(
            "attentionSource".to_string(),
            json!(TURN_COMPLETE_ATTENTION_SOURCE),
        );
        activity.insert("isAcknowledged".to_string(), json!(false));
    }
    update.entered_attention = false;
}

/// Drops the mark from the runtime settings `activity` is stored with, once the chat is neither
/// at work nor in that unread turn.
pub(crate) fn forget_seen_answer(runtime_settings: &mut Map<String, Value>, activity: &Value) {
    let Some(mark) = runtime_settings.get(UNREAD_ANSWER_KEY) else {
        return;
    };
    let same_turn = is_turn_complete_attention(Some(activity))
        && activity.get("attentionEventId") == mark.get("eventId");
    if activity.get("activity").and_then(Value::as_str) != Some("working") && !same_turn {
        runtime_settings.remove(UNREAD_ANSWER_KEY);
    }
}

/// Whether a chat leaving its attention starts the turn of a message that is not the user's, so
/// its Notifications row stays unread (`session` as stored after the change).
pub(crate) fn report_turn_keeps_unread(session: &Value, previous: &str, next: &str) -> bool {
    previous == "attention"
        && next == "working"
        && unread_event(session, chrono::Utc::now().timestamp_millis()).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: &str = "2026-12-30T08:00:00.000Z";
    const T1: &str = "2026-12-30T08:00:01.000Z";

    fn session(activity: Value, mark: Option<Value>) -> Value {
        let mut session = json!({ "runtimeSettings": { "agentActivity": activity } });
        if let Some(mark) = mark {
            session["runtimeSettings"][UNREAD_ANSWER_KEY] = mark;
        }
        session
    }

    fn quiet_end() -> ActivityUpdate {
        ActivityUpdate {
            activity: json!({ "activity": "idle", "isAcknowledged": true }),
            entered_attention: false,
            last_active_at: None,
            previous_activity: "working".to_string(),
        }
    }

    /// GitHub #3376: the dot of an unread answer went out when a report was answered with "ok".
    #[test]
    fn a_report_turn_goes_back_to_the_unread_answer() {
        let unread = json!({ "activity": "attention", "attentionSource": "turnComplete", "attentionEventId": "a1", "isAcknowledged": false });
        let mark = mark_after_send(&session(unread, None), false, true, T0).expect("mark");
        let working = json!({ "activity": "working", "workingStartedAt": T1 });
        let running = session(working.clone(), Some(mark.clone()));

        let mut update = quiet_end();
        keep_answer_unread(&running, &mut update);
        assert!(is_turn_complete_attention(Some(&update.activity)));
        assert_eq!(update.activity["attentionEventId"], "a1");
        assert!(!update.entered_attention);
        let mut settings = running["runtimeSettings"]
            .as_object()
            .cloned()
            .expect("settings");
        forget_seen_answer(&mut settings, &update.activity);
        assert!(settings.contains_key(UNREAD_ANSWER_KEY));

        // The user wrote meanwhile, or stopped the turn.
        let wrote = mark_after_send(&running, true, false, T1).expect("mark");
        let mut update = quiet_end();
        keep_answer_unread(&session(working, Some(wrote)), &mut update);
        assert_eq!(update.activity["activity"], "idle");
        let stopped =
            json!({ "activity": "working", "workingStartedAt": T1, "userInterrupted": true });
        let mut update = quiet_end();
        keep_answer_unread(&session(stopped, Some(mark)), &mut update);
        assert_eq!(update.activity["activity"], "idle");
        // The user opened the chat.
        forget_seen_answer(&mut settings, &update.activity);
        assert!(!settings.contains_key(UNREAD_ANSWER_KEY));
    }

    #[test]
    fn a_read_chat_gets_no_mark() {
        let read = json!({ "activity": "idle", "isAcknowledged": true });
        assert!(mark_after_send(&session(read, None), false, true, T0).is_none());
    }
}
