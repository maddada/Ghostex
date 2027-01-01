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
///
/// With a `kind` it is the worker's own message (`ghostex coordinator tell`,
/// coordinators/worker_words.rs): a question, being stuck, something to start or a result wakes the
/// coordinator, a wait does not. An older gxserver knows no `kind` and takes it as a note, which
/// `wake: true` still delivers.
///
/// Such a message with a `sendId` from another computer waits there when it can't be taken now, so
/// a refusal is an answer of its own that says whether trying again helps
/// (`coordinator_remote_note::not_taken`).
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
    let kind = match param("kind") {
        None => None,
        Some(word) => match coordinators::WordKind::parse(&word) {
            Some(kind) => Some(kind),
            None => {
                return fail(DomainStateError::bad_request(
                    "The kind is question, stuck, start, waiting or done.",
                ));
            }
        },
    };
    let wait_ms = params.get("waitMs").and_then(Value::as_i64);
    let longest = if kind.is_some() {
        coordinators::WORKER_WORD_MAX_CHARS
    } else {
        coordinators::COORDINATOR_THREAD_NOTE_MAX_CHARS
    };
    if note.chars().count() > longest {
        return fail(DomainStateError::bad_request(format!(
            "Keep it under {longest} characters."
        )));
    }
    let send_id = param("sendId").filter(|id| kind.is_some() && Uuid::parse_str(id).is_ok());
    // A thread a coordinator on another computer started sends its note there; a connected
    // computer's note is taken only for such a thread of a coordinator here (GitHub #965,
    // coordinator_remote_note.rs).
    let peer_server = match caller {
        crate::security::Principal::Peer { server_id, .. } => Some(server_id.clone()),
        _ => None,
    };
    let waits_there = peer_server.is_some() && send_id.is_some();
    let refuse = |error: DomainStateError| {
        if waits_there {
            routed_json(
                Some(endpoint_path.clone()),
                StatusCode::OK,
                rpc_success(
                    request_id.clone(),
                    super::coordinator_remote_note::not_taken(&error),
                ),
            )
        } else {
            fail(error)
        }
    };
    if peer_server.is_none() {
        let forward_wake = params.get("wake").and_then(Value::as_bool) == Some(true);
        if let Some(outcome) = super::coordinator_remote_note::forward_to_remote_coordinator(
            state,
            &project_id,
            &session_id,
            &note,
            super::coordinator_remote_note::NoteWord {
                wake: forward_wake,
                kind,
                wait_ms,
            },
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
    let words_key = match &note_thread {
        QueuedNoteThread::Remote(key) => coordinators::remote_words_key(key),
        QueuedNoteThread::Local(key) => key.clone(),
    };
    // One that waited on another computer may come after its turn's end was settled.
    let late_from = match &note_thread {
        QueuedNoteThread::Remote(key) if params.get("late") == Some(&json!(true)) => {
            Some(key.clone())
        }
        _ => None,
    };
    let said = move |db: &rusqlite::Connection, thread: &SessionKey, kind, note: &str| {
        coordinators::note_word(db, thread, kind, note, wait_ms, now_ms())?;
        if let Some(key) = &late_from {
            if coordinators::read_remote_thread(db, key)?.is_none_or(|t| !t.observed_working) {
                coordinators::note_word_was_late(db, thread);
            }
        }
        Ok::<_, DomainStateError>(())
    };
    let note_wait = said.clone();
    // A wait is said once it is noted, every other word once it was sent or queued (below).
    let wait_word = kind.filter(|kind| !kind.wakes());
    let db_words_key = words_key.clone();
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
            let prepared = super::coordinator_remote_note::prepare_peer_note(
                &db,
                &repository,
                server_id,
                &db_project,
                &db_session,
            )?;
            if let Some(kind) = wait_word {
                note_wait(&db, &db_words_key, kind, &db_note)?;
            }
            return Ok(prepared);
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
        if let Some(kind) = wait_word {
            note_wait(&db, &db_words_key, kind, &db_note)?;
        }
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
        Ok(Err(error)) => return refuse(error),
        Err(error) => {
            return refuse(DomainStateError {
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
    let wake = match kind {
        Some(kind) => kind.wakes(),
        None => !coord_is_v2 || params.get("wake").and_then(Value::as_bool) == Some(true),
    };
    if !wake {
        let sync_state = state.clone();
        let sync_coord = coordinator_key.clone();
        let sync_thread = (project_id.clone(), session_id.clone());
        let sync_peer = match &note_thread {
            QueuedNoteThread::Remote(key) => Some(key.0.clone()),
            QueuedNoteThread::Local(_) => None,
        };
        let sync_title = sender.title.clone();
        let sync_note = match kind {
            Some(coordinators::WordKind::Waiting) => format!("Waiting: {note}"),
            _ => note.clone(),
        };
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = open_gxserver_database(&sync_state.paths) {
                if let Ok(items) = coordinators::list_work_items(&db, &sync_coord) {
                    if let Some(item) = items
                        .iter()
                        .filter(|it| {
                            it.dropped_at.is_none()
                                && it.finished_at.is_none()
                                && match &sync_peer {
                                    Some(server_id) => it.threads.iter().any(|worker| {
                                        worker.server_id.eq_ignore_ascii_case(server_id)
                                            && worker.project_id == sync_thread.0
                                            && worker.session_id == sync_thread.1
                                    }),
                                    None => it.has_thread(&sync_thread.0, &sync_thread.1),
                                }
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

    let body_text = match kind {
        Some(kind) => coordinators::word_report_body(kind, &note),
        None => coordinators::note_report_body(&note),
    };
    let message = agent_message(&sender, &body_text);
    // A message that waited for this computer names its send, so it is never written twice.
    let send_request_id = send_id.unwrap_or_else(|| Uuid::new_v4().to_string());
    // A question, a worker that is stuck and a note with `--wake` get through at once, as an urgent
    // report does. A note to a coordinator of version 1 always wakes, so it says nothing of the kind.
    let urgent = kind.map_or(coord_is_v2, coordinators::WordKind::is_urgent);
    let hold = if urgent {
        NoteHold::NotHolding
    } else {
        enqueue_note_if_holding(
            &coordinator_key,
            note_thread,
            message.clone(),
            send_request_id.clone(),
        )
    };
    // What a worker whose message did not go out can do: the end of its turn is reported then.
    const END_YOUR_TURN: &str = "Try again in a minute, or end your turn with it as your final message: Ghostex then passes that on.";
    if hold == NoteHold::Full {
        not_said(state, words_key, kind).await;
        let instead = if kind.is_some() {
            END_YOUR_TURN
        } else {
            "Put it in your final report instead."
        };
        return refuse(DomainStateError {
            code: "tooManyNotes",
            message: format!("Your coordinator is busy and already holds many notes, so this one was not sent. {instead}"),
        });
    }
    let queued_for_compaction = hold == NoteHold::Queued;
    if !queued_for_compaction {
        if let Err(error) =
            send_to_coordinator(state, &coordinator_key, &message, &send_request_id).await
        {
            not_said(state, words_key, kind).await;
            let mut message = format!(
                "Recorded the note, but could not deliver it to the coordinator: {}",
                error.trim()
            );
            if kind.is_some() {
                message = format!("{message} {END_YOUR_TURN}");
            }
            return refuse(DomainStateError {
                code: "deliveryFailed",
                message,
            });
        }
    }
    if let Some(kind) = kind {
        let (word_state, word_note) = (state.clone(), note.clone());
        let _ = tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&word_state.paths).ok()?;
            said(&db, &words_key, kind, &word_note).ok()
        })
        .await;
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

/// A worker's message that was neither sent nor queued: the end of its turn reaches the coordinator
/// instead (coordinators/worker_words.rs).
async fn not_said(state: &Arc<AppState>, thread: SessionKey, kind: Option<coordinators::WordKind>) {
    if kind.is_none() {
        return;
    }
    let state = state.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state.paths).ok()?;
        coordinators::note_unsent_word(&db, &thread).ok()
    })
    .await;
}
