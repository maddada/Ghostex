//! An answer the user has not opened yet stays unread while its chat works on a message that is
//! not the user's (a thread's report, a note) and ends that turn quietly.
//!
//! CDXC:Notifications 2026-12-30 DECISION: the user's yes to GitHub #3376 ("your answer stays in view when reports arrive") comes with: an answer to the user is never marked as seen by a report. The turn a report starts takes the chat out of its unread state, and its quiet end (quiet_turn_end.rs) stored the chat as seen, so the dot and the unread Notifications row of the answer before it were gone. The chat now goes back to the same unread turn: the attention keeps its id, so no client rings for it again. It is over when the user opens the chat, writes to it or stops it, or when a new finished turn is announced. A chat opened while the turn still works counts as seen only if it is still in view when the turn ends: no client reports that opening.
//! SEE-ALSO: server/src/agents/idle_compaction.rs `quiet_compaction_turn_end` (the same for a compaction Ghostex starts), server/src/notification_feed/producer.rs.

use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::client_presence::ClientPresence;
use crate::session_status::{
    is_turn_complete_attention, parse_iso_ms, update_enters_turn_complete_attention,
    working_started_ms, ActivityUpdate, TURN_COMPLETE_ATTENTION_SOURCE,
};

/// The session's runtime setting, one of three:
/// - `{ "eventId", "since", "sentAt" }`: the unread turn's attention, since when it is held over
///   messages that are not the user's, and when the newest of them went out.
/// - `{ "pendingSince" }`: such a message went out while the chat worked on something else. It may
///   get a turn of its own right after, so the finished turn it waits behind is held.
/// - `{ "seenEventId" }`: the hold ended with the chat seen, so that turn's row is read.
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

fn mark_ms(mark: &Value, key: &str) -> Option<i64> {
    mark.get(key)?.as_str().and_then(parse_iso_ms)
}

fn held(event_id: &str, now: &str) -> Value {
    json!({ "eventId": event_id, "since": now, "sentAt": now })
}

/// The unread turn's attention id, for a turn that began at `started_ms`.
fn unread_event(session: &Value, started_ms: i64) -> Option<&str> {
    let mark = mark(session)?;
    let (since, sent) = (mark_ms(mark, "since")?, mark_ms(mark, "sentAt")?);
    (started_ms >= since - CLOCK_SLACK_MS && started_ms <= sent + TURN_START_WINDOW_MS)
        .then(|| mark.get("eventId")?.as_str())
        .flatten()
}

/// What the mark becomes when a message that is not the user's goes to `session` at `now`; `None`
/// leaves it as it is.
fn mark_after_send(session: &Value, now: &str) -> Option<Value> {
    let activity = session.pointer("/runtimeSettings/agentActivity")?;
    if is_turn_complete_attention(Some(activity)) {
        return Some(held(activity.get("attentionEventId")?.as_str()?, now));
    }
    if activity.get("activity").and_then(Value::as_str) != Some("working") {
        return None;
    }
    match mark(session) {
        Some(held) if held.get("eventId").is_some() => {
            let mut held = held.clone();
            held["sentAt"] = json!(now);
            Some(held)
        }
        _ => Some(json!({ "pendingSince": now })),
    }
}

/// Called right before `text` goes to the agent of `session`. `users`: one of the user's own
/// callers sent it. The mark is written alone, so a turn end stored at the same moment keeps its
/// own change. Returns the attention id of an answer that was held and that the user's message
/// makes seen.
pub(crate) fn note_send(
    db: &Connection,
    session: &Value,
    text: &str,
    users: bool,
) -> Option<String> {
    let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let path = format!("$.{UNREAD_ANSWER_KEY}");
    if users {
        super::news_seen(db, id("projectId"), id("sessionId"));
        let event = mark(session)?.get("eventId")?.as_str()?.to_string();
        let _ = db.execute(
            "UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, ?3) WHERE projectId = ?1 AND sessionId = ?2",
            params![id("projectId"), id("sessionId"), path],
        );
        return Some(event);
    }
    if super::is_internal_coordinator_wake_text(text) {
        let mark = mark_after_send(session, &crate::domain::now_iso())?;
        let _ = db.execute(
            "UPDATE sessions SET runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{}'), ?3, json(?4)) WHERE projectId = ?1 AND sessionId = ?2",
            params![id("projectId"), id("sessionId"), path, mark.to_string()],
        );
    }
    None
}

/// Puts a chat whose turn `update` ends quietly back to the unread turn it was in before. Called
/// after everything that may store that end as seen, and never for the user's own opening
/// (`acknowledge`).
pub(crate) fn keep_answer_unread(
    session: &Value,
    update: &mut ActivityUpdate,
    client_presence: Option<&ClientPresence>,
) {
    let is = |value: &Value, key: &str| value.get(key) == Some(&Value::Bool(true));
    let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let stored = session.pointer("/runtimeSettings/agentActivity");
    if update.previous_activity != "working"
        || update.activity.get("activity").and_then(Value::as_str) != Some("idle")
        || update.activity.get("sessionChatPrompt").is_some()
        || is(&update.activity, "userInterrupted")
        || stored.is_some_and(|stored| is(stored, "userInterrupted"))
    {
        return;
    }
    let Some(event) = working_started_ms(stored).and_then(|at| unread_event(session, at)) else {
        return;
    };
    if client_presence
        .is_some_and(|presence| presence.is_session_viewed(id("projectId"), id("sessionId")))
    {
        return;
    }
    if let Some(activity) = update.activity.as_object_mut() {
        activity.insert("activity".to_string(), json!("attention"));
        activity.insert("attentionEventId".to_string(), json!(event));
        activity.insert(
            "attentionSource".to_string(),
            json!(TURN_COMPLETE_ATTENTION_SOURCE),
        );
        activity.insert("isAcknowledged".to_string(), json!(false));
    }
    update.entered_attention = false;
}

/// Brings the mark in the runtime settings `update` is stored with in line with it.
pub(crate) fn follow_unread_answer(
    runtime_settings: &mut Map<String, Value>,
    update: &ActivityUpdate,
) {
    let Some(mark) = runtime_settings
        .get(UNREAD_ANSWER_KEY)
        .filter(|mark| mark.get("seenEventId").is_none())
    else {
        return;
    };
    let activity = &update.activity;
    // Still at work, or stopped at a question or an approval in the middle of it.
    match activity.get("activity").and_then(Value::as_str) {
        Some("working") => return,
        Some("attention") if !is_turn_complete_attention(Some(activity)) => return,
        _ => {}
    }
    // The turn that ends began before the newest message went out, so that one may still get a
    // turn of its own, which begins from now on.
    let one_waits = mark.get("pendingSince").is_some()
        || working_started_ms(runtime_settings.get("agentActivity"))
            .zip(mark_ms(mark, "sentAt"))
            .is_some_and(|(started, sent)| sent > started);
    let event = activity.get("attentionEventId").and_then(Value::as_str);
    let same_turn = is_turn_complete_attention(Some(activity))
        && event.is_some()
        && event == mark.get("eventId").and_then(Value::as_str);
    if same_turn && !one_waits {
        return;
    }
    let next = match event {
        Some(event)
            if one_waits && (same_turn || update_enters_turn_complete_attention(update)) =>
        {
            Some(held(event, &crate::domain::now_iso()))
        }
        _ if activity.get("activity").and_then(Value::as_str) == Some("idle") => mark
            .get("eventId")
            .map(|event| json!({ "seenEventId": event })),
        _ => None,
    };
    match next {
        Some(next) => runtime_settings.insert(UNREAD_ANSWER_KEY.to_string(), next),
        None => runtime_settings.remove(UNREAD_ANSWER_KEY),
    };
}

/// Whether a chat leaving its attention starts the turn of a message that is not the user's, so
/// its Notifications row stays unread (`session` as stored after the change).
pub(crate) fn report_turn_keeps_unread(session: &Value, previous: &str, next: &str) -> bool {
    previous == "attention"
        && next == "working"
        && unread_event(session, chrono::Utc::now().timestamp_millis()).is_some()
}

/// The attention id whose Notifications row is read now that a turn that held it ended with the
/// chat seen (`session` as stored after the change).
pub(crate) fn seen_with_turn_end<'a>(
    session: &'a Value,
    previous: &str,
    next: &str,
) -> Option<&'a str> {
    (previous == "working" && next == "idle")
        .then(|| mark(session)?.get("seenEventId")?.as_str())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: &str = "2026-01-02T08:00:00.000Z";
    const T1: &str = "2026-01-02T08:00:01.000Z";
    const T2: &str = "2026-01-02T08:00:05.000Z";

    fn session(activity: Value, mark: Option<Value>) -> Value {
        let mut session = json!({ "runtimeSettings": { "agentActivity": activity } });
        if let Some(mark) = mark {
            session["runtimeSettings"][UNREAD_ANSWER_KEY] = mark;
        }
        session
    }

    fn working(since: &str) -> Value {
        json!({ "activity": "working", "workingStartedAt": since })
    }

    fn unread(event: &str) -> Value {
        json!({ "activity": "attention", "attentionSource": "turnComplete", "attentionEventId": event, "isAcknowledged": false })
    }

    fn update(activity: Value, entered_attention: bool) -> ActivityUpdate {
        ActivityUpdate {
            activity,
            entered_attention,
            last_active_at: None,
            previous_activity: "working".to_string(),
        }
    }

    fn quiet_end() -> ActivityUpdate {
        update(json!({ "activity": "idle", "isAcknowledged": true }), false)
    }

    /// The mark `session` is stored with once `update` is applied.
    fn stored(session: &Value, update: &ActivityUpdate) -> Option<Value> {
        let mut settings = session["runtimeSettings"].as_object().cloned()?;
        follow_unread_answer(&mut settings, update);
        settings.get(UNREAD_ANSWER_KEY).cloned()
    }

    /// GitHub #3376: the dot of an unread answer went out when a report was answered with "ok".
    #[test]
    fn a_report_turn_goes_back_to_the_unread_answer() {
        let mark = mark_after_send(&session(unread("a1"), None), T0);
        let running = session(working(T1), mark.clone());
        let mut end = quiet_end();
        keep_answer_unread(&running, &mut end, None);
        assert!(is_turn_complete_attention(Some(&end.activity)));
        assert_eq!(end.activity["attentionEventId"], "a1");
        assert!(!end.entered_attention);
        assert_eq!(stored(&running, &end), mark);
        // One more report went out while it worked: its own turn starts from this end on.
        let twice = session(working(T1), mark_after_send(&running, T2));
        let renewed = stored(&twice, &end).expect("mark");
        assert_eq!(renewed["eventId"], "a1");
        assert!(renewed["sentAt"].as_str() > Some(T2));

        let stopped =
            json!({ "activity": "working", "workingStartedAt": T1, "userInterrupted": true });
        let stopped = session(stopped, mark);
        let mut end = quiet_end();
        keep_answer_unread(&stopped, &mut end, None);
        assert_eq!(end.activity["activity"], "idle");
        assert_eq!(stored(&stopped, &end), Some(json!({ "seenEventId": "a1" })));
    }

    /// A report that arrives while the coordinator works on the user's message and gets a turn of
    /// its own right after it put out the dot of the answer that turn had just given.
    #[test]
    fn a_report_waiting_behind_the_answer_holds_it() {
        let busy = session(working(T0), None);
        let busy = session(working(T0), mark_after_send(&busy, T1));
        let held = stored(&busy, &update(unread("a2"), true)).expect("mark");
        assert_eq!(held["eventId"], "a2");
        // The turn before it ended quietly: nothing to hold.
        assert_eq!(stored(&busy, &quiet_end()), None);
    }

    #[test]
    fn an_opened_chat_is_seen() {
        let read = json!({ "activity": "idle", "isAcknowledged": true });
        let old = mark_after_send(&session(unread("a1"), None), T0);
        assert!(mark_after_send(&session(read, old.clone()), T1).is_none());
        // Opened while the report's turn works (`acknowledge`, which nothing puts back).
        let running = session(working(T1), old);
        assert_eq!(
            stored(&running, &quiet_end()),
            Some(json!({ "seenEventId": "a1" }))
        );
    }
}
