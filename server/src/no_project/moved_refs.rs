//! A moved session's old ref keeps working.
//!
//! CDXC:Projects 2026-11-27 DECISION:
//! User, of the one-time move of home sessions into No project and of Move to project: a moved
//! session's ref changes project (`S90:P9ny1:G0ns9` becomes `S90:P5nmc:G0ns9`; its session id
//! stays unless taken), so "their threads, linked work items, Grok Bot relays and anyone messaging
//! them by the old ref" must keep working. Rows that pair a project id with a session id follow
//! the move in the database (upgrade.rs `rekey_sessions`). What quotes the old ref as text (a
//! thread's "Reply to:" line in its transcript, another computer's record of a thread here, a Grok
//! Bot relay, a work item's link) reaches gxserver as the old `projectId` + `sessionId` pair or
//! as the old ref through the `ghostex` CLI. So every move is recorded here (old pair to new pair,
//! chains collapsed), any request naming an old pair is pointed at the new one before its route
//! runs (route_http/dispatch.rs), and each moved session lists its old refs (`movedFromRefs` in
//! its runtime settings), which the CLI's selector matches (ghostex_cli/selector.rs). The old
//! session id stays allocated in its old project, so no new session ever takes the old pair.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{Map, Value};

/// The metadata row holding every move, `{"<old project>/<old session>": "<project>/<session>"}`.
const MOVES_KEY: &str = "movedSessionRefs";
/// The runtime setting listing a session's earlier refs.
pub(crate) const MOVED_FROM_REFS_KEY: &str = "movedFromRefs";

type Pair = (String, String);

fn moves() -> &'static RwLock<HashMap<Pair, Pair>> {
    static MOVES: OnceLock<RwLock<HashMap<Pair, Pair>>> = OnceLock::new();
    MOVES.get_or_init(|| RwLock::new(HashMap::new()))
}

fn split(text: &str) -> Option<Pair> {
    let (project, session) = text.split_once('/')?;
    Some((project.to_string(), session.to_string()))
}

fn read_stored(db: &Connection) -> HashMap<Pair, Pair> {
    let text: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [MOVES_KEY],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let Some(Value::Object(stored)) = text.and_then(|text| serde_json::from_str(&text).ok()) else {
        return HashMap::new();
    };
    stored
        .iter()
        .filter_map(|(from, to)| Some((split(from)?, split(to.as_str()?)?)))
        .collect()
}

/// Reads the recorded moves into memory; at gxserver start.
pub(crate) fn load(db: &Connection) {
    let stored = read_stored(db);
    let changed = match moves().write() {
        Ok(mut moves) if *moves != stored => {
            *moves = stored;
            true
        }
        _ => false,
    };
    if changed {
        crate::visual_pages::note_page_owners_moved();
    }
}

static OWN_SERVER_ID: OnceLock<String> = OnceLock::new();

/// [`load`] before anything serves, with the id this gxserver's own refs start with.
pub(crate) fn load_at_start(db: &Connection, server_id: &str) {
    let _ = OWN_SERVER_ID.set(server_id.to_string());
    load(db);
}

/// Where the session a global ref of this gxserver names (`S90:P9ny1:G0ns9`) went, when it moved.
pub(crate) fn followed_ref(session_ref: &str) -> Option<String> {
    let moves = moves().read().ok()?;
    if moves.is_empty() {
        return None;
    }
    let mut parts = session_ref.trim().splitn(3, ':');
    let (server, project, session) = (parts.next()?, parts.next()?, parts.next()?);
    if OWN_SERVER_ID.get().map(String::as_str) != Some(server) {
        return None;
    }
    let (to_project, to_session) = moves.get(&(project.to_string(), session.to_string()))?;
    Some(format!("{server}:{to_project}:{to_session}"))
}

/// Whether the chat that had this address goes on at another one.
pub(crate) fn has_moved(project_id: &str, session_id: &str) -> bool {
    moves()
        .read()
        .is_ok_and(|moves| moves.contains_key(&(project_id.to_string(), session_id.to_string())))
}

/// Where the session `(project, session)` is now.
pub(crate) fn followed_pair(project: &str, session: &str) -> (String, String) {
    let pair = (project.to_string(), session.to_string());
    let moved = moves()
        .read()
        .ok()
        .and_then(|moves| moves.get(&pair).cloned());
    moved.unwrap_or(pair)
}

/// Records sessions moved from project `from` to `to` (`(old session id, new session id)`), and
/// adds each one's old ref to its `movedFromRefs`. Publish the map with load only after commit.
pub(crate) fn record(
    db: &Connection,
    server_id: &str,
    from: &str,
    to: &str,
    moved: &[(String, String)],
) -> rusqlite::Result<()> {
    let mut all = read_stored(db);
    for (old_id, new_id) in moved {
        let old = (from.to_string(), old_id.clone());
        let new = (to.to_string(), new_id.clone());
        // A pair that moved here before now leads to the new place too.
        for target in all.values_mut() {
            if *target == old {
                *target = new.clone();
            }
        }
        all.insert(old, new);
        let old_ref = format!("{server_id}:{from}:{old_id}");
        db.execute(
            "UPDATE sessions SET runtimeSettingsJson = json_set(
                 CASE WHEN json_valid(runtimeSettingsJson) THEN runtimeSettingsJson ELSE '{}' END,
                 '$.movedFromRefs',
                 json_insert(
                     COALESCE(json_extract(runtimeSettingsJson, '$.movedFromRefs'), json('[]')),
                     '$[#]', ?1))
             WHERE projectId = ?2 AND sessionId = ?3",
            params![old_ref, to, new_id],
        )?;
    }
    store(db, all)
}

/// The id `session` had in project `target` before it moved away from there. Its own ref still
/// leads to it, so it can have it back, unless another session in any project got that id meanwhile
/// (the phone finds a session by its id alone). Of several, `last` is the one it had most recently.
pub(super) fn earlier_id(
    db: &Connection,
    session: (&str, &str),
    target: &str,
    last: Option<&str>,
) -> Option<String> {
    read_stored(db)
        .into_iter()
        .filter(|(from, to)| from.0 == target && (to.0.as_str(), to.1.as_str()) == session)
        .map(|(from, _)| from.1)
        .filter(|id| !used_by_another(db, session, id))
        .max_by_key(|id| Some(id.as_str()) == last)
}

/// Whether a session other than `session` has this id, in any project (`idx_sessions_session_id`).
fn used_by_another(db: &Connection, session: (&str, &str), id: &str) -> bool {
    db.query_row(
        "SELECT 1 FROM sessions WHERE sessionId = ?1 AND NOT (projectId = ?2 AND sessionId = ?3)",
        params![id, session.0, session.1],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Records that the chat `refs` named on other computers goes on here as `project_id` +
/// `session_id` (joined_chat/computer.rs, which lists the refs on the row). A pair this gxserver
/// has a row of its own for keeps naming that row, such as the closed one a chat left behind here
/// before it came back: deleting it must not reach the chat.
pub(crate) fn record_from_elsewhere(
    db: &Connection,
    refs: &[String],
    project_id: &str,
    session_id: &str,
) -> rusqlite::Result<()> {
    let mut all = read_stored(db);
    for old in refs {
        let mut parts = old.split(':').skip(1).map(str::to_string);
        let (Some(project), Some(session), None) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let taken = db
            .prepare_cached("SELECT 1 FROM sessions WHERE projectId = ?1 AND sessionId = ?2")?
            .exists([&project, &session])?;
        if !taken {
            all.insert(
                (project, session),
                (project_id.to_string(), session_id.to_string()),
            );
        }
    }
    store(db, all)
}

fn store(db: &Connection, mut all: HashMap<Pair, Pair>) -> rusqlite::Result<()> {
    // A session moved back to where it was (home_threads.rs) leaves no ref pointing at itself.
    all.retain(|from, to| from != to);
    let stored: Map<String, Value> = all
        .iter()
        .map(|((project, session), (to_project, to_session))| {
            (
                format!("{project}/{session}"),
                Value::String(format!("{to_project}/{to_session}")),
            )
        })
        .collect();
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![
            MOVES_KEY,
            Value::Object(stored).to_string(),
            crate::coordinators::now_iso()
        ],
    )?;
    if db.is_autocommit() {
        load(db);
    }
    Ok(())
}

/// Points a request's old `projectId` + `sessionId` pairs (and `<x>ProjectId` + `<x>SessionId`,
/// such as a thread's coordinator) at where those sessions moved. Nothing to do on a gxserver
/// that never moved a session.
/// The pairs whose project key is in `skip` are left as they are.
pub(crate) fn follow_moved_refs(body: &mut Value, skip: &[&str]) {
    let Ok(moves) = moves().read() else {
        return;
    };
    if moves.is_empty() {
        return;
    }
    let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) else {
        return;
    };
    let project_keys: Vec<String> = params
        .keys()
        .filter(|key| key.as_str() == "projectId" || key.ends_with("ProjectId"))
        .filter(|key| !skip.contains(&key.as_str()))
        .cloned()
        .collect();
    for project_key in project_keys {
        let session_key = match project_key.strip_suffix("ProjectId") {
            Some(prefix) => format!("{prefix}SessionId"),
            None => "sessionId".to_string(),
        };
        let (Some(project), Some(session)) = (
            params.get(&project_key).and_then(Value::as_str),
            params.get(&session_key).and_then(Value::as_str),
        ) else {
            continue;
        };
        if let Some((to_project, to_session)) =
            moves.get(&(project.to_string(), session.to_string()))
        {
            params.insert(project_key, Value::String(to_project.clone()));
            params.insert(session_key, Value::String(to_session.clone()));
        }
    }
}

/// Records moves made before they were recorded (gxserver builds of 2026-11-27 between the move
/// and this record): a session in No project whose zmx name still names another project
/// (`S90-P9ny1-G0ns9`, kept from where it started) came from there, and a chat Move to project
/// took in place carries where it came from (`movedFromNoProject`).
pub(crate) fn backfill(db: &Connection, server_id: &str, no_project_id: &str) {
    let known = read_stored(db);
    let Ok(mut statement) = db.prepare(
        "SELECT projectId, sessionId, zmxName, runtimeSettingsJson FROM sessions \
         WHERE projectId = ?1 OR json_extract(runtimeSettingsJson, '$.movedFromNoProject') IS NOT NULL",
    ) else {
        return;
    };
    let rows: Vec<(String, String, String, String)> = statement
        .query_map([no_project_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default();
    let session_exists = |project: &str, session: &str| {
        db.query_row(
            "SELECT 1 FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            params![project, session],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
    };
    let mut found: Vec<(Pair, Pair)> = Vec::new();
    for (project, session, zmx_name, runtime) in rows {
        let now = (project.clone(), session.clone());
        if project == no_project_id {
            let parts: Vec<&str> = zmx_name.split('-').collect();
            if let [_, from_project, from_session] = parts.as_slice() {
                if *from_project != project {
                    found.push((
                        (from_project.to_string(), from_session.to_string()),
                        now.clone(),
                    ));
                }
            }
        }
        let moved_from = serde_json::from_str::<Value>(&runtime)
            .ok()
            .and_then(|runtime| runtime.get("movedFromNoProject").cloned());
        if let Some(moved_from) = moved_from {
            if let (Some(from_project), Some(from_session)) = (
                moved_from.get("projectId").and_then(Value::as_str),
                moved_from.get("sessionId").and_then(Value::as_str),
            ) {
                if from_project != project || from_session != session {
                    found.push(((from_project.to_string(), from_session.to_string()), now));
                }
            }
        }
    }
    for (old, new) in found {
        if known.contains_key(&old) || session_exists(&old.0, &old.1) {
            continue;
        }
        let _ = record(
            db,
            server_id,
            &old.0,
            &new.0,
            &[(old.1.clone(), new.1.clone())],
        );
    }
}
