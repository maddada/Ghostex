//! `/api/acknowledgeCoordinatorThreads`: viewing an orchestrator, or any chat that opened subworkers,
//! marks the finished sessions under it seen.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use super::records::{list_threads_for, SessionKey};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// A thread's own finished turn the user has not seen yet: the blue dot, never a needs-you state.
pub(crate) fn is_finished_unseen(session: &Value) -> bool {
    crate::session_status::is_turn_complete_attention(
        session.pointer("/runtimeSettings/agentActivity"),
    ) && !crate::session_approval::session_has_question(session)
}

/// Every thread and subworker under the session (at any depth) whose finished turn is unseen.
fn finished_unseen_threads(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
) -> Result<Vec<SessionKey>, DomainStateError> {
    let mut seen: BTreeSet<SessionKey> = BTreeSet::from([coordinator.clone()]);
    let mut pending = vec![coordinator.clone()];
    let mut finished = Vec::new();
    let subworkers = crate::agents::subworker_links::list_subworker_links(db);
    while let Some(parent) = pending.pop() {
        let threads = list_threads_for(db, &parent.0, &parent.1)?;
        let opened = subworkers
            .iter()
            .filter(|link| !link.is_remote() && link.opener_key() == parent);
        for key in threads
            .iter()
            .map(|thread| thread.key())
            .chain(opened.map(|link| link.key()))
        {
            if !seen.insert(key.clone()) {
                continue;
            }
            if repository
                .get_session(&key.0, &key.1)?
                .is_some_and(|session| is_finished_unseen(&session))
            {
                finished.push(key.clone());
            }
            pending.push(key);
        }
    }
    Ok(finished)
}

/// Acknowledges the orchestrator's finished-unseen threads the way a sidebar click on each would,
/// so their blue dot clears on every client. Runs on the blocking pool.
///
/// CDXC:Coordinators 2026-10-24 DECISION:
/// User: "also when i see the main thread itself then that should clear the blue dot on all the sub threads below it :)". Viewing an orchestrator (every client's "saw this session" door: gx-core `attention::acknowledge` on the desktop and the web build, the phone's row tap through `ghostex orchestrator acknowledge-threads`) acknowledges every thread under it, at any depth, whose finished turn is unseen. Only that blue finished-unseen state clears: a thread that waits on the user (a question, an approval, or any attention that is not a finished turn) keeps its dot. gxserver decides which threads qualify because only it knows why a session is in attention. Since 2026-12-26 the same holds for the subworkers of any chat: finished ones are folded away, so nothing else could clear the dot they put on its row (CDXC:SubworkerSessions 2026-12-26 in server/src/agents/subworker_links/seen.rs).
pub(crate) fn acknowledge_coordinator_threads(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return Err(DomainStateError::bad_request(
            "This coordinator request needs projectId and sessionId.".to_string(),
        ));
    };
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let threads = finished_unseen_threads(&db, &repository, &(project_id, session_id))?;
    drop(db);
    for thread in &threads {
        mark_finished_turn_seen(state, thread);
    }
    Ok(json!({
        "ok": true,
        "acknowledged": threads
            .iter()
            .map(|(project_id, session_id)| json!({ "projectId": project_id, "sessionId": session_id }))
            .collect::<Vec<_>>(),
    }))
}

/// Acknowledges one session the way a click on its row would. Runs on the blocking pool.
pub(crate) fn mark_finished_turn_seen(state: &AppState, (project_id, session_id): &SessionKey) {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    params.insert("event".to_string(), json!("acknowledge"));
    let _ = crate::server::dispatch_agent_http_blocking(
        state,
        "/api/updateAgentActivity".to_string(),
        format!("coordinator-seen-{}", uuid::Uuid::new_v4()),
        params,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinators::link_thread;
    use crate::paths::get_gxserver_paths;
    use crate::storage::initialize_gxserver_storage;

    fn params(entries: Value) -> Map<String, Value> {
        entries.as_object().cloned().expect("params object")
    }

    fn session(
        repository: &DomainRepository<'_>,
        project_id: &str,
        activity: Value,
        extra: Value,
    ) -> SessionKey {
        let mut runtime = params(json!({ "agentActivity": activity }));
        runtime.extend(params(extra));
        let session = repository
            .create_session(
                &params(json!({
                    "projectId": project_id,
                    "kind": "agent",
                    "agentId": "claude",
                    "title": "Thread",
                    "lifecycleState": "running",
                    "runtimeSettings": Value::Object(runtime),
                })),
                false,
            )
            .expect("create session");
        let text = |key: &str| session[key].as_str().expect(key).to_string();
        (text("projectId"), text("sessionId"))
    }

    /// Viewing the orchestrator clears its threads' finished turns, a nested thread's too, and
    /// leaves every needs-you state (an approval prompt, a question card) and the working one alone.
    #[test]
    fn viewing_an_orchestrator_picks_only_its_finished_unseen_threads() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        let repository = DomainRepository::new(&db, "S1");
        let project_id = repository
            .create_project(&params(
                json!({ "name": "Seen", "path": std::env::temp_dir() }),
            ))
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let finished = json!({ "activity": "attention", "attentionSource": "turnComplete" });
        let lead = session(
            &repository,
            &project_id,
            json!({ "activity": "idle" }),
            json!({}),
        );
        let done = session(&repository, &project_id, finished.clone(), json!({}));
        let approval = session(
            &repository,
            &project_id,
            json!({ "activity": "attention", "attentionSource": "notification" }),
            json!({}),
        );
        let asking = session(
            &repository,
            &project_id,
            finished.clone(),
            json!({ "sessionChatAsyncQuestionIds": ["q1"] }),
        );
        let working = session(
            &repository,
            &project_id,
            json!({ "activity": "working" }),
            json!({}),
        );
        let nested = session(&repository, &project_id, finished.clone(), json!({}));
        let seen = session(
            &repository,
            &project_id,
            json!({ "activity": "attention", "attentionSource": "turnComplete", "isAcknowledged": true }),
            json!({}),
        );
        let stranger = session(&repository, &project_id, finished, json!({}));
        for thread in [&done, &approval, &asking, &working, &seen] {
            link_thread(&db, &thread.0, &thread.1, &lead.0, &lead.1, "task").expect("link");
        }
        link_thread(&db, &nested.0, &nested.1, &done.0, &done.1, "task").expect("link nested");
        let _ = stranger;

        let mut picked = finished_unseen_threads(&db, &repository, &lead).expect("threads");
        picked.sort();
        let mut expected = vec![done, nested];
        expected.sort();
        assert_eq!(picked, expected);
    }
}
