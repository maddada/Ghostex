//! A coordinator's note to one of its threads.

use super::*;

/// BLOCKING. The coordinator that hears about `thread` now: its own, or the one that took over when
/// that one is closed or retired.
pub(super) fn coordinator_to_tell(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    thread: &ThreadRecord,
) -> std::result::Result<SessionKey, DomainStateError> {
    let coordinator_key = thread.coordinator_key();
    let session = repository.get_session(&coordinator_key.0, &coordinator_key.1)?;
    let retired_or_closed = coordinators::is_session_retired_owner(db, &coordinator_key)
        || session.as_ref().is_none_or(|session| {
            !matches!(
                effective_lifecycle_state(session).as_str(),
                "running" | "sleeping"
            )
        });
    if !retired_or_closed {
        return Ok(coordinator_key);
    }
    if let Some(successor) = coordinators::resolve_verified_successor(
        db,
        repository,
        state.metadata.server_id.as_str(),
        &coordinator_key,
    )
    .filter(|successor| successor.same_server)
    {
        return Ok((successor.project_id, successor.session_id));
    }
    if session.is_none() {
        return Err(DomainStateError::not_found(
            "The coordinator session no longer exists.",
        ));
    }
    Err(DomainStateError {
        code: "targetRetired",
        message: "This thread's coordinator is closed or retired with no active successor, so its note did not wake the closed copy.".to_string(),
    })
}

/// `/api/sendCoordinatorThreadNote`: a thread sends its coordinator a short one-line note right
/// after a push (`ghostex coordinator note "<commit> <one line>"`), recording it on the thread row
/// (for `coordinator status`) and waking/delivering it to the coordinator immediately while
/// keeping `agents send` and raw writes refused (`coordinators/thread_messages.rs`).
pub(crate) async fn handle_send_coordinator_thread_note_http(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let fail = |error: DomainStateError| {
        domain_error_response(endpoint_path.clone(), request_id.clone(), error)
    };
    let params = match crate::domain::read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return fail(error),
    };
    let param = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (project_id, session_id) = match caller {
        crate::security::Principal::Session {
            project_id,
            session_id,
            ..
        } => {
            if let Some(given_project) = param("projectId") {
                if given_project != *project_id {
                    return fail(DomainStateError {
                        code: "forbidden",
                        message: "A session can only send coordinator notes for itself.".into(),
                    });
                }
            }
            if let Some(given_session) = param("sessionId") {
                if given_session != *session_id {
                    return fail(DomainStateError {
                        code: "forbidden",
                        message: "A session can only send coordinator notes for itself.".into(),
                    });
                }
            }
            (project_id.clone(), session_id.clone())
        }
        _ => match (param("projectId"), param("sessionId")) {
            (Some(project_id), Some(session_id)) => (project_id, session_id),
            _ => {
                return fail(DomainStateError::bad_request(
                    "Sending a coordinator note needs projectId and sessionId.",
                ));
            }
        },
    };
    let note = param("note")
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty());
    let Some(note) = note else {
        return fail(DomainStateError::bad_request(
            "Give a short one-line note (e.g. \"<commit> <what landed>\").",
        ));
    };
    if note.chars().count() > coordinators::COORDINATOR_THREAD_NOTE_MAX_CHARS {
        return fail(DomainStateError::bad_request(format!(
            "Keep the note to one line under {} characters.",
            coordinators::COORDINATOR_THREAD_NOTE_MAX_CHARS
        )));
    }
    // A thread a coordinator on another computer started sends its note there; a connected
    // computer's note is taken only for such a thread of a coordinator here (GitHub #965,
    // coordinator_remote_note.rs).
    let peer_server = match caller {
        crate::security::Principal::Peer { server_id, .. } => Some(server_id.clone()),
        _ => None,
    };
    if peer_server.is_none() {
        let forward_wake = params.get("wake").and_then(Value::as_bool) == Some(true);
        if let Some(outcome) = super::coordinator_remote_note::forward_to_remote_coordinator(
            state,
            &project_id,
            &session_id,
            &note,
            forward_wake,
        )
        .await
        {
            return match outcome {
                Ok(result) => routed_json(
                    Some(endpoint_path.clone()),
                    StatusCode::OK,
                    rpc_success(request_id.clone(), result),
                ),
                Err(error) => fail(error),
            };
        }
    }

    let note_thread = match &peer_server {
        Some(server_id) => {
            QueuedNoteThread::Remote((server_id.clone(), project_id.clone(), session_id.clone()))
        }
        None => QueuedNoteThread::Local((project_id.clone(), session_id.clone())),
    };
    let db_state = state.clone();
    let db_project = project_id.clone();
    let db_session = session_id.clone();
    let db_note = note.clone();
    let prepared = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&db_state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, db_state.metadata.server_id.as_str());
        if let Some(server_id) = &peer_server {
            return super::coordinator_remote_note::prepare_peer_note(
                &db,
                &repository,
                server_id,
                &db_project,
                &db_session,
            );
        }
        let thread =
            coordinators::read_thread(&db, &db_project, &db_session)?.ok_or_else(|| {
                DomainStateError::not_found(
                "This session is not a coordinator's thread, so `coordinator note` does not apply.",
            )
            })?;
        if thread.is_resolved() {
            return Err(DomainStateError::bad_request(
                "This thread is already marked done, so its note was not sent.",
            ));
        }
        let session = repository
            .get_session(&thread.project_id, &thread.session_id)?
            .ok_or_else(|| DomainStateError::not_found("The thread's session no longer exists."))?;
        let coordinator_key = coordinator_to_tell(&db_state, &db, &repository, &thread)?;
        let project = repository.get_project(&thread.project_id).ok().flatten();
        let names = agent_names(&repository);
        let sender = session_sender(&db_state, project.as_ref(), &session, &thread.key(), &names);
        let recorded_at = coordinators::record_thread_note(
            &db,
            &thread.project_id,
            &thread.session_id,
            &db_note,
        )?;
        let coordinator_ref = crate::ids::create_global_session_ref(
            db_state.metadata.server_id.as_str(),
            &coordinator_key.0,
            &coordinator_key.1,
        );
        Ok::<_, DomainStateError>((coordinator_key, sender, recorded_at, coordinator_ref))
    })
    .await;

    let (coordinator_key, sender, recorded_at, coordinator_ref) = match prepared {
        Ok(Ok(prepared)) => prepared,
        Ok(Err(error)) => return fail(error),
        Err(error) => {
            return fail(DomainStateError {
                code: "internalError",
                message: format!("Coordinator note task failed: {error}"),
            });
        }
    };

    // Coordinators v2: push/progress notes are SILENT by default (recorded on the thread, synced
    // to its attached work item's `now` line so In progress reflects it live, and queued into the
    // coordinator's passive `<ghostex-system>` digest). Pass `wake: true` (`--wake`) only when an
    // urgent wake-up is genuinely needed.
    let coord_is_v2 = open_gxserver_database(&state.paths)
        .map(|db| coordinators::is_coordinator_v2(&db, &coordinator_key))
        .unwrap_or(false);
    let wake = !coord_is_v2 || params.get("wake").and_then(Value::as_bool) == Some(true);
    if !wake {
        let sync_state = state.clone();
        let sync_coord = coordinator_key.clone();
        let sync_thread = (project_id.clone(), session_id.clone());
        let sync_title = sender.title.clone();
        let sync_note = note.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = open_gxserver_database(&sync_state.paths) {
                if let Ok(items) = coordinators::list_work_items(&db, &sync_coord) {
                    if let Some(item) = items
                        .iter()
                        .filter(|it| {
                            it.dropped_at.is_none()
                                && it.finished_at.is_none()
                                && it.has_thread(&sync_thread.0, &sync_thread.1)
                        })
                        .max_by(|a, b| a.updated_at.cmp(&b.updated_at))
                    {
                        let rows = coordinators::cached_thread_rows(&sync_coord);
                        let mut p = serde_json::Map::new();
                        p.insert("op".into(), json!("now"));
                        p.insert("item".into(), json!(item.reference()));
                        p.insert("text".into(), json!(sync_note));
                        let _ = coordinators::handle_work_request(
                            &db,
                            &sync_coord,
                            &rows,
                            &p,
                            0,
                            &Default::default(),
                        );
                    }
                }
                coordinators::record_coordinator_digest(
                    &db,
                    &sync_coord,
                    &format!("Note from \"{sync_title}\": {sync_note}"),
                );
                let repo = DomainRepository::new(&db, sync_state.metadata.server_id.as_str());
                for (pid, sid) in coordinators::refresh_coordinator_panels(&db, &repo) {
                    let _ =
                        schedule_presentation_session_delta(&sync_state, &db, &repo, &pid, &sid);
                    republish_session_chat(&sync_state, &pid, &sid);
                }
            }
        })
        .await;
        return routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(
                request_id,
                json!({
                    "ok": true,
                    "note": note,
                    "recordedAt": recorded_at,
                    "coordinatorRef": coordinator_ref,
                    "queued": false,
                    "silent": true,
                }),
            ),
        );
    }

    let body_text = coordinators::note_report_body(&note);
    let message = agent_message(&sender, &body_text);
    let send_request_id = Uuid::new_v4().to_string();
    let hold = enqueue_note_if_holding(
        &coordinator_key,
        note_thread,
        message.clone(),
        send_request_id.clone(),
    );
    if hold == NoteHold::Full {
        return fail(DomainStateError {
            code: "tooManyNotes",
            message: "Your coordinator is compacting and already holds many notes, so this one was not sent. Put it in your final report instead.".to_string(),
        });
    }
    let queued_for_compaction = hold == NoteHold::Queued;
    if !queued_for_compaction {
        if let Err(error) =
            send_to_coordinator(state, &coordinator_key, &message, &send_request_id).await
        {
            return fail(DomainStateError {
                code: "deliveryFailed",
                message: format!(
                    "Recorded the note, but could not deliver it to the coordinator: {}",
                    error.trim()
                ),
            });
        }
    }

    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "ok": true,
                "note": note,
                "recordedAt": recorded_at,
                "coordinatorRef": coordinator_ref,
                "queued": queued_for_compaction,
            }),
        ),
    )
}
