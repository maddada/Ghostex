//! Closing a coordinator closes the threads that were open under it.

use super::*;

/// Closes every thread open under the session that was just closed, when that session is a
/// coordinator, Done ones included, the same close a session's own Close is (its conversation stays
/// resumable), and marks each one so restoring the coordinator restores the ones that were not
/// done. Its threads on other computers are closed by their own computers, in the background.
/// Answers how many it closed here.
///
/// CDXC:Coordinators 2026-12-05 DECISION: User (Q575): "close them too." Closing a coordinator closes every thread under it that is open in the sidebar, Done ones included, on this computer and on the other computers it started threads on, without losing their work; restoring the coordinator brings back only the threads that were not done when it was closed, on the same conversations, under it again, and the Done ones stay closed. This supersedes the 2026-11-02 DECISION, which left Done threads open: once their coordinator closed they stayed in the sidebar with nothing to sit under (120 of them after Mac PM closed on 2026-12-05). Done here, after any close of the coordinator's session, so the desktop, the phone and `ghostex kill` all close the threads with it; an agent that exits on its own closes nothing else.
/// SEE-ALSO: server/src/coordinators/close.rs (which threads, and the marks), server/src/previous_session_restore.rs (the restore that brings them back), server/src/server/previous_session_restore_http.rs (the wake of the ones on other computers), server/src/server/coordinator_runtime.rs (the supervisor leaves marked threads alone), packages/gx-core/src/sidebar_actions/close_confirm.rs (the count the close asks with).
pub(crate) fn close_threads_with_coordinator(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coordinator: &crate::coordinators::SessionKey,
) -> usize {
    let is_coordinator = crate::coordinators::read_coordinator(db, &coordinator.0, &coordinator.1)
        .ok()
        .flatten()
        .is_some();
    if !is_coordinator {
        return 0;
    }
    // A closed main coordinator hands its project's label to the oldest coordinator left there
    // (coordinators/main_coordinator.rs), whose row shows it now.
    if let Some(successor) = crate::coordinators::successor_after_close(db, repository, coordinator)
    {
        let _ =
            schedule_presentation_session_delta(state, db, repository, &successor.0, &successor.1);
    }
    let Ok(threads) = crate::coordinators::threads_open_under(db, repository, coordinator) else {
        return 0;
    };
    let mut closed = 0;
    for thread in threads {
        let mut params = Map::new();
        params.insert("action".to_string(), json!("close"));
        params.insert("projectId".to_string(), json!(thread.project_id));
        params.insert("reason".to_string(), json!("coordinatorClosed"));
        params.insert("closeSource".to_string(), json!("server.coordinatorClosed"));
        params.insert(
            "closedByRef".to_string(),
            json!(format!(
                "{}:{}:{}",
                state.metadata.server_id, coordinator.0, coordinator.1
            )),
        );
        params.insert("sessionId".to_string(), json!(thread.session_id));
        let routed = dispatch_zmx_lifecycle_http_blocking(
            state,
            "/api/transitionSession".to_string(),
            uuid::Uuid::new_v4().to_string(),
            params,
        );
        if routed.response.status().is_success()
            && crate::coordinators::mark_thread_closed_with_coordinator(db, &thread.key()).is_ok()
        {
            closed += 1;
        }
    }
    close_remote_threads_with_coordinator(state, coordinator);
    closed
}

/// Asks the coordinator's threads' own computers to close the ones still open there, in the
/// background (each is a network call), and marks the ones it closed so the restore wakes the ones
/// that were not done. A computer that is not connected keeps its threads as they are.
fn close_remote_threads_with_coordinator(
    state: &AppState,
    coordinator: &crate::coordinators::SessionKey,
) {
    let state = state.clone();
    let coordinator = coordinator.clone();
    std::thread::spawn(move || {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return;
        };
        let Ok(threads) = crate::coordinators::remote_threads_under(&db, &coordinator) else {
            return;
        };
        let mut by_computer: std::collections::BTreeMap<String, Vec<(String, String)>> =
            std::collections::BTreeMap::new();
        for (server_id, project_id, session_id) in threads {
            by_computer
                .entry(server_id)
                .or_default()
                .push((project_id, session_id));
        }
        let closed_by = format!(
            "{}:{}:{}",
            state.metadata.server_id, coordinator.0, coordinator.1
        );
        drop(db);
        let close_computer = |server_id: String, threads: Vec<(String, String)>| {
            let Some(computer) = crate::connected_computers::find(&server_id)
                .filter(|computer| computer.agent_access)
            else {
                return;
            };
            // Only the ones open there: a closed session needs no close.
            let only_sessions: Vec<Value> = threads
                .iter()
                .map(|(project_id, session_id)| {
                    json!({ "projectId": project_id, "sessionId": session_id })
                })
                .collect();
            let Some(snapshot) = super::coordinator_remote_runtime::remote_rpc(
                &computer,
                "/api/readPresentationSnapshot",
                json!({ "onlySessions": only_sessions, "sessionsOnly": true }),
            ) else {
                return;
            };
            let open = snapshot
                .pointer("/snapshot/sessions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let db = open_gxserver_database(&state.paths).ok();
            for (project_id, session_id) in threads {
                let is_open = open.iter().any(|session| {
                    session.get("projectId").and_then(Value::as_str) == Some(project_id.as_str())
                        && session.get("sessionId").and_then(Value::as_str)
                            == Some(session_id.as_str())
                        && matches!(
                            session.get("lifecycleState").and_then(Value::as_str),
                            Some("running" | "sleeping")
                        )
                });
                if !is_open {
                    continue;
                }
                let closed = super::coordinator_remote_runtime::remote_rpc(
                    &computer,
                    "/api/killSession",
                    json!({
                        "projectId": project_id,
                        "sessionId": session_id,
                        "closeSource": "server.coordinatorClosed",
                        "closedByRef": closed_by,
                    }),
                );
                if closed.is_some() {
                    if let Some(ref db) = db {
                        let _ = crate::coordinators::mark_remote_thread_closed_with_coordinator(
                            db,
                            &(server_id.clone(), project_id, session_id),
                        );
                    }
                }
            }
        };
        if by_computer.len() <= 1 {
            for (server_id, threads) in by_computer {
                close_computer(server_id, threads);
            }
        } else {
            std::thread::scope(|scope| {
                for (server_id, threads) in by_computer {
                    let close_ref = &close_computer;
                    scope.spawn(move || close_ref(server_id, threads));
                }
            });
        }
    });
}

/// Wakes the coordinator's threads on other computers that its last close took with it and that
/// were not done, once it has been restored (`coordinator` is the restored session), in the
/// background. Waking a closed session there resumes its conversation, as `coordinator reopen`
/// does for a thread there.
pub(crate) fn wake_remote_threads_closed_with_coordinator(
    state: &AppState,
    coordinator: crate::coordinators::SessionKey,
) {
    let state = state.clone();
    std::thread::spawn(move || {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return;
        };
        let Ok(threads) =
            crate::coordinators::take_remote_threads_closed_with_coordinator(&db, &coordinator)
        else {
            return;
        };
        drop(db);
        let mut by_computer: std::collections::BTreeMap<String, Vec<(String, String)>> =
            std::collections::BTreeMap::new();
        for (server_id, project_id, session_id) in threads {
            by_computer
                .entry(server_id)
                .or_default()
                .push((project_id, session_id));
        }
        let wake_computer = |server_id: String, threads: Vec<(String, String)>| {
            let Some(computer) = crate::connected_computers::find(&server_id)
                .filter(|computer| computer.agent_access)
            else {
                return;
            };
            for (project_id, session_id) in threads {
                let _ = super::coordinator_remote_runtime::remote_rpc(
                    &computer,
                    "/api/wakeSession",
                    json!({ "projectId": project_id, "sessionId": session_id }),
                );
            }
        };
        if by_computer.len() <= 1 {
            for (server_id, threads) in by_computer {
                wake_computer(server_id, threads);
            }
        } else {
            std::thread::scope(|scope| {
                for (server_id, threads) in by_computer {
                    let wake_ref = &wake_computer;
                    scope.spawn(move || wake_ref(server_id, threads));
                }
            });
        }
    });
}
