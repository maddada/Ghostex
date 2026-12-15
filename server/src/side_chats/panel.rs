//! The `sideChats` chat field: a session's side chats, as its chat's Side chats pill lists them.
//!
//! CDXC:SideChats 2026-11-02 WHY:
//! The coordinator supervisor's tick rebuilds this cache and republishes the main session's chat when its side chats changed, the way it does the Workers panel (coordinators/panel.rs); the frame builders only read the cache because they run under the stream's emit lock. Absent on a frame means unchanged, so a builder that leaves it out never blanks the pill; a main session whose last side chat went away gets an empty list once.
//! SEE-ALSO: server/src/server/coordinator_runtime.rs (the tick), server/src/session_chat_follower/frames.rs and session_chat_read.rs (carry it), packages/gx-chat-core/src/extras/side_chats.rs (the pill).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::launch::PARENT_KEY;
use crate::domain::DomainRepository;
use crate::presentation::{now_iso, presentation_activity, shown_lifecycle_state};

type SessionKey = (String, String);

/// What the frames carry: each main session's list, and each side chat's main session.
#[derive(Default)]
struct Cache {
    lists: HashMap<SessionKey, Value>,
    parents: HashMap<SessionKey, Value>,
    last_scan: Option<SideChatScanStamp>,
}

struct SideChatScanStamp {
    db_path: String,
    db_stamp: crate::presentation::DbFileStamp,
    sessions_write_gen: u64,
    presentation_rev_gen: u64,
    has_working_side_chat: bool,
    has_provisional_title: bool,
    next_snooze_deadline_ms: Option<i64>,
}

struct SideChatScan {
    by_parent: HashMap<SessionKey, Vec<Value>>,
    parents: HashMap<SessionKey, Value>,
    has_provisional_title: bool,
    next_snooze_deadline_ms: Option<i64>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

/// One side chat's row: what the pill's list shows and what its dot reads.
fn build_row(session: &Value, generated_at: &str) -> Value {
    // A Native side chat whose idle agent Ghostex stopped is listed like an idle one, never
    // "Sleeping" (CDXC:SessionSleep 2026-11-27 in presentation/session_attributes.rs).
    let lifecycle = shown_lifecycle_state(session);
    let running = lifecycle == "running";
    let activity = presentation_activity(session, generated_at);
    let mut row = json!({
        "projectId": session.get("projectId").cloned().unwrap_or(Value::Null),
        "sessionId": session.get("sessionId").cloned().unwrap_or(Value::Null),
        "title": super::side_chat_title(session)
            .unwrap_or_else(|| crate::coordinators::session_title_of(session)),
        "working": running && activity == "working",
        "lifecycleState": lifecycle,
        "createdAt": session.get("createdAt").cloned().unwrap_or(Value::Null),
    });
    if crate::session_approval::session_awaits_approval(session, generated_at) {
        row["needsApproval"] = json!(true);
    } else if running && crate::session_approval::session_has_question(session) {
        row["needsAnswer"] = json!(true);
    }
    // A reply the user has not seen yet, like the sidebar's finished-turn attention.
    if running && activity == "attention" {
        row["unread"] = json!(true);
    }
    row
}

/// Every side chat on this computer, by its main session, oldest first. Returns `Err` when
/// SQLite fails to read side chats or their parents so callers preserve the last good panels.
fn side_chats_by_parent(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Result<SideChatScan, ()> {
    let generated_at = now_iso();
    let scan_now_ms = crate::presentation::now_ms();
    let mut by_parent: HashMap<SessionKey, Vec<Value>> = HashMap::new();
    let mut parents: HashMap<SessionKey, Value> = HashMap::new();
    let mut parent_titles: HashMap<SessionKey, (String, bool)> = HashMap::new();
    let mut has_provisional_title = false;
    let mut next_snooze_deadline_ms: Option<i64> = None;
    // The partial `idx_sessions_side_chats` (migration 0064) serves this only while its `WHERE`
    // matches this one word for word; without it every tick reads every session's JSON.
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT * FROM sessions WHERE instr(runtimeSettingsJson, '\"{PARENT_KEY}\"') > 0 ORDER BY createdAt"
        ))
        .map_err(|_| ())?;
    let rows = statement
        .query_map([], crate::domain::session_row_from_sql)
        .map_err(|_| ())?;
    for row in rows {
        let row = row.map_err(|_| ())?;
        let Ok(session) = crate::domain::session_from_row(&repository.server_id, row) else {
            continue;
        };
        let (Some(project_id), Some(parent)) = (
            session.get("projectId").and_then(Value::as_str),
            super::parent_of(&session),
        ) else {
            continue;
        };
        let parent_key = (project_id.to_string(), parent.clone());
        let (parent_title, parent_provisional) =
            if let Some(cached) = parent_titles.get(&parent_key) {
                cached.clone()
            } else {
                let parent_session = repository
                    .get_session(project_id, &parent)
                    .map_err(|_| ())?;
                let provisional = parent_session.as_ref().is_some_and(|parent_session| {
                    crate::presentation::pending_session_rename_title(parent_session, scan_now_ms)
                        .is_some()
                });
                let title = parent_session
                    .as_ref()
                    .map(crate::coordinators::session_title_of)
                    .unwrap_or_default();
                parent_titles.insert(parent_key.clone(), (title.clone(), provisional));
                (title, provisional)
            };
        if parent_provisional
            || (super::side_chat_title(&session).is_none()
                && crate::presentation::pending_session_rename_title(&session, scan_now_ms)
                    .is_some())
        {
            has_provisional_title = true;
        }
        if let Some(deadline) = crate::session_chat_open_questions::next_question_snooze_deadline_ms(
            &session,
            scan_now_ms,
        ) {
            next_snooze_deadline_ms =
                Some(next_snooze_deadline_ms.map_or(deadline, |current| current.min(deadline)));
        }
        if let Some(session_id) = session.get("sessionId").and_then(Value::as_str) {
            parents.insert(
                (project_id.to_string(), session_id.to_string()),
                json!({ "sessionId": parent, "title": parent_title }),
            );
        }
        by_parent
            .entry(parent_key)
            .or_default()
            .push(build_row(&session, &generated_at));
    }
    Ok(SideChatScan {
        by_parent,
        parents,
        has_provisional_title,
        next_snooze_deadline_ms,
    })
}

/// Rebuilds every main session's side chat list and every side chat's main session, and returns
/// the sessions whose chat must be sent again.
pub(crate) fn refresh_side_chat_panels(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Vec<SessionKey> {
    let db_path = db
        .path()
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    let sessions_write_gen = crate::domain::sessions_write_generation();
    let presentation_rev_gen = crate::presentation::presentation_revision_write_generation();
    let db_stamp = db_path
        .as_deref()
        .map(crate::presentation::DbFileStamp::read);
    let now_ms = crate::presentation::now_ms();
    if let (Some(db_path), Some(db_stamp), true) =
        (db_path.as_deref(), db_stamp.as_ref(), db.is_autocommit())
    {
        if let Ok(cache) = cache().lock() {
            if let Some(last) = cache.last_scan.as_ref() {
                if !last.has_working_side_chat
                    && !last.has_provisional_title
                    && last
                        .next_snooze_deadline_ms
                        .is_none_or(|deadline| now_ms < deadline)
                    && last.db_path == db_path
                    && &last.db_stamp == db_stamp
                    && last.sessions_write_gen == sessions_write_gen
                    && last.presentation_rev_gen == presentation_rev_gen
                {
                    return Vec::new();
                }
            }
        }
    }
    let Ok(SideChatScan {
        by_parent: built,
        parents,
        has_provisional_title,
        next_snooze_deadline_ms,
    }) = side_chats_by_parent(db, repository)
    else {
        return Vec::new();
    };
    let has_working_side_chat = built.values().any(|rows| {
        rows.iter()
            .any(|row| row.get("working").and_then(Value::as_bool) == Some(true))
    });
    let Ok(mut cache) = cache().lock() else {
        return Vec::new();
    };
    if let (Some(db_path), Some(db_stamp), true) = (db_path, db_stamp, db.is_autocommit()) {
        cache.last_scan = Some(SideChatScanStamp {
            db_path,
            db_stamp,
            sessions_write_gen,
            presentation_rev_gen,
            has_working_side_chat,
            has_provisional_title,
            next_snooze_deadline_ms,
        });
    } else {
        cache.last_scan = None;
    }
    let mut changed = Vec::new();
    for (key, rows) in &built {
        let value = Value::Array(rows.clone());
        if cache.lists.get(key) != Some(&value) {
            cache.lists.insert(key.clone(), value);
            changed.push(key.clone());
        }
    }
    // A main session whose last side chat went away publishes an empty list once.
    let gone = cache
        .lists
        .iter()
        .filter(|(key, value)| {
            !built.contains_key(*key) && value.as_array().is_some_and(|rows| !rows.is_empty())
        })
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    for key in gone {
        cache.lists.insert(key.clone(), json!([]));
        changed.push(key);
    }
    for (key, parent) in &parents {
        if cache.parents.get(key) != Some(parent) {
            changed.push(key.clone());
        }
    }
    cache.parents = parents;
    changed.sort();
    changed.dedup();
    changed
}

/// The cached list for one main session, as `/api/listSideChats` returns it.
pub(crate) fn cached_side_chats(project_id: &str, session_id: &str) -> Vec<Value> {
    cache()
        .lock()
        .ok()
        .and_then(|cache| {
            cache
                .lists
                .get(&(project_id.to_string(), session_id.to_string()))
                .and_then(Value::as_array)
                .cloned()
        })
        .unwrap_or_default()
}

/// Adds `sideChats` to a chat frame or read result of a session that has had side chats, and
/// `sideChatOf` (its main session's id and title) to one of a side chat.
pub fn insert_side_chats(frame: &mut Map<String, Value>, project_id: &str, session_id: &str) {
    let Ok(cache) = cache().lock() else {
        return;
    };
    let key = (project_id.to_string(), session_id.to_string());
    if let Some(value) = cache.lists.get(&key) {
        frame.insert("sideChats".to_string(), value.clone());
    }
    if let Some(parent) = cache.parents.get(&key) {
        frame.insert("sideChatOf".to_string(), parent.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_question_card_marks_a_side_chat_without_changing_its_count() {
        let prompt = json!({
            "kind": "question",
            "questions": [{ "question": "Which one?", "multiSelect": false, "options": [{ "label": "A" }] }],
        });
        let mut session = json!({
            "projectId": "p", "sessionId": "side", "lifecycleState": "running",
            "runtimeSettings": {
                "activity": "attention",
                "agentActivity": { "activity": "attention", "sessionChatPrompt": prompt.to_string() },
            },
        });
        let now = "2026-11-01T00:00:00.000Z";
        let row = build_row(&session, now);
        assert_eq!(row["needsAnswer"], true);
        assert!(row.get("needsApproval").is_none());
        assert_eq!(
            crate::session_chat_async_questions::pending_question_count(&session),
            0
        );
        assert_eq!(
            crate::session_chat_open_questions::open_question_count(&session),
            0
        );

        session["runtimeSettings"]["sessionChatAsyncQuestionIds"] = json!(["counted-question"]);
        session["runtimeSettings"]["agentActivity"]["sessionChatPrompt"] = json!(
            json!({ "kind": "approval", "tool": "Bash", "summary": "Run checks" }).to_string()
        );
        let row = build_row(&session, now);
        assert_eq!(row["needsApproval"], true);
        assert!(row.get("needsAnswer").is_none());
        assert_eq!(
            crate::session_chat_async_questions::pending_question_count(&session),
            1
        );

        session["lifecycleState"] = json!("sleeping");
        let row = build_row(&session, now);
        assert!(row.get("needsAnswer").is_none());
        assert!(row.get("needsApproval").is_none());
    }
}
