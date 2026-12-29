//! The main coordinator of each project on this computer: the one agents contact by default when
//! they want something from that project (`ghostex agents send --main-coordinator`), and the one
//! Chief of Staff hands a project's work to.
//!
//! CDXC:Coordinators 2026-12-29 DECISION:
//! User, with two gold crowns in one project of the sidebar: "how is there 2 main coordinators here in sidebar for ghostex project this is wrong". A project the sidebar shows as one has one main coordinator across its computers and folders, which supersedes "for that machine" of 2026-11-10 below for those projects. What is kept here stays this computer's own pick; which of the computers' picks leads is worked out from them (packages/gx-core/src/main_coordinators.rs, joined_main.rs), by when the user picked it (`mainCoordinatorPicked:<projectId>`). A main one that Ghostex filled in has no such time, so it never beats one the user picked.
//!
//! CDXC:Coordinators 2026-11-10 DECISION:
//! User: "we need ability to set 1 coordinator for each project as a main coordinator for that machine. first one created in a project per machine gets this label but i should be able to give it to another coordinator on that machine by right clicking on it. this just helps agents know which coordinator to contact". One main per project per gxserver. The user's pick is kept in `metadata` (`mainCoordinator:<projectId>`); without a pick that still stands, the oldest coordinator of the project that is not closed is the main one, and that answer is kept as the pick. So the first coordinator created in a project gets the label, an install that had coordinators before gets the oldest one, and closing or deleting the main one passes the label to the oldest one left (none left: no main). Chief of Staff and GBot chats are never a project's main coordinator.
//! SEE-ALSO: server/src/ghostex_cli/agents/main_coordinator.rs (the CLI that reaches it), packages/gx-core/src/sidebar_menu/session.rs ("Make Main Coordinator" in the Coordinator submenu), apps/mobile/app/src/screens/sessions-screen/use-sessions-screen-menus.tsx (the phone's long-press item).

use std::borrow::Borrow;
use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::records::{list_coordinators, now_iso, sql_error, CoordinatorRecord, SessionKey};
use crate::domain::{DomainRepository, DomainStateError};

const KEY_PREFIX: &str = "mainCoordinator:";
/// The session the user made main, with when in the row's `updatedAt`. It counts only while that
/// session is still the main one.
const PICKED_KEY_PREFIX: &str = "mainCoordinatorPicked:";

fn stored(db: &Connection, project_id: &str) -> Option<String> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [format!("{KEY_PREFIX}{project_id}")],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

fn store(db: &Connection, project_id: &str, session_id: &str) -> Result<(), DomainStateError> {
    write(db, KEY_PREFIX, project_id, session_id, &now_iso())
}

fn write(
    db: &Connection,
    prefix: &str,
    project_id: &str,
    session_id: &str,
    at: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        r#"
        INSERT INTO metadata (key, value, updatedAt)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
        "#,
        rusqlite::params![format!("{prefix}{project_id}"), session_id, at],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// All `mainCoordinator:<projectId>` metadata rows in one query.
fn all_stored(db: &Connection) -> HashMap<String, String> {
    let Ok(mut statement) =
        db.prepare_cached("SELECT key, value FROM metadata WHERE key LIKE 'mainCoordinator:%'")
    else {
        return HashMap::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return HashMap::new();
    };
    rows.filter_map(Result::ok)
        .filter_map(|(key, value)| {
            key.strip_prefix(KEY_PREFIX)
                .map(|project_id| (project_id.to_string(), value))
        })
        .collect()
}

/// All `mainCoordinatorPicked:<projectId>` rows as `(projectId, sessionId) -> updatedAt` in one query.
pub(super) fn all_picked_at(db: &Connection) -> HashMap<SessionKey, String> {
    let Ok(mut statement) = db.prepare_cached(
        "SELECT key, value, updatedAt FROM metadata WHERE key LIKE 'mainCoordinatorPicked:%'",
    ) else {
        return HashMap::new();
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    }) else {
        return HashMap::new();
    };
    rows.filter_map(Result::ok)
        .filter_map(|(key, session_id, updated_at)| {
            key.strip_prefix(PICKED_KEY_PREFIX)
                .map(|project_id| ((project_id.to_string(), session_id), updated_at))
        })
        .collect()
}

/// When the user made `main` its project's main coordinator; `None` when Ghostex filled it in.
pub(crate) fn picked_at(db: &Connection, main: &SessionKey) -> Option<String> {
    db.query_row(
        "SELECT updatedAt FROM metadata WHERE key = ?1 AND value = ?2",
        [format!("{PICKED_KEY_PREFIX}{}", main.0), main.1.clone()],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// Now, or just after `after` (the last pick on any computer) when this clock is behind it.
fn pick_time(after: Option<&str>) -> String {
    let now = now_iso();
    let after = after.and_then(|after| chrono::DateTime::parse_from_rfc3339(after).ok());
    let is_later = |at: &chrono::DateTime<chrono::FixedOffset>| {
        chrono::DateTime::parse_from_rfc3339(&now).is_ok_and(|now| now <= *at)
    };
    after
        .filter(is_later)
        .and_then(|after| after.checked_add_signed(chrono::Duration::milliseconds(1)))
        .map(|at| {
            at.with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        })
        .unwrap_or(now)
}

/// A coordinator that can carry the label: its session is still there and not closed, and it is
/// neither Chief of Staff nor a GBot's chat.
fn can_be_main_key<S: Borrow<Value>>(
    key: &SessionKey,
    repository: &DomainRepository<'_>,
    chief: Option<&SessionKey>,
    raw_sessions: Option<&HashMap<SessionKey, S>>,
) -> bool {
    if chief == Some(key) {
        return false;
    }
    let fetched;
    let session: &Value = match raw_sessions.and_then(|map| map.get(key)) {
        Some(existing) => existing.borrow(),
        None => {
            let Ok(Some(row)) = repository.get_shared_session(&key.0, &key.1) else {
                return false;
            };
            fetched = row;
            &fetched
        }
    };
    // A GBot's chat carries `runtimeSettings.gbot` (gbots/session.rs `CHAT_KEY`).
    crate::presentation::effective_lifecycle_state(session) != "stopped"
        && session.pointer("/runtimeSettings/gbot").is_none()
}

fn can_be_main(
    record: &CoordinatorRecord,
    repository: &DomainRepository<'_>,
    chief: Option<&SessionKey>,
) -> bool {
    can_be_main_key::<Value>(&record.key(), repository, chief, None)
}

/// Every project's main coordinator from already-loaded ordered coordinator keys, using
/// `raw_sessions` when available and reading all `mainCoordinator:*` picks in one SQLite query.
pub(super) fn main_coordinators_from_keys<S: Borrow<Value>>(
    db: &Connection,
    repository: &DomainRepository<'_>,
    ordered_keys: &[SessionKey],
    chief: Option<&SessionKey>,
    raw_sessions: Option<&HashMap<SessionKey, S>>,
) -> BTreeMap<String, String> {
    if ordered_keys.is_empty() {
        return BTreeMap::new();
    }
    let mut candidates: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for key in ordered_keys {
        if can_be_main_key(key, repository, chief, raw_sessions) {
            candidates
                .entry(key.0.clone())
                .or_default()
                .push(key.1.clone());
        }
    }
    if candidates.is_empty() {
        return BTreeMap::new();
    }
    let stored_map = all_stored(db);
    candidates
        .into_iter()
        .map(|(project_id, sessions)| {
            let picked = stored_map
                .get(&project_id)
                .filter(|picked| sessions.contains(*picked))
                .cloned();
            let main = picked.clone().unwrap_or_else(|| sessions[0].clone());
            if picked.is_none() {
                let _ = store(db, &project_id, &main);
            }
            (project_id, main)
        })
        .collect()
}

/// Every project's main coordinator, by project id (`only`: just that project's). Keeps the
/// answer as the pick where it changed (a first coordinator, or the main one closed), so it stays
/// put until the user moves it.
fn mains(
    db: &Connection,
    repository: &DomainRepository<'_>,
    only: Option<&str>,
) -> BTreeMap<String, String> {
    let Ok(records) = list_coordinators(db) else {
        return BTreeMap::new();
    };
    let chief = crate::chief::read_record(db).map(|record| record.key());
    // Oldest first (`list_coordinators` orders by createdAt).
    let mut candidates: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for record in records
        .iter()
        .filter(|record| only.is_none_or(|project| project == record.project_id))
        .filter(|record| can_be_main(record, repository, chief.as_ref()))
    {
        candidates
            .entry(record.project_id.clone())
            .or_default()
            .push(record.session_id.clone());
    }
    candidates
        .into_iter()
        .map(|(project_id, sessions)| {
            let picked = stored(db, &project_id).filter(|picked| sessions.contains(picked));
            let main = picked.clone().unwrap_or_else(|| sessions[0].clone());
            if picked.is_none() {
                let _ = store(db, &project_id, &main);
            }
            (project_id, main)
        })
        .collect()
}

/// Every project's main coordinator on this computer, by project id.
pub fn main_coordinators(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> BTreeMap<String, String> {
    mains(db, repository, None)
}

/// The main coordinator of one project, if it has any coordinator that can carry the label.
pub fn main_coordinator_of(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> Option<SessionKey> {
    mains(db, repository, Some(project_id))
        .remove(project_id)
        .map(|session_id| (project_id.to_string(), session_id))
}

/// `/api/setMainCoordinator`: the user makes `key` its project's main coordinator, taking the
/// label from the one that had it, also when it only leads on this computer so far. `picked_after`
/// is the last pick the client knows of on any computer. Answers the sessions whose rows changed
/// (the old main and the new one).
pub fn set_main_coordinator(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    picked_after: Option<&str>,
) -> Result<Vec<SessionKey>, DomainStateError> {
    let changed = make_main(db, repository, key)?;
    write(
        db,
        PICKED_KEY_PREFIX,
        &key.0,
        &key.1,
        &pick_time(picked_after),
    )?;
    Ok(changed)
}

/// Passes the label from `from` to the coordinator that takes over its work, with the time the
/// user picked `from` when they did: a new session for the same job is no new pick.
pub fn hand_over_main_coordinator(
    db: &Connection,
    repository: &DomainRepository<'_>,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<Vec<SessionKey>, DomainStateError> {
    let picked = picked_at(db, from);
    let changed = make_main(db, repository, to)?;
    if let Some(at) = picked {
        write(db, PICKED_KEY_PREFIX, &to.0, &to.1, &at)?;
    }
    Ok(changed)
}

fn make_main(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Result<Vec<SessionKey>, DomainStateError> {
    let record = super::records::read_coordinator(db, &key.0, &key.1)?
        .ok_or_else(|| DomainStateError::not_found("That session is not a coordinator."))?;
    let chief = crate::chief::read_record(db).map(|record| record.key());
    if !can_be_main(&record, repository, chief.as_ref()) {
        return Err(DomainStateError::bad_request(
            "Only an open coordinator of a project can be its main coordinator (not Ghostex AI, a GBot's chat or a closed one).",
        ));
    }
    let previous = main_coordinator_of(db, repository, &key.0);
    store(db, &key.0, &key.1)?;
    Ok(previous
        .into_iter()
        .filter(|previous| previous != key)
        .chain(std::iter::once(key.clone()))
        .collect())
}

/// The coordinators that become their project's main one now that `closed` is closed or gone,
/// so their rows can be redrawn with the label.
pub fn successor_after_close(
    db: &Connection,
    repository: &DomainRepository<'_>,
    closed: &SessionKey,
) -> Option<SessionKey> {
    let was_main = stored(db, &closed.0).as_deref() == Some(closed.1.as_str());
    if !was_main {
        return None;
    }
    main_coordinator_of(db, repository, &closed.0).filter(|successor| successor != closed)
}

/// Whether a presentation session is its project's main coordinator, for `isMainCoordinator`.
pub(crate) fn is_main_in(mains: &BTreeMap<String, String>, session: &Value) -> bool {
    let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    mains.get(text("projectId")).map(String::as_str) == Some(text("sessionId"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Which computer's main coordinator leads goes by the pick time, so only the user's own pick
    /// may set one.
    #[test]
    fn only_the_users_pick_has_a_time() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        crate::storage::initialize_gxserver_storage(&paths).unwrap();
        let db = crate::storage::open_gxserver_database(&paths).unwrap();
        let repository = DomainRepository::new(&db, "S1a");
        let project = repository
            .create_project(
                json!({ "name": "Garden", "path": temp.path() })
                    .as_object()
                    .unwrap(),
            )
            .unwrap();
        let project_id = project["projectId"].as_str().unwrap().to_string();
        let add = || {
            let session = repository
                .create_session(
                    json!({
                        "projectId": project_id, "kind": "agent", "agentId": "codex",
                        "title": "Coordinator", "lifecycleState": "running",
                        "providerState": { "lifecycleState": "exists" },
                    })
                    .as_object()
                    .unwrap(),
                    false,
                )
                .unwrap();
            let id = session["sessionId"].as_str().unwrap().to_string();
            crate::coordinators::insert_coordinator(&db, &project_id, &id, "", "").unwrap();
            (project_id.clone(), id)
        };
        let (first, second, third) = (add(), add(), add());
        let main = || main_coordinator_of(&db, &repository, &project_id).unwrap();

        // Filled in by Ghostex.
        assert_eq!(main(), first);
        assert_eq!(picked_at(&db, &first), None);

        // Making the one that is main already main is a pick too, later than one made on a
        // computer whose clock is ahead.
        let ahead = "2999-01-01T00:00:00.000Z";
        let changed = set_main_coordinator(&db, &repository, &first, Some(ahead)).unwrap();
        assert_eq!(changed, [first.clone()]);
        let picked = picked_at(&db, &first).unwrap();
        assert_eq!(picked, "2999-01-01T00:00:00.001Z");

        // The coordinator that takes over its work keeps the time, the old one has none.
        hand_over_main_coordinator(&db, &repository, &first, &second).unwrap();
        assert_eq!(main(), second);
        assert_eq!(picked_at(&db, &second), Some(picked));
        assert_eq!(picked_at(&db, &first), None);

        // A hand-over of one that Ghostex filled in is no pick.
        db.execute("DELETE FROM metadata WHERE key LIKE 'mainCoordinator%'", [])
            .unwrap();
        assert_eq!(main(), first);
        hand_over_main_coordinator(&db, &repository, &first, &third).unwrap();
        assert_eq!(main(), third);
        assert_eq!(picked_at(&db, &third), None);
    }
}
