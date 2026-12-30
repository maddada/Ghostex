use super::*;
use crate::session_chat_notice::{
    SessionChatTerminalNoticeSeverity, SessionChatTerminalNoticeSource,
};

fn notice(refused: RefusedRequest, text: &str) -> SessionChatTerminalNotice {
    SessionChatTerminalNotice::new(
        SESSION_CHAT_NOTICE_AGENT_ERROR,
        SessionChatTerminalNoticeSeverity::Error,
        SessionChatTerminalNoticeSource::Watchdog,
        "Claude could not finish",
    )
    .with_details(Some(text.to_string()))
    .with_refused(Some(refused))
}

fn claude() -> Value {
    json!({ "agentId": "claude", "runtimeSettings": { "agentName": "claude" } })
}

#[test]
fn a_full_chat_is_compacted_once_until_the_agent_works_again() {
    let session = claude();
    let full = notice(RefusedRequest::ChatFull, "Prompt is too long");
    let now = Utc::now();
    let minutes = chrono::Duration::minutes;
    let FullChat::Compact(first) = plan_full_chat(&session, &Value::Null, &full, None, now) else {
        panic!("a full chat is compacted first");
    };
    let stored = |recovery: &Value| json!({ "runtimeSettings": { "accountRecovery": recovery } });
    assert!(compaction_pending(&stored(&first)));
    let mut held_back = first.clone();
    held_back[REFUSED_SINCE] = json!((now - minutes(30)).to_rfc3339());
    assert!(!recovery_pending(&stored(&held_back)), "not silent forever");

    // Sent, and the Continue after it met the same refusal.
    let mut after = first.clone();
    after[COMPACTED_AT] = json!((now - minutes(30)).to_rfc3339());
    after["status"] = json!("resumed");
    settle(&mut after, false);
    let FullChat::Stop(stopped) = plan_full_chat(&session, &after, &full, None, now) else {
        panic!("a chat that is still full is left alone");
    };
    assert_eq!(stopped["status"], "needsAttention");
    assert!(!compaction_pending(&stored(&stopped)));
    assert!(failed_body(&stopped)
        .unwrap()
        .contains("could not be compacted"));
    assert!(stuck_reason(&stored(&stopped)).unwrap().contains("full"));

    // It worked for a while after the compaction: this is a new full chat.
    let worked = Some(now - minutes(5));
    assert!(matches!(
        plan_full_chat(&session, &after, &full, worked, now),
        FullChat::Compact(_)
    ));
    // Full again minutes after the compaction, whatever it answered in between.
    after[COMPACTED_AT] = json!((now - minutes(6)).to_rfc3339());
    assert!(matches!(
        plan_full_chat(&session, &after, &full, worked, now),
        FullChat::Stop(_)
    ));
    let again = notice(RefusedRequest::ChatFullAfterCompacting, "rapid refill");
    assert!(matches!(
        plan_full_chat(&session, &Value::Null, &again, None, now),
        FullChat::Stop(_)
    ));
}

#[test]
fn a_continuation_turned_away_after_the_compaction_is_still_sent() {
    let now = Utc::now();
    let FullChat::Compact(mut recovery) = plan_full_chat(
        &claude(),
        &Value::Null,
        &notice(RefusedRequest::ChatFull, "Prompt is too long"),
        None,
        now,
    ) else {
        panic!("a full chat is compacted first");
    };
    // Turned away before the compaction: that comes first, and its notice still says so.
    assert_eq!(before_continuing(&recovery), Before::Compact);
    assert!(!still_has_to_go_on(&recovery, || None));

    // Compacted, then turned away: the continuation is owed, without a second compaction.
    recovery[COMPACTED_AT] = json!(now.to_rfc3339());
    settle(&mut recovery, false);
    assert_eq!(before_continuing(&recovery), Before::AlreadyCompacted);
    let minute = chrono::Duration::minutes(1);
    assert!(still_has_to_go_on(&recovery, || None));
    assert!(still_has_to_go_on(&recovery, || Some(now - minute)));
    // The agent went on by itself, or the continuation went out.
    assert!(!still_has_to_go_on(&recovery, || Some(now + minute)));
    recovery["status"] = json!("resumed");
    settle(&mut recovery, false);
    assert!(!still_has_to_go_on(&recovery, || None));
}

#[test]
fn the_same_refused_request_is_tried_three_times() {
    let refused = |id: u32| {
        notice(
            RefusedRequest::Invalid,
            &format!("API Error: 400 tools.0: unknown field (request_id: \"req_{id}\")"),
        )
    };
    let now = Utc::now();
    let mut recovery = Value::Null;
    let mut tries = 0;
    let stopped = loop {
        let this = refused(tries);
        if let Some(stopped) = give_up_on_refusal(&mut recovery, &this, None, now) {
            break stopped;
        }
        let mut next = json!({ "status": "waiting", "attempt": tries });
        carry_over(&recovery, &mut next, &this);
        // A second look during the wait counts nothing.
        assert!(give_up_on_refusal(&mut next, &this, None, now).is_none());
        next["status"] = json!("resumed");
        next["lastAttemptAt"] = json!((now - chrono::Duration::minutes(5)).to_rfc3339());
        recovery = next;
        tries += 1;
        assert!(tries < 10, "never stops");
    };
    assert_eq!(tries, 3);
    assert_eq!(stopped[STOPPED_FOR], STOPPED_REFUSED);

    // An answer in between, or another refusal, starts over.
    let mut answered = recovery.clone();
    assert!(give_up_on_refusal(&mut answered, &refused(9), Some(now), now).is_none());
    let other = notice(RefusedRequest::Invalid, "API Error: 400 messages: empty");
    assert!(give_up_on_refusal(&mut recovery, &other, None, now).is_none());
}

#[test]
fn a_compaction_ends_a_full_chat_in_the_transcript() {
    let row = |value: Value| value.to_string();
    let full = row(json!({
        "type": "assistant", "isApiErrorMessage": true, "error": "invalid_request",
        "timestamp": "2026-12-30T10:00:00.000Z",
        "message": { "model": "<synthetic>", "content": [{ "type": "text", "text": "Prompt is too long" }] },
    }));
    let boundary = row(json!({
        "type": "system", "subtype": "compact_boundary", "timestamp": "2026-12-30T10:05:00.000Z",
    }));
    let open = |text: &str| super::super::api_errors::claude_open_failure_in(text);
    assert_eq!(
        open(&full).and_then(|failure| failure.refused()),
        Some(RefusedRequest::ChatFull)
    );
    assert!(open(&format!("{full}\n{boundary}")).is_none());
}

#[test]
fn only_a_compaction_after_the_stop_ends_it() {
    let dir = tempfile::tempdir().expect("a folder for the history files");
    let stuck_with_boundary_at = |name: &str, at: &str| {
        let path = dir.path().join(name);
        let boundary = json!({
            "type": "system", "subtype": "compact_boundary", "timestamp": at,
        });
        std::fs::write(&path, format!("{boundary}\n")).expect("write the history file");
        let mut session = claude();
        session["runtimeSettings"]["agentSessionPath"] = json!(path);
        session["runtimeSettings"]["accountRecovery"] = json!({
            "status": "needsAttention",
            STOPPED_FOR: STOPPED_FULL,
            "updatedAt": "2026-12-30T10:00:00+00:00",
        });
        stuck_reason(&session)
    };
    assert!(stuck_with_boundary_at("before.jsonl", "2026-12-30T09:59:00.000Z").is_some());
    assert_eq!(
        stuck_with_boundary_at("after.jsonl", "2026-12-30T10:01:00.000Z"),
        None
    );
}
