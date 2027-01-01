//! The lists of ids and the times a chat's settings keep under one key.

use super::*;

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// The question and page lists of one queue frame, with the same expiry instant for both snooze
/// fields.
pub(crate) struct FrameLists {
    pub later: Vec<String>,
    pub until: Value,
    pub reminded: Vec<String>,
    pub removed: Vec<String>,
    pub starred: Vec<String>,
    pub opened: Vec<String>,
    pub pings: Vec<String>,
}
pub(crate) fn frame_lists(runtime: &Value) -> FrameLists {
    let list =
        |key: &str| serde_json::from_value::<Vec<String>>(runtime[key].clone()).unwrap_or_default();
    let mut later = list(LATER_KEY);
    let expired = expired(Some(&runtime[LATER_UNTIL_KEY]));
    later.retain(|id| !expired.contains(id));
    let until = ends_of(&later, &runtime[LATER_UNTIL_KEY]);
    FrameLists {
        later,
        until,
        reminded: list(REMINDED_KEY),
        removed: list(REMOVED_KEY),
        starred: list(STARRED_KEY),
        opened: list(OPENED_KEY),
        pings: list(READ_PINGS_KEY),
    }
}

pub(super) fn read_id_list(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
) -> Vec<String> {
    read_setting(db, project_id, session_id, key)
        .and_then(|list| serde_json::from_value(list).ok())
        .unwrap_or_default()
}

pub(crate) fn emit_id_list_changed(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    crate::session_chat_queue::bump_inbox_version(project_id, session_id);
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    if let Ok(Some(session)) = repository.get_session(project_id, session_id) {
        send_lists(state, &session);
    }
}

/// Sends an open chat its current lists.
///
/// CDXC:Snooze 2027-01-01 WHY: the prompt's frame needs a live follower, which a sleeping chat has
/// not: a form snoozed or brought back there stayed as it was on every other client, and on this one
/// once it was opened again.
pub(super) fn send_lists(state: &AppState, session: &Value) {
    if crate::session_chat_follower::is_session_chat_followable_session(session) {
        crate::session_chat_interactive::emit_session_chat_prompt_state_frame(state, session);
    } else if let (Some(project_id), Some(session_id)) =
        (session["projectId"].as_str(), session["sessionId"].as_str())
    {
        crate::server::republish_session_chat(state, project_id, session_id);
    }
}

pub(super) fn write_id_list(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    ids: &[String],
) -> anyhow::Result<()> {
    let _ = write_id_list_changed(state, db, project_id, session_id, key, ids)?;
    Ok(())
}

pub(super) fn write_id_list_changed(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    ids: &[String],
) -> anyhow::Result<bool> {
    let changed = if ids.is_empty() {
        db.execute(
            &format!(
                r#"UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.{key}')
                WHERE projectId = ?1 AND sessionId = ?2
                AND json_extract(runtimeSettingsJson, '$.{key}') IS NOT NULL"#
            ),
            rusqlite::params![project_id, session_id],
        )?
    } else {
        db.execute(
            &format!(
                r#"UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{key}', json(?3))
                WHERE projectId = ?1 AND sessionId = ?2"#
            ),
            rusqlite::params![project_id, session_id, serde_json::to_string(ids)?],
        )?
    };
    if changed > 0 && db.is_autocommit() {
        emit_id_list_changed(state, db, project_id, session_id);
    }
    Ok(changed > 0)
}

fn read_timestamp_map(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
) -> HashMap<String, i64> {
    read_setting(db, project_id, session_id, key)
        .and_then(|val| val.as_object().cloned())
        .map(|map| {
            map.into_iter()
                .filter_map(|(id, ts)| {
                    let lower = id.trim().to_ascii_lowercase();
                    (!lower.is_empty()).then_some(ts.as_i64().map(|ms| (lower, ms)))?
                })
                .collect()
        })
        .unwrap_or_default()
}

fn write_timestamp_map(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    map: &HashMap<String, i64>,
) {
    let _ = if map.is_empty() {
        db.execute(
            &format!(
                "UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.{key}') WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id],
        )
    } else if let Ok(encoded) = serde_json::to_string(map) {
        db.execute(
            &format!(
                "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{key}', json(?3)) WHERE projectId = ?1 AND sessionId = ?2"
            ),
            rusqlite::params![project_id, session_id, encoded],
        )
    } else {
        return;
    };
}

pub(super) fn record_timestamp_entry(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    id: &str,
    at_ms: i64,
    keep_ids: &[String],
) {
    let lower = id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return;
    }
    let keep: HashSet<String> = keep_ids.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut map = read_timestamp_map(db, project_id, session_id, key);
    map.retain(|known, _| keep.contains(known));
    map.insert(lower, at_ms);
    write_timestamp_map(db, project_id, session_id, key, &map);
}

pub(super) fn remove_timestamp_entry(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    id: &str,
) {
    let lower = id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return;
    }
    let mut map = read_timestamp_map(db, project_id, session_id, key);
    if map.remove(&lower).is_some() {
        write_timestamp_map(db, project_id, session_id, key, &map);
    }
}

/// Per-id latest seen/dismissed/opened epoch ms for `(project_id, session_id)` (`lower_id -> ms`),
/// used by `session_chat_resources` to populate `ResourceEntry.settled_at_ms` (W172).
pub(crate) fn read_settled_timestamps(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> HashMap<String, i64> {
    let mut out = read_timestamp_map(db, project_id, session_id, OPENED_AT_KEY);
    for (id, at_ms) in read_timestamp_map(db, project_id, session_id, REMOVED_AT_KEY) {
        out.entry(id)
            .and_modify(|existing| *existing = (*existing).max(at_ms))
            .or_insert(at_ms);
    }
    out
}
