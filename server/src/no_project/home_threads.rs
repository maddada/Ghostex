//! A coordinator's threads stay in its project when that project is the home (Ghostex AI's).
//!
//! CDXC:Projects 2026-11-29 DECISION:
//! User (of "Pair Android phone with Sunshine", a thread Ghostex AI started that showed in No project under the Other space): "why is this thread showing in the "Other" space instead of showing under its parent thread (m7 arch in Ghostex AI)". A thread a coordinator starts in the home project stays there, so the sidebar draws it under that coordinator's row on every client. The Q5288 A rule that sends terminals, chats and coordinators created at the home folder to No project (project.rs `is_home_create`) still holds for everything else. The one-time move of Main Hub's sessions (upgrade.rs) leaves the threads of a coordinator that stays in the home with it, and threads that earlier landed in No project are moved back to their coordinator's home project at gxserver start, once they are not running (their folder is ~ either way, so nothing about the conversation changes; the old ref keeps working through moved_refs.rs).
//! SEE-ALSO: server/src/ghostex_cli/coordinator/threads.rs (`start_thread`, which creates the thread in its coordinator's project), packages/gx-core/src/sidebar_view/threads.rs (threads are nested only under a coordinator in the same project).

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{Map, Value};

use super::upgrade::{in_table, metadata, rekey_sessions, session_id_taken, write_metadata};
use crate::domain::DomainRepository;
use crate::server::{schedule_presentation_project_delta, AppState};

/// When this gxserver first ran the move back: only threads created before it move, so a thread
/// started in No project on purpose since (`start-thread --no-project`) stays there.
const MOVE_BACK_BEFORE_KEY: &str = "homeThreadsBackBefore";
/// Set once no thread is left to move back.
const MOVE_BACK_DONE_KEY: &str = "homeThreadsBackDone";

/// How far up a chain of coordinators (a thread that leads threads of its own) is followed.
const MAX_DEPTH: usize = 4;

/// The coordinator `(projectId, sessionId)` that `session` is a thread of.
fn coordinator_of(db: &Connection, project_id: &str, session_id: &str) -> Option<(String, String)> {
    db.query_row(
        "SELECT coordinatorProjectId, coordinatorSessionId FROM coordinator_threads \
         WHERE projectId = ?1 AND sessionId = ?2",
        params![project_id, session_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )
    .optional()
    .ok()
    .flatten()
}

fn runtime_settings(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Option<Map<String, Value>> {
    let text: String = db
        .query_row(
            "SELECT runtimeSettingsJson FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            params![project_id, session_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()?;
    match serde_json::from_str(&text).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// Whether the home project's session `(project_id, session_id)` stays there when Main Hub's
/// sessions move to No project: Ghostex AI's own chat (current or earlier), a GBot chat, or a
/// thread of a coordinator in the same project that stays.
pub(super) fn stays_in_home(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    runtime: Option<&Map<String, Value>>,
) -> bool {
    let chief = crate::chief::read_record(db);
    let mut key = (project_id.to_string(), session_id.to_string());
    let mut runtime = runtime.cloned();
    for _ in 0..=MAX_DEPTH {
        if chief.as_ref().is_some_and(|record| record.owns(&key)) {
            return true;
        }
        if crate::agents::is_gbot_chat(runtime.as_ref()) {
            return true;
        }
        match coordinator_of(db, &key.0, &key.1) {
            Some(coordinator) if coordinator.0 == project_id => {
                runtime = runtime_settings(db, &coordinator.0, &coordinator.1);
                key = coordinator;
            }
            _ => return false,
        }
    }
    false
}

/// Whether a create in the home project `target_project_id` reopens a closed Ghostex AI chat
/// (previous_session_restore.rs), which stays one of Ghostex AI's.
pub(super) fn is_restored_ghostex_ai_chat(
    db: &Connection,
    params: &Map<String, Value>,
    target_project_id: &str,
) -> bool {
    params
        .get("restoredFromSessionId")
        .and_then(Value::as_str)
        .is_some_and(|session_id| {
            let old = (target_project_id.to_string(), session_id.to_string());
            crate::chief::read_record(db).is_some_and(|record| record.owns(&old))
        })
}

/// Whether a create in the home project `target_project_id` is a coordinator's thread that its
/// coordinator, a session of that same project, is starting (`start-thread` marks the create
/// `coordinatorThread` and calls with the coordinator's own session token).
pub(super) fn is_thread_of_home_coordinator(
    db: &Connection,
    params: &Map<String, Value>,
    target_project_id: &str,
    creator: Option<(&str, &str)>,
) -> bool {
    let is_thread = params
        .get(crate::agents::codex_lean::COORDINATOR_THREAD_KEY)
        .and_then(Value::as_bool)
        == Some(true);
    let Some((creator_project, creator_session)) = creator.filter(|_| is_thread) else {
        return false;
    };
    creator_project == target_project_id
        && db
            .query_row(
                "SELECT 1 FROM coordinators WHERE projectId = ?1 AND sessionId = ?2",
                params![creator_project, creator_session],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
}

/// At gxserver start: threads in No project whose coordinator stays in a home project move back
/// to that project. A running thread waits for a later start (its session token and the refs its
/// conversation quotes name the project it runs in), as the upgrade's move does.
pub(super) fn move_home_threads_back(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    no_project_id: &str,
) {
    if metadata(db, MOVE_BACK_DONE_KEY).is_some() {
        return;
    }
    let before = metadata(db, MOVE_BACK_BEFORE_KEY).unwrap_or_else(|| {
        let now = crate::coordinators::now_iso();
        write_metadata(db, MOVE_BACK_BEFORE_KEY, &now);
        now
    });
    let mut deferred = false;
    // A thread that leads threads of its own moves first; its threads then name it in the home
    // and move on the next round.
    for _ in 0..MAX_DEPTH {
        let Ok(mut statement) = db.prepare(
            "SELECT sessionId, coordinatorProjectId, coordinatorSessionId FROM coordinator_threads \
             WHERE projectId = ?1 AND createdAt < ?2",
        ) else {
            return;
        };
        let rows: Vec<(String, String, String)> = statement
            .query_map(params![no_project_id, before], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default();
        drop(statement);
        let mut moves: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for (session_id, home, coordinator_session) in rows {
            if home == no_project_id {
                continue;
            }
            let Ok(Some(project)) = repository.get_project(&home) else {
                continue;
            };
            if !crate::chief::is_home_project(&project) {
                continue;
            }
            let coordinator_runtime = runtime_settings(db, &home, &coordinator_session);
            if !stays_in_home(
                db,
                &home,
                &coordinator_session,
                coordinator_runtime.as_ref(),
            ) {
                continue;
            }
            let running = repository
                .get_session(no_project_id, &session_id)
                .ok()
                .flatten()
                .is_some_and(|session| {
                    session.get("lifecycleState").and_then(Value::as_str) == Some("running")
                });
            if running {
                deferred = true;
                continue;
            }
            if !id_free_in_home(db, state, no_project_id, &home, &session_id) {
                continue;
            }
            let pair = (session_id.clone(), session_id);
            match moves.iter_mut().find(|(project, _)| *project == home) {
                Some((_, pairs)) => pairs.push(pair),
                None => moves.push((home, vec![pair])),
            }
        }
        if moves.is_empty() {
            break;
        }
        for (home, pairs) in moves {
            match rekey_sessions(db, &state.metadata.server_id, no_project_id, &home, &pairs) {
                Ok(()) => {
                    eprintln!(
                        "Ghostex moved {} coordinator threads back under their coordinator.",
                        pairs.len()
                    );
                    for project in [home.as_str(), no_project_id] {
                        let _ = schedule_presentation_project_delta(
                            state,
                            db,
                            repository,
                            project,
                            "projectUpdated",
                        );
                    }
                }
                Err(error) => {
                    eprintln!(
                        "Ghostex could not move coordinator threads back under their coordinator: {}",
                        error.message
                    );
                    return;
                }
            }
        }
    }
    if !deferred {
        write_metadata(db, MOVE_BACK_DONE_KEY, "true");
    }
}

/// Whether `session_id` can come back to `home` under the same id: no session there has it, and
/// the id was never allocated there or was allocated for this very session (one the upgrade moved
/// out still has its zmx name from the home, `<server>-<home>-<id>`).
fn id_free_in_home(
    db: &Connection,
    state: &AppState,
    no_project_id: &str,
    home: &str,
    session_id: &str,
) -> bool {
    if in_table(db, "sessions", home, session_id) {
        return false;
    }
    if !session_id_taken(db, home, session_id) {
        return true;
    }
    let zmx_name: Option<String> = db
        .query_row(
            "SELECT zmxName FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            params![no_project_id, session_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    zmx_name.as_deref()
        == Some(format!("{}-{home}-{session_id}", state.metadata.server_id).as_str())
}
