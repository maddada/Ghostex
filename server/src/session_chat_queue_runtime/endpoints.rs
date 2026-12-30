use super::*;

/// Why words that are to come back to this chat's box can't wait here: the chat went, or goes,
/// somewhere else. Passed on like a message they would be one there, sent half written, so the box
/// keeps them (gx-chat-core `questions/box_answers.rs`).
fn not_kept_here(state: &AppState, params: &Map<String, Value>) -> Option<DomainStateError> {
    let project = params.get("projectId")?.as_str()?;
    let session = params.get("sessionId")?.as_str()?;
    let why =
        if let Some(to) = crate::joined_chat::moved_away::elsewhere_of(state, project, session) {
            format!("This chat moved to {}.", to.computer)
        } else if crate::joined_chat::computer::is_moving(project, session) {
            "This chat is moving to another computer.".to_string()
        } else if crate::server::draft_move_messages::takes_message(state, project, session) {
            "This chat's worktree is being made.".to_string()
        } else {
            return None;
        };
    Some(DomainStateError {
        code: "dependencyUnavailable",
        message: why,
    })
}

/*
CDXC:SessionChat 2026-08-21:
Dispatch-only glue for the Ghostex chat prompt queue. Storage, validation and
the endpoint bodies live in session_chat_queue.rs; server.rs supplies only the
three things that module deliberately does not know about — the state-database
path, the delivery path, and the live follower stream a state frame rides.
*/
#[crate::one_copy]
pub(crate) async fn handle_session_chat_queue_http(
    state: &Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    // Retry on a failed row whose message the agent's transcript already records retires the row
    // instead of typing it again (CDXC:SessionChat 2026-11-11 in session_chat_send_failure.rs on
    // `retire_instead_of_retry`), and answers with the queue as it then stands.
    let retried = (endpoint_path == "/api/updateSessionChatQueuedPrompt"
        && params.get("retry").and_then(Value::as_bool) == Some(true))
    .then(|| session_chat_queue_prompt_target(&params).ok())
    .flatten();
    if let Some((project_id, session_id, prompt_id)) = retried {
        if crate::session_chat_send_failure::retire_instead_of_retry(
            state,
            &project_id,
            &session_id,
            &prompt_id,
        )
        .await
        {
            let queue_paths = state.paths.clone();
            let queue_server_id = state.metadata.server_id.clone();
            return match crate::server::blocking_section(move || {
                crate::session_chat_queue::handle_session_chat_queue_endpoint(
                    &queue_paths,
                    queue_server_id.as_str(),
                    "/api/readSessionChatQueue",
                    &params,
                )
            })
            .await
            {
                Ok(result) => routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, result.value),
                ),
                Err(error) => domain_error_response(endpoint_path, request_id, error),
            };
        }
    }
    // A message queued to a new coordinator whose first message waits for Start starts it, so the
    // queued message goes behind it (session_chat_first_message.rs).
    if endpoint_path == "/api/queueSessionChatPrompt" {
        // What the user was writing when a tapped answer took its place is kept, not sent.
        let kept = params.get("comesBack").and_then(Value::as_bool) == Some(true);
        if let Some(refused) = kept.then(|| not_kept_here(state, &params)).flatten() {
            return domain_error_response(endpoint_path, request_id, refused);
        }
        if !kept {
            if let Some(passed) = crate::joined_chat::moved_away::pass_on(
                state,
                "/api/queueSessionChatPrompt",
                &params,
            )
            .await
            {
                return crate::session_chat_send::passed_on_response(
                    endpoint_path,
                    request_id,
                    passed,
                );
            }
            let on_purpose = params.get("startupSend").and_then(Value::as_bool) != Some(true);
            if let Some(passed) =
                crate::server::draft_move_messages::pass_on(state, &params, on_purpose).await
            {
                return crate::session_chat_send::passed_on_response(
                    endpoint_path,
                    request_id,
                    passed,
                );
            }
        }
        if let Some((project_id, session_id)) = params
            .get("projectId")
            .and_then(Value::as_str)
            .zip(params.get("sessionId").and_then(Value::as_str))
            // One queued paused goes nowhere yet, so it starts nothing either.
            .filter(|(project_id, session_id)| {
                !kept
                    && !crate::session_chat_queue_early::will_start_paused(
                        project_id, session_id, &params,
                    )
            })
        {
            crate::session_chat_first_message::before_send(
                state,
                project_id,
                session_id,
                params
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                params
                    .get("imagePaths")
                    .and_then(Value::as_array)
                    .is_some_and(|paths| !paths.is_empty()),
            )
            .await;
        }
    }
    if endpoint_path == "/api/sendSessionChatQueuedPrompt" {
        return handle_send_session_chat_queued_prompt_http(
            state,
            endpoint_path,
            request_id,
            &params,
        )
        .await;
    }
    if endpoint_path == "/api/updateSessionChatQueuedPrompt" {
        crate::session_chat_queue_early::take_back_for_pause(state, &params).await;
    }
    // The queue and draft rows are SQLite reads and writes (`setSessionChatDraft` alone is several
    // a second while someone types): off the async workers (`blocking_section`). Publish the
    // follower broadcast inside the same section so a dropped HTTP request cannot commit the write
    // without notifying other clients.
    let queue_state = Arc::clone(state);
    let queue_endpoint_path = endpoint_path.clone();
    let queue_params = params.clone();
    match crate::server::blocking_section(move || {
        let outcome = crate::session_chat_queue::handle_session_chat_queue_endpoint(
            &queue_state.paths,
            queue_state.metadata.server_id.as_str(),
            &queue_endpoint_path,
            &queue_params,
        );
        /*
        Every mutation restates the queue to the session's other followers,
        so a row queued on the phone appears in the desktop composer without
        anyone re-reading.
        */
        if let Ok(result) = &outcome {
            if result.broadcast {
                broadcast_session_chat_queue_state(
                    &queue_state,
                    &result.project_id,
                    &result.session_id,
                );
            }
        }
        outcome
    })
    .await
    {
        Ok(result) => {
            // Retry on a row of a sleeping session wakes it (CDXC:SessionChat 2026-10-29 in
            // session_chat_send_wake.rs).
            if endpoint_path == "/api/updateSessionChatQueuedPrompt"
                && params.get("retry").and_then(Value::as_bool) == Some(true)
            {
                if let Some(prompt_id) = params.get("promptId").and_then(Value::as_str) {
                    let prompt_id = prompt_id.trim();
                    crate::session_chat_send_wake::forget_held_wake_failures(
                        &result.project_id,
                        &result.session_id,
                    );
                    crate::session_chat_wake_recovery::forget_auto_recovery_count(prompt_id);
                    crate::session_chat_send_failure::clear_send_failure_for_prompt(
                        state,
                        &result.project_id,
                        &result.session_id,
                        prompt_id,
                    );
                    crate::session_chat_queue_undelivered::forget_delivery_notice_for_retry(
                        state.metadata.server_id.as_str(),
                        &result.project_id,
                        &result.session_id,
                        prompt_id,
                    );
                    crate::session_chat_send_wake::wake_for_retried_message(
                        state,
                        &result.project_id,
                        &result.session_id,
                        prompt_id,
                    );
                }
            } else if endpoint_path == "/api/removeSessionChatQueuedPrompt" {
                if let Some(prompt_id) = params.get("promptId").and_then(Value::as_str) {
                    let prompt_id = prompt_id.trim();
                    crate::session_chat_wake_recovery::forget_auto_recovery_count(prompt_id);
                    crate::session_chat_send_failure::clear_send_failure_for_prompt(
                        state,
                        &result.project_id,
                        &result.session_id,
                        prompt_id,
                    );
                }
            }
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result.value),
            )
        }
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/*
"Send now" delivers immediately regardless of agent state, exactly like pressing
Enter. `sent: false` therefore means the send itself FAILED and the row is now
`failed` with an errorMessage — it never means "deferred".
*/
#[crate::one_copy]
pub(crate) async fn handle_send_session_chat_queued_prompt_http(
    state: &Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    params: &Map<String, Value>,
) -> RoutedResponse {
    let (project_id, session_id, prompt_id) = match session_chat_queue_prompt_target(params) {
        Ok(target) => target,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    // Send now on a failed row is a Retry: a message the transcript already records is not
    // typed again (session_chat_send_failure.rs `retire_instead_of_retry`).
    if crate::session_chat_send_failure::retire_instead_of_retry(
        state,
        &project_id,
        &session_id,
        &prompt_id,
    )
    .await
    {
        return match crate::session_chat_queue::handle_session_chat_queue_endpoint(
            &state.paths,
            state.metadata.server_id.as_str(),
            "/api/readSessionChatQueue",
            params,
        ) {
            Ok(result) => {
                let mut value = result.value;
                value["sent"] = json!(true);
                routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, value),
                )
            }
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    let sender = session_chat_queue_sender(
        state,
        &project_id,
        &session_id,
        SessionChatMessageSource::ManualQueue,
    );
    match crate::session_chat_queue::deliver_session_chat_queued_prompt(
        &state.paths,
        state.metadata.server_id.as_str(),
        &project_id,
        &session_id,
        &prompt_id,
        &sender,
        crate::session_chat_queue::SessionChatQueueDeliveryOptions {
            hold_when_composer_missing: false,
            allow_paused: true,
        },
    )
    .await
    {
        Ok(delivery) => {
            broadcast_session_chat_queue_state(state, &project_id, &session_id);
            let mut result = Map::new();
            delivery.snapshot.insert_into(&mut result);
            result.insert("sent".to_string(), json!(delivery.sent));
            routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, Value::Object(result)),
            )
        }
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

pub(crate) fn session_chat_queue_prompt_target(
    params: &Map<String, Value>,
) -> std::result::Result<(String, String, String), DomainStateError> {
    let read = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    match (read("projectId"), read("sessionId"), read("promptId")) {
        (Some(project_id), Some(session_id), Some(prompt_id)) => {
            Ok((project_id, session_id, prompt_id))
        }
        _ => Err(DomainStateError {
            code: "invalidParams",
            message: "sendSessionChatQueuedPrompt requires projectId, sessionId and promptId."
                .to_string(),
        }),
    }
}

/*
Publishes the session's current queue + draft on a `sessionChatState` frame.
Same restating discipline as the terminal-notice publisher: a state frame
REPLACES the client's prompt card, notice, pills and queue, so it must carry all
of them, which is exactly what emit_session_chat_options_state_frame builds.
No live follower ⇒ nothing is emitted and clients pick the change up from their
next readSessionChat (or, on mobile, from the long-poll fingerprint).
*/
pub(crate) fn broadcast_session_chat_queue_state(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) {
    let key = session_observer_key(project_id, session_id);
    let options = state
        .session_chat_option_cache
        .lock()
        .ok()
        .and_then(|cache| cache.get(&key).map(|entry| entry.value.options.clone()))
        .unwrap_or_default();
    let screen = cached_session_chat_screen_state(state, project_id, session_id);
    emit_session_chat_options_state_frame(
        &state.session_chat_followers,
        &state.event_hub,
        &state.paths,
        &state.metadata.server_id,
        project_id,
        session_id,
        options.as_ref(),
        screen.borrow(),
    );
    publish_session_chat_queue_presentation_delta(state, project_id, session_id);
    // Answers that joined or left the queue settle or reopen their forms and pages on every client
    // now, not at the next open-questions sweep (CDXC:SessionStatus 2026-11-26 in
    // session_chat_open_questions/answers_sent.rs).
    crate::session_chat_open_questions::refresh_soon(state, project_id, session_id);
    super::scheduler::kick_session_chat_queue();
}
