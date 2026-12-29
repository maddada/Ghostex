//! The count of open questions on the session's record.

use super::*;

/// Where a session's open questions are kept.
pub(crate) const RUNTIME_KEY: &str = "sessionChatOpenQuestions";

/// How many questions wait on the user in this session, as last recorded.
///
/// Any id currently put off For later (with an unexpired snooze or no end), removed, or opened is
/// excluded even if the stored `sessionChatOpenQuestions` record has not been refreshed from the
/// transcript yet, so snoozed asks never feed the pink dot until their snooze ends.
pub(crate) fn open_question_count(session: &Value) -> usize {
    if crate::autopilot::never_asks(session) {
        return 0;
    }
    recorded_count(session, "ids", "count", &read_ping_question_ids(session))
}

/// The forms and pages this session's Inbox lists as waiting, as last recorded: not the ones put
/// off For later, removed or opened.
pub(crate) fn open_question_ids(session: &Value) -> Vec<String> {
    if crate::autopilot::never_asks(session) {
        return Vec::new();
    }
    let skipped: HashSet<String> = [
        later_ids(session),
        removed_ids(session),
        opened_ids(session),
    ]
    .concat()
    .into_iter()
    .collect();
    session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}/ids"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| !skipped.contains(*id))
        .map(str::to_string)
        .collect()
}

/// How many of [`open_question_count`] were asked after the user's latest message in the chat
/// (`OpenAsker::latest_turn`), as last recorded and filtered the same way; `None` when the record
/// predates `latestIds` (written by an older gxserver, here or on a connected computer).
///
/// CDXC:VoiceMode 2026-12-23 WHY: the voice agent announces a finished turn as waiting on a question only for the questions of that turn, the rule the notifications already follow ("Questions from earlier turns never notify again", the Notifications DECISION at the top of this file). What it lists counts every open question, as the pink dot does (`ForYou` in voice_agent/sessions.rs).
pub(crate) fn latest_open_question_count(session: &Value) -> Option<usize> {
    if crate::autopilot::never_asks(session) {
        return Some(0);
    }
    let Some(record) = session.pointer(&format!("/runtimeSettings/{RUNTIME_KEY}")) else {
        return Some(0);
    };
    record.get("latestIds")?;
    Some(recorded_count(session, "latestIds", "latestCount", &[]))
}

/// The record's `count_key`, less the ids of `ids_key` put off For later (with an unexpired
/// snooze or no end), removed or opened, and those in `read` (the Inbox's pings marked read).
fn recorded_count(session: &Value, ids_key: &str, count_key: &str, read: &[String]) -> usize {
    let count = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}/{count_key}"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    if count == 0 {
        return 0;
    }
    let Some(ids) = session
        .pointer(&format!("/runtimeSettings/{RUNTIME_KEY}/{ids_key}"))
        .and_then(Value::as_array)
    else {
        return count;
    };
    if ids.is_empty() {
        return 0;
    }
    let later = later_ids(session);
    let removed = removed_ids(session);
    let opened = opened_ids(session);
    let remaining = ids
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| {
            !later.iter().any(|skip| skip == id)
                && !removed.iter().any(|skip| skip == id)
                && !opened.iter().any(|skip| skip.eq_ignore_ascii_case(id))
                && !read.iter().any(|skip| skip.eq_ignore_ascii_case(id))
                && !crate::session_chat_resources::is_page_answered_immediately(id)
        })
        .count();
    if remaining == 0 {
        0
    } else if remaining == ids.len() {
        count
    } else {
        remaining.min(count)
    }
}

/// The `sessionChatOpenQuestions` record for `open`: every open form and page (`ids`, `count`),
/// and those asked after the user's latest message (`latestIds`, `latestCount`, read by
/// [`latest_open_question_count`]).
///
/// CDXC:Coordinators 2026-12-06 WHY:
/// A status (a page that asks nothing) is left out: the user picked "a small gray number for
/// statuses next to the pink pings. No sound, no notification", the pink count staying asks only
/// (Q648; the decision is in gx-chat-core's extras/inbox_statuses.rs).
pub(super) fn open_questions_record(open: &[OpenAsker]) -> Value {
    let asks = || open.iter().filter(|asker| !asker.seen_only);
    let latest = || asks().filter(|asker| asker.latest_turn);
    json!({
        "ids": asks().map(|asker| asker.id.as_str()).collect::<Vec<_>>(),
        "count": asks().map(OpenAsker::count).sum::<usize>(),
        "latestIds": latest().map(|asker| asker.id.as_str()).collect::<Vec<_>>(),
        "latestCount": latest().map(OpenAsker::count).sum::<usize>(),
    })
}

/// Records (or, with `None`, clears) the session's open questions and tells every client.
pub(super) fn write_record(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    record: Option<&Value>,
) -> anyhow::Result<()> {
    let changed = match record {
        Some(record) => db.execute(
            r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.sessionChatOpenQuestions', json(?3))
            WHERE projectId = ?1 AND sessionId = ?2"#,
            rusqlite::params![project_id, session_id, record.to_string()],
        )?,
        None => db.execute(
            r#"UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.sessionChatOpenQuestions')
            WHERE projectId = ?1 AND sessionId = ?2
            AND json_extract(runtimeSettingsJson, '$.sessionChatOpenQuestions') IS NOT NULL"#,
            rusqlite::params![project_id, session_id],
        )?,
    };
    if changed > 0 {
        let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
        crate::server::schedule_presentation_session_delta(
            state,
            db,
            &repository,
            project_id,
            session_id,
        )?;
    }
    Ok(())
}
