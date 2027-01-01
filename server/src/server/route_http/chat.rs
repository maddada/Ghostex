//! Session chat routes: reading the chat, sending, attachments and images, prompts, interrupts, rewind, model selection, drafts and the queue, the terminal tail, and transcript export.

use serde_json::Value;

use crate::{
    domain::{read_project_id, read_session_id},
    security::Principal,
    session_chat_files::{
        handle_read_session_chat_files_http, handle_read_session_chat_image_http,
        handle_save_session_chat_attachment_http, handle_save_session_chat_image_http,
    },
    session_chat_queue_runtime::handle_session_chat_queue_http,
    session_chat_read::handle_read_session_chat_http,
    session_chat_send::{
        handle_answer_session_chat_prompt_http, handle_handoff_session_chat_draft_http,
        handle_interrupt_session_chat_http, handle_replace_session_chat_draft_http,
        handle_send_session_chat_message_from,
    },
    session_chat_skills::handle_read_session_chat_skills_http,
    session_transcript_export::handle_export_session_transcript_http,
    session_transcript_size::handle_read_session_transcript_sizes_http,
};

use super::*;

/// A chat request as `caller` gets it answered, past the auth gate.
#[cfg(test)]
pub(in crate::server) async fn chat_answer_for_test(
    state: &Arc<AppState>,
    caller: Principal,
    path: &str,
    body_json: Value,
) -> RoutedResponse {
    route_chat_http(RouteHttpRequest {
        state: state.clone(),
        endpoint: crate::protocol::endpoint_for(path).expect("a chat endpoint"),
        request_id: "test".to_string(),
        body_json,
        token_extension_id: None,
        caller,
    })
    .await
    .unwrap_or_else(|_| panic!("{path} is no chat endpoint"))
}

#[crate::one_copy]
pub(super) async fn route_chat_http(
    request: RouteHttpRequest,
) -> Result<RoutedResponse, RouteHttpRequest> {
    let RouteHttpRequest {
        state,
        endpoint,
        request_id,
        body_json,
        token_extension_id,
        caller,
    } = request;
    Ok(match endpoint.path.as_str() {
        "/api/readSessionChat" => {
            // A phone that asked gets its long tool outputs cut (session_chat_tool_outputs.rs).
            let cut = body_json
                .get("params")
                .and_then(|params| params.get("cutToolOutputs"))
                == Some(&Value::Bool(true));
            let ids = |name: &str| {
                body_json
                    .get("params")
                    .and_then(|params| params.get(name))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default()
                    .to_string()
            };
            let (project_id, session_id) = (ids("projectId"), ids("sessionId"));
            // A linked computer and a guest hold nothing awake, so their reading tells.
            let opener = match &caller {
                Principal::Device { device_id } => Some(device_id),
                Principal::Peer { server_id, .. } => Some(server_id),
                Principal::Guest { share_id } => Some(share_id),
                _ => None,
            };
            // Beside the read, on the reads' own threads: the note is there when the answer is, and
            // costs the chat nothing.
            let note_opener = opener.cloned().map(|opener| {
                let (state, chat) = (state.clone(), (project_id.clone(), session_id.clone()));
                crate::server::reading(crate::server::ReadingLane::Rows, move || {
                    crate::new_chat_openers::note_in(
                        &state.paths,
                        &state.metadata.server_id,
                        &chat.0,
                        &chat.1,
                        &opener,
                    );
                })
            });
            let note_opener = async {
                if let Some(note) = note_opener {
                    note.await;
                }
            };
            let owner_view = caller.has(crate::security::Capability::OwnerSecrets);
            let read = handle_read_session_chat_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
                owner_view,
                // The sign-in page's address and its sign-in id go only to callers the server
                // counts as the user's own (Q216): this computer's app, the owner's paired phones,
                // and the owner's other desktop over an SSH tunnel, whose chat card hides them.
                caller.is_users_own_caller(),
                crate::session_chat_read::caller_may_save_pictures(&caller),
                matches!(caller, Principal::Guest { .. }),
            );
            let (routed, ()) = tokio::join!(read, note_opener);
            if cut {
                crate::session_chat_tool_outputs::cut_read_answer(routed, &project_id, &session_id)
                    .await
            } else {
                routed
            }
        }
        "/api/readSessionChatSent" => {
            crate::session_chat_sent::handle_read_session_chat_sent_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json.clone(),
            )
            .await
        }
        super::sent_agent_messages::READ_SENT_AGENT_MESSAGES_ENDPOINT => {
            super::sent_agent_messages::handle_read_sent_agent_messages_http(
                state.clone(),
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/readSessionChatToolOutput" => {
            crate::session_chat_tool_outputs::handle_read_tool_output_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/setSessionChatView" => crate::session_chat_view::handle_set_session_chat_view_http(
            &state,
            endpoint.path,
            request_id,
            &body_json,
        ),
        "/api/readVoiceAgent" => {
            crate::voice_agent::handle_read_voice_agent_http(&state, endpoint.path, request_id)
                .await
        }
        "/api/readVoiceAgentShape" => {
            crate::voice_agent::handle_read_voice_agent_shape_http(
                &state,
                endpoint.path,
                request_id,
            )
            .await
        }
        "/api/voiceAgentClip" => {
            crate::voice_agent::handle_voice_agent_clip_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/voiceAgentText" => {
            crate::voice_agent::handle_voice_agent_text_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/forgetVoiceAgentMemory" => {
            crate::voice_agent::handle_forget_voice_agent_memory_http(
                &state,
                endpoint.path,
                request_id,
            )
            .await
        }
        "/api/setVoiceAgentSettings" => {
            crate::voice_agent::handle_set_voice_agent_settings_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/saveDictationRecording"
        | "/api/transcribeDictation"
        | "/api/dismissDictation"
        | "/api/listDictations"
        | "/api/readDictationAudio"
        | "/api/deleteDictation"
        | "/api/noteDictationRequest" => {
            crate::voice_agent::handle_dictation_recordings_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/readDictateSettings"
        | "/api/setDictateSettings"
        | "/api/readDictateEngine"
        | "/api/readDictateShape"
        | "/api/deleteOldSpeechModels"
        | "/api/skipDictationPolish" => {
            crate::voice_agent::handle_dictate_http(&state, endpoint.path, request_id, &body_json)
                .await
        }
        "/api/heyGhostexAbout" | "/api/heyGhostexCheck" | "/api/heyGhostexPick" => {
            crate::voice_agent::handle_hey_ghostex_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        path if crate::freefall::is_endpoint(path) => {
            crate::freefall::handle_freefall_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/setVoiceAgentKey" => {
            crate::voice_agent::handle_set_voice_agent_key_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/catchUpSession" => {
            crate::session_chat_catch_up::handle_catch_up_session_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/readSessionDetails" => {
            crate::session_details::handle_read_session_details_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/refreshAgentModelLineup" => {
            crate::agent_model_catalog::handle_refresh_agent_model_lineup_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::chat_compactions::SET_ENDPOINT => {
            crate::chat_compactions::handle_set_http(&state, endpoint.path, request_id, &body_json)
                .await
        }
        "/api/agentModelPickerOpened" => {
            crate::agent_model_reads::handle_picker_opened_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/readSessionWhere" => {
            crate::session_where::handle_read_session_where_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/stopSessionBackgroundTask" => {
            crate::session_details::handle_stop_session_background_task_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/reloadSessionConnectors" => {
            crate::connectors::handle_reload_session_connectors_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/restartSessionInMode" => {
            crate::session_chat_mode_restart::handle_restart_session_in_mode_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/stopAskingInChat" => {
            crate::stop_asking::handle_stop_asking_in_chat_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/readSessionFilesLinks" => {
            crate::session_files_links::handle_read_session_files_links_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/readSessionChatSkills" => {
            handle_read_session_chat_skills_http(&state, endpoint.path, request_id, &body_json)
                .await
        }
        "/api/readSessionChatFiles" => {
            handle_read_session_chat_files_http(&state, endpoint.path, request_id, &body_json).await
        }
        "/api/readSessionChatPullRequests" => {
            crate::session_chat_pull_requests::handle_read_session_chat_pull_requests_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/sendSessionChatMessage" => {
            // Who the text is from is the caller's to say, never the text's
            // (session_chat_send/sender_mark.rs).
            let mut body_json = body_json;
            // The text as sent, before the sender mark is added (for `message.sent` below).
            let sent_body = body_json.clone();
            let as_user_log = crate::session_chat_send::sender_mark::prepare(
                &state.paths,
                state.metadata.server_id.as_str(),
                &endpoint.path,
                &caller,
                &mut body_json,
            );
            let mut response = handle_send_session_chat_message_from(
                &state,
                &caller,
                endpoint.path,
                request_id.clone(),
                &body_json,
            )
            .await;
            crate::session_chat_send::sender_mark::record_as_user_log(as_user_log, &response);
            if response.response.status().is_success() {
                log_chat_form_send_if_answers(&state, &caller, &body_json);
                // Script extensions hear it (`message.sent`, extensions/script/service.rs).
                crate::extensions::script::service::observe_message_sent(&state, &sent_body);
            }
            crate::session_chat_send_diagnostics::record_response(
                &state,
                &request_id,
                &body_json,
                &mut response,
            )
            .await;
            response
        }
        // Who lists or withdraws is the caller, never the request's words (with_next.rs `HeldSender`).
        "/api/heldWithNext" => crate::session_chat_send::handle_held_with_next_http(
            &state,
            &caller,
            endpoint.path,
            request_id,
            &body_json,
        ),
        // Decodes and writes the image or file: off the async workers (`blocking_section`).
        "/api/saveSessionChatImage" => {
            crate::server::blocking_section(move || {
                handle_save_session_chat_image_http(&state, endpoint.path, request_id, &body_json)
            })
            .await
        }
        "/api/saveSessionChatAttachment" => {
            crate::server::blocking_section(move || {
                handle_save_session_chat_attachment_http(
                    &state,
                    endpoint.path,
                    request_id,
                    &body_json,
                )
            })
            .await
        }
        "/api/readSessionChatImage" => {
            let (fallback_path, fallback_id) = (endpoint.path.clone(), request_id.clone());
            let state = state.clone();
            tokio::task::spawn_blocking(move || {
                handle_read_session_chat_image_http(
                    endpoint.path,
                    request_id,
                    &body_json,
                    |params| crate::session_chat_files::session_chat_folder(&state, params),
                )
            })
            .await
            .unwrap_or_else(|_| {
                domain_error_response(
                    fallback_path,
                    fallback_id,
                    crate::domain::DomainStateError {
                        code: "internalError",
                        message: "Could not read the image.".to_string(),
                    },
                )
            })
        }
        "/api/answerSessionChatPrompt" => {
            let caller = caller.clone();
            let caller_for_log = caller.clone();
            let mut response = crate::session_chat_send_requests::send_once(
                &state,
                endpoint.path,
                request_id.clone(),
                &body_json,
                move |state, endpoint_path, request_id, body| {
                    let caller = caller.clone();
                    async move {
                        handle_answer_session_chat_prompt_http(
                            &state,
                            Some(&caller),
                            endpoint_path,
                            request_id,
                            &body,
                        )
                        .await
                    }
                },
            )
            .await;
            if response.response.status().is_success() {
                log_prompt_answer_http(&state, &caller_for_log, &body_json);
            }
            crate::session_chat_send_diagnostics::record_response(
                &state,
                &request_id,
                &body_json,
                &mut response,
            )
            .await;
            response
        }
        "/api/interruptSessionChat" => {
            handle_interrupt_session_chat_http(&state, endpoint.path, request_id, &body_json).await
        }
        /*
        CDXC:SessionChat 2026-09-02:
        Held open for the whole drive rather than queued-and-acknowledged: the
        answer a caller needs is whether Claude Code ACCEPTED the rewind, and
        that is only knowable once the driver has watched the dialog close.
        */
        "/api/rewindSessionChat" => {
            crate::session_chat_rewind::handle_rewind_session_chat_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/selectSessionChatModel" => {
            crate::session_chat_codex_picker::handle_select_session_chat_model_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/handoffSessionChatDraft" | "/api/replaceSessionChatDraft" => {
            let mut response = if endpoint.path == "/api/handoffSessionChatDraft" {
                handle_handoff_session_chat_draft_http(
                    &state,
                    endpoint.path,
                    request_id.clone(),
                    &body_json,
                )
                .await
            } else {
                handle_replace_session_chat_draft_http(
                    &state,
                    endpoint.path,
                    request_id.clone(),
                    &body_json,
                )
                .await
            };
            crate::session_chat_send_diagnostics::record_response(
                &state,
                &request_id,
                &body_json,
                &mut response,
            )
            .await;
            response
        }
        "/api/startSessionChatFirstMessage" | "/api/editSessionChatFirstMessage" => {
            crate::session_chat_first_message::handle_first_message_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/takeBackSessionChatQueuedMessage" => {
            crate::session_chat_send::handle_take_back_session_chat_queued_message_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/claimSessionChatLaunchDraft" => handle_claim_session_chat_launch_draft_http(
            &state,
            endpoint.path,
            request_id,
            &body_json,
        ),
        "/api/readSessionChatQueue"
        | "/api/queueSessionChatPrompt"
        | "/api/updateSessionChatQueuedPrompt"
        | "/api/removeSessionChatQueuedPrompt"
        | "/api/reorderSessionChatQueue"
        | "/api/sendSessionChatQueuedPrompt"
        | "/api/setSessionChatDraft"
        | "/api/acknowledgeSessionChatDraftHandoff" => {
            // A queued prompt is a send too: a repeated `sendRequestId` must not queue it twice.
            let mut body_json = body_json;
            let saves_own_draft = endpoint.path == "/api/setSessionChatDraft"
                && matches!(
                    caller,
                    // The web build and a phone over SSH call with the shared token.
                    Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
                );
            let as_user_log = if matches!(
                endpoint.path.as_str(),
                "/api/queueSessionChatPrompt" | "/api/updateSessionChatQueuedPrompt"
            ) {
                crate::session_chat_send::sender_mark::prepare(
                    &state.paths,
                    state.metadata.server_id.as_str(),
                    &endpoint.path,
                    &caller,
                    &mut body_json,
                )
            } else {
                None
            };
            let mut response = if endpoint.path == "/api/queueSessionChatPrompt" {
                let is_interactive_user_composer =
                    matches!(caller, Principal::Owner { .. } | Principal::Device { .. })
                        && body_json
                            .pointer("/params/via")
                            .and_then(Value::as_str)
                            .is_none();
                let (effective_body, route_info) =
                    match crate::session_chat_send::resolve_handoff_send_body(
                        &state,
                        &body_json,
                        is_interactive_user_composer,
                    ) {
                        Ok(pair) => pair,
                        Err(error) => {
                            return Ok(domain_error_response(endpoint.path, request_id, error));
                        }
                    };
                if route_info.is_some() {
                    if let Some(refused) = crate::server::check_routed_send(
                        &state,
                        &caller,
                        &endpoint.path,
                        &request_id,
                        &effective_body,
                    ) {
                        return Ok(refused);
                    }
                }
                let queue_state = state.clone();
                let queue_caller = caller.clone();
                let queued = crate::session_chat_send_requests::send_once(
                    &state,
                    endpoint.path,
                    request_id.clone(),
                    &effective_body,
                    move |_, endpoint_path, request_id, body| async move {
                        // The user's own prompt is recorded when the queue takes it, never for a
                        // replay (sender_mark.rs `note_accepted_user_send`): the scheduler may
                        // deliver it at once, and its quotes check the record.
                        let noted = crate::session_chat_send::sender_mark::note_accepted_user_send(
                            &queue_state.paths,
                            &body,
                        );
                        let response = handle_session_chat_queue_http(
                            &queue_state,
                            endpoint_path,
                            request_id,
                            &body,
                        )
                        .await;
                        if !response.response.status().is_success() {
                            crate::session_chat_send::sender_mark::withdraw_user_send(
                                &queue_state.paths,
                                noted,
                            );
                        } else {
                            // A lead's prompt queued for its linked session (`agents send
                            // --queue`) owes the turn it starts (agents/lead_links).
                            crate::agents::lead_links::note_lead_send_body(
                                &queue_state.paths,
                                &queue_caller,
                                &body,
                            );
                            log_chat_form_send_if_answers(&queue_state, &queue_caller, &body);
                            // `noted`: the user's own words, never an agent's message.
                            if noted.is_some() {
                                crate::achievements::note(&queue_state, "next-in-line");
                            }
                        }
                        response
                    },
                )
                .await;
                crate::session_chat_send::attach_send_route_info(queued, route_info).await
            } else {
                // An edit of a queued prompt records its new text the same way; only that route
                // was through `prepare`, which alone sets the mark.
                let noted = (endpoint.path == "/api/updateSessionChatQueuedPrompt")
                    .then(|| {
                        crate::session_chat_send::sender_mark::note_accepted_user_send(
                            &state.paths,
                            &body_json,
                        )
                    })
                    .flatten();
                let response = handle_session_chat_queue_http(
                    &state,
                    endpoint.path,
                    request_id.clone(),
                    &body_json,
                )
                .await;
                if !response.response.status().is_success() {
                    crate::session_chat_send::sender_mark::withdraw_user_send(&state.paths, noted);
                }
                response
            };
            crate::session_chat_send::sender_mark::record_as_user_log(as_user_log, &response);
            if response.response.status().is_success() {
                log_chat_form_send_if_answers(&state, &caller, &body_json);
                if saves_own_draft {
                    crate::session_draft_start::draft_saved(&state, &body_json);
                }
            }
            crate::session_chat_send_diagnostics::record_response(
                &state,
                &request_id,
                &body_json,
                &mut response,
            )
            .await;
            response
        }
        /*
        CDXC:SessionChat 2026-08-26:
        The evidence read behind a `composerNotReady` refusal. Domain-shaped
        because everything it needs is one session row plus one screen capture,
        and the capture is a direct socket read measured in single-digit
        milliseconds — the same one every screen-state reader already takes.
        */
        // On a blocking thread: a half-drawn Claude frame is looked at again and may be repaired
        // before the answer (`repair_unreadable_frame`), which waits about a second.
        "/api/readSessionTerminalTail" => {
            let (fallback_path, fallback_id) = (endpoint.path.clone(), request_id.clone());
            tokio::task::spawn_blocking(move || {
                handle_domain_http_blocking(
                    &state,
                    endpoint.path,
                    request_id,
                    &body_json,
                    |repository, _db, params, _| {
                        crate::session_chat_composer::read_session_terminal_tail(
                            repository,
                            &read_project_id(params)?,
                            &read_session_id(params)?,
                            params.get("agentId").and_then(Value::as_str),
                        )
                    },
                )
            })
            .await
            .unwrap_or_else(|_| {
                domain_error_response(
                    fallback_path,
                    fallback_id,
                    crate::domain::DomainStateError {
                        code: "internalError",
                        message: "Could not read the terminal screen.".to_string(),
                    },
                )
            })
        }
        // Copy Report (session_chat_report.rs).
        "/api/readSessionChatReport" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, _db, params, _| {
                    crate::session_chat_report::read_session_chat_report(
                        &state,
                        repository,
                        &read_project_id(params)?,
                        &read_session_id(params)?,
                    )
                },
            )
            .await
        }
        // One form, page or chart of the session's resource index, read back by its offsets
        // (session_chat_resources.rs).
        "/api/readSessionChatResource" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    crate::session_chat_resources::read_resource(
                        repository,
                        db,
                        &read_project_id(params)?,
                        &read_session_id(params)?,
                        params.get("id").and_then(Value::as_str).unwrap_or_default(),
                    )
                },
            )
            .await
        }
        // The question tags the session's chat asked and the next free one
        // (session_chat_open_questions/asked_tags.rs `read_question_tags`).
        "/api/readSessionChatQuestionTags" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    crate::session_chat_open_questions::read_question_tags(
                        &state,
                        db,
                        repository,
                        &read_project_id(params)?,
                        &read_session_id(params)?,
                        // `next-tag` takes the tag it prints; `visual check` only reads.
                        params.get("reserve").and_then(Value::as_bool) == Some(true),
                    )
                },
            )
            .await
        }
        "/api/switchSessionAcpToCli" => {
            if !caller.is_user_device() {
                return Ok(domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError {
                        code: "forbidden",
                        message:
                            "Only your own devices can switch a session between Native and Terminal mode."
                                .to_string(),
                    },
                ));
            }
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let project_id = match read_project_id(&params) {
                Ok(id) => id,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let session_id = match read_session_id(&params) {
                Ok(id) => id,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let interrupt = params
                .get("interrupt")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let telemetry_source = params
                .get("source")
                .and_then(Value::as_str)
                .and_then(|value| {
                    crate::telemetry::taxonomy::match_enum(
                        crate::telemetry::taxonomy::SESSION_MODE_SWITCH_SOURCES,
                        value,
                    )
                })
                .unwrap_or("unknown");
            let telemetry_client = params
                .get("client")
                .and_then(Value::as_str)
                .and_then(|value| {
                    crate::telemetry::taxonomy::match_enum(
                        crate::telemetry::taxonomy::SESSION_MODE_CLIENTS,
                        value,
                    )
                })
                .unwrap_or("unknown");
            match crate::acp::channel::switch_to_cli(
                &state,
                &project_id,
                &session_id,
                interrupt,
                telemetry_source,
                telemetry_client,
            )
            .await
            {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        "/api/switchSessionCliToAcp" => {
            if !caller.is_user_device() {
                return Ok(domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError {
                        code: "forbidden",
                        message:
                            "Only your own devices can switch a session between Native and Terminal mode."
                                .to_string(),
                    },
                ));
            }
            let params = match read_domain_rpc_params(&body_json) {
                Ok(params) => params,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let project_id = match read_project_id(&params) {
                Ok(id) => id,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let session_id = match read_session_id(&params) {
                Ok(id) => id,
                Err(error) => return Ok(domain_error_response(endpoint.path, request_id, error)),
            };
            let cancel = params
                .get("cancel")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let telemetry_source = params
                .get("source")
                .and_then(Value::as_str)
                .and_then(|value| {
                    crate::telemetry::taxonomy::match_enum(
                        crate::telemetry::taxonomy::SESSION_MODE_SWITCH_SOURCES,
                        value,
                    )
                })
                .unwrap_or("unknown");
            let telemetry_client = params
                .get("client")
                .and_then(Value::as_str)
                .and_then(|value| {
                    crate::telemetry::taxonomy::match_enum(
                        crate::telemetry::taxonomy::SESSION_MODE_CLIENTS,
                        value,
                    )
                })
                .unwrap_or("unknown");
            let outcome = if cancel {
                crate::acp::channel::cancel_switch_to_acp(&state, &project_id, &session_id).await
            } else {
                crate::acp::channel::switch_to_acp(
                    &state,
                    &project_id,
                    &session_id,
                    caller.is_user_device(),
                    telemetry_source,
                    telemetry_client,
                )
                .await
            };
            match outcome {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        "/api/switchEligibleSessionsToAcp" => {
            if !caller.is_user_device() {
                return Ok(domain_error_response(
                    endpoint.path,
                    request_id,
                    DomainStateError {
                        code: "forbidden",
                        message: "Only your own devices can bulk-switch sessions to Native mode."
                            .to_string(),
                    },
                ));
            }
            let params = read_domain_rpc_params(&body_json).unwrap_or_default();
            let telemetry_source = params
                .get("source")
                .and_then(Value::as_str)
                .and_then(|value| {
                    crate::telemetry::taxonomy::match_enum(
                        crate::telemetry::taxonomy::SESSION_MODE_SWITCH_SOURCES,
                        value,
                    )
                })
                .unwrap_or("unknown");
            let telemetry_client = params
                .get("client")
                .and_then(Value::as_str)
                .and_then(|value| {
                    crate::telemetry::taxonomy::match_enum(
                        crate::telemetry::taxonomy::SESSION_MODE_CLIENTS,
                        value,
                    )
                })
                .unwrap_or("unknown");
            match crate::acp::channel::switch_eligible_sessions_to_acp(
                &state,
                caller.is_user_device(),
                telemetry_source,
                telemetry_client,
            )
            .await
            {
                Ok(result) => routed_json(
                    Some(endpoint.path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(error) => domain_error_response(endpoint.path, request_id, error),
            }
        }
        "/api/exportSessionTranscript" => {
            handle_export_session_transcript_http(&state, endpoint.path, request_id, &body_json)
                .await
        }
        "/api/countSessionTranscriptTurns" => {
            crate::session_transcript_export::handle_count_session_transcript_turns_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/handoffToExistingSession" => {
            crate::session_handovers::handle_handoff_to_existing_session_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/recordSessionHandover" => {
            crate::session_handovers::handle_record_session_handover_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/listSessionHandovers" => {
            crate::session_handovers::handle_list_session_handovers_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        "/api/readSessionTranscriptSizes" => {
            handle_read_session_transcript_sizes_http(&state, endpoint.path, request_id, &body_json)
                .await
        }
        crate::visual_pages::READ_VISUAL_PAGE_THUMBNAIL_ENDPOINT => {
            crate::server::blocking_section(move || {
                crate::visual_pages::handle_read_visual_page_thumbnail_http(
                    &state,
                    endpoint.path,
                    request_id,
                    &body_json,
                )
            })
            .await
        }
        // It may read and prepare an HTML file (visual_pages/forward.rs).
        crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT => {
            let state = state.clone();
            let path = endpoint.path.clone();
            let body = body_json.clone();
            let id = request_id.clone();
            match tokio::task::spawn_blocking(move || {
                crate::visual_pages::handle_read_visual_page_http(&state, path, id, &body)
            })
            .await
            {
                Ok(routed) => routed,
                Err(_) => crate::server::domain_error_response(
                    endpoint.path,
                    request_id,
                    crate::domain::DomainStateError {
                        code: "internalError",
                        message: "Could not read the page.".to_string(),
                    },
                ),
            }
        }
        // It may read the page from another computer over its tunnel (exported.rs `export_url`).
        crate::visual_pages::EXPORT_VISUAL_PAGE_ENDPOINT => {
            let state = state.clone();
            let path = endpoint.path.clone();
            let body = body_json.clone();
            let id = request_id.clone();
            match tokio::task::spawn_blocking(move || {
                crate::visual_pages::handle_export_visual_page_http(&state, path, id, &body)
            })
            .await
            {
                Ok(routed) => routed,
                Err(_) => crate::server::domain_error_response(
                    endpoint.path,
                    request_id,
                    crate::domain::DomainStateError::bad_request("The page could not be exported."),
                ),
            }
        }
        crate::visual_pages::IMPORT_VISUAL_PAGE_ANSWERS_ENDPOINT => {
            crate::visual_pages::handle_import_visual_page_answers_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::visual_pages::READ_VISUAL_PAGE_SOURCE_ENDPOINT => {
            crate::server::blocking_section(move || {
                crate::visual_pages::handle_read_visual_page_source_http(
                    &state,
                    endpoint.path,
                    request_id,
                    &body_json,
                )
            })
            .await
        }
        // Refresh re-prepares HTML and may download external/loopback media (`videos/fetch.rs`),
        // so run it on `spawn_blocking` outside `blocking_section` rather than holding a shared
        // admission permit across network I/O.
        crate::visual_pages::REFRESH_VISUAL_PAGE_ENDPOINT => {
            let state = state.clone();
            let path = endpoint.path.clone();
            let body = body_json.clone();
            let id = request_id.clone();
            match tokio::task::spawn_blocking(move || {
                crate::visual_pages::handle_refresh_visual_page_http(&state, path, id, &body)
            })
            .await
            {
                Ok(routed) => routed,
                Err(_) => crate::server::domain_error_response(
                    endpoint.path,
                    request_id,
                    crate::domain::DomainStateError {
                        code: "internalError",
                        message: "Could not refresh the page.".to_string(),
                    },
                ),
            }
        }
        crate::visual_pages::STORE_VISUAL_PAGE_THUMBNAIL_ENDPOINT => {
            crate::server::blocking_section(move || {
                crate::visual_pages::handle_store_visual_page_thumbnail_http(
                    &state,
                    endpoint.path,
                    request_id,
                    &body_json,
                )
            })
            .await
        }
        crate::agent_message_deliveries::WATCH_AGENT_MESSAGE_DELIVERY_ENDPOINT => {
            let response = handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json.clone(),
                move |_, db, params, _| {
                    crate::agent_message_deliveries::handle_watch_agent_message_delivery(db, params)
                },
            )
            .await;
            // The sender's chat learns of the send before the agent's tool result reaches it.
            let sender = read_domain_rpc_params(&body_json).ok().and_then(|params| {
                Some((
                    params.get("senderProjectId")?.as_str()?.to_string(),
                    params.get("senderSessionId")?.as_str()?.to_string(),
                ))
            });
            if let Some((project_id, session_id)) = sender {
                super::super::coordinator_runtime::republish_session_chat(
                    &state,
                    &project_id,
                    &session_id,
                );
            }
            response
        }
        crate::visual_pages::RETIRE_VISUAL_PAGES_ENDPOINT => {
            crate::visual_pages::handle_retire_visual_pages_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::visual_pages::REPORT_VISUAL_PAGE_CARD_ENDPOINT => {
            crate::visual_pages::handle_report_visual_page_card_http(
                &state,
                &caller,
                endpoint.path,
                request_id,
                &body_json,
            )
        }
        crate::visual_pages::WITHDRAW_VISUAL_PAGE_ENDPOINT => {
            crate::visual_pages::handle_withdraw_http(&state, endpoint.path, request_id, &body_json)
                .await
        }
        crate::visual_pages::TAKE_BACK_VISUAL_PAGE_ANSWERS_ENDPOINT => {
            crate::visual_pages::handle_take_back_visual_page_answers_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::visual_pages::UNDO_WITHDRAW_VISUAL_PAGE_ENDPOINT => {
            crate::visual_pages::handle_undo_withdraw_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::visual_pages::REQUEST_VISUAL_PAGE_CHANGES_ENDPOINT => {
            crate::visual_pages::handle_request_changes_http(
                &state,
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::ghostex_cli::visual_page_check::CHECK_VISUAL_PAGE_ENDPOINT => {
            crate::ghostex_cli::visual_page_check::handle_check_visual_page_http(
                endpoint.path,
                request_id,
                &body_json,
            )
            .await
        }
        crate::visual_pages::PUBLISH_VISUAL_PAGE_ENDPOINT => {
            crate::server::blocking_section(move || {
                crate::visual_pages::handle_publish_visual_page_http(
                    &state,
                    &caller,
                    endpoint.path,
                    request_id,
                    &body_json,
                )
            })
            .await
        }
        _ => {
            return Err(RouteHttpRequest {
                state,
                endpoint,
                request_id,
                body_json,
                token_extension_id,
                caller,
            });
        }
    })
}

fn log_prompt_answer_http(
    state: &crate::server::AppState,
    caller: &crate::security::Principal,
    body_json: &Value,
) {
    let Some(params) = body_json.get("params").and_then(Value::as_object) else {
        return;
    };
    let prompt_kind = params
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // Skip pure UI bookkeeping events that are not user/agent answers.
    if matches!(
        prompt_kind,
        "pageOpened" | "questionLater" | "questionRemind" | "questionStar" | "pingRead"
    ) {
        return;
    }
    let default_surface = if params.get("relayedFrom").is_some() {
        "coordinator_card"
    } else if prompt_kind == "questionRemove" {
        "inbox_dismiss"
    } else {
        "chat_card"
    };
    let origin = crate::answer_sender_log::AnswerOrigin::from_chat_rpc(
        caller,
        Some(params),
        default_surface,
    );
    let mut details = serde_json::Map::new();
    if let Some(project_id) = params.get("projectId").and_then(Value::as_str) {
        details.insert("projectId".to_string(), serde_json::json!(project_id));
    }
    if let Some(session_id) = params.get("sessionId").and_then(Value::as_str) {
        details.insert("sessionId".to_string(), serde_json::json!(session_id));
    }
    if !prompt_kind.is_empty() {
        details.insert("promptKind".to_string(), serde_json::json!(prompt_kind));
    }
    if let Some(question_id) = params.get("questionId").and_then(Value::as_str) {
        details.insert("questionId".to_string(), serde_json::json!(question_id));
    }
    crate::answer_sender_log::log_answer_submitted(state, &origin, "chat_prompt", details);
}

fn log_chat_form_send_if_answers(
    state: &crate::server::AppState,
    caller: &crate::security::Principal,
    body_json: &Value,
) {
    let Some(params) = body_json.get("params").and_then(Value::as_object) else {
        return;
    };
    let Some(text) = params.get("text").and_then(Value::as_str) else {
        return;
    };
    if !text.contains("<ghostex-page-answers") {
        return;
    }
    // Internal Live page delivery / question_forms / import calls already log at their own source.
    let send_id = params
        .get("sendRequestId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if send_id.starts_with("visual-page-delivery-")
        || send_id.starts_with("visual-page-import-")
        || send_id.starts_with("question-form-")
    {
        return;
    }
    let origin =
        crate::answer_sender_log::AnswerOrigin::from_chat_rpc(caller, Some(params), "chat_form");
    let mut details = serde_json::Map::new();
    if let Some(project_id) = params.get("projectId").and_then(Value::as_str) {
        details.insert("projectId".to_string(), serde_json::json!(project_id));
    }
    if let Some(session_id) = params.get("sessionId").and_then(Value::as_str) {
        details.insert("sessionId".to_string(), serde_json::json!(session_id));
    }
    if let Some(page_id) = crate::answer_sender_log::page_id_from_answers_envelope(text) {
        details.insert("pageId".to_string(), serde_json::json!(page_id));
    }
    crate::answer_sender_log::log_answer_submitted(state, &origin, "chat_form", details);
}
