//! Prompt routes: delayed sends, pinned and saved prompts with their tags, session agent notes, and prompt-history search.

use serde_json::Value;

use super::*;

pub(super) async fn route_prompts_http(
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
        // A new delayed send while the Delayed Send Staff pick is off is refused; cancelling and
        // postponing one already scheduled stay (CDXC:DelayedSend 2026-11-28, delayed_actions_feature.rs).
        "/api/scheduleDelayedSend"
            if !crate::delayed_actions_feature::delayed_send_on(&state.paths) =>
        {
            routed_json(
                Some(endpoint.path),
                StatusCode::BAD_REQUEST,
                rpc_error(
                    "badRequest",
                    &crate::delayed_actions_feature::delayed_send_off_message(),
                    Some(request_id),
                ),
            )
        }
        "/api/scheduleDelayedSend" | "/api/cancelDelayedSend" | "/api/postponeDelayedSend" => {
            crate::server::blocking_section(move || {
                handle_delayed_send_http(&state, endpoint.path, request_id, &body_json)
            })
            .await
        }
        "/api/savePinnedPrompt" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, _, params, _| repository.save_pinned_prompt(params),
            )
            .await
        }
        "/api/saveStashedPrompt" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let result = repository.save_stashed_prompt(params)?;
                    // A re-save of the same text (`created: false`) is not a new saved prompt.
                    if result.get("created").and_then(Value::as_bool) == Some(true) {
                        crate::telemetry::feature_used(
                            "saved_prompt",
                            "created",
                            crate::telemetry::feature_client_for(&caller),
                        );
                    }
                    if let Some((project_id, session_id)) = result
                        .get("prompt")
                        .and_then(Value::as_object)
                        .and_then(|prompt| {
                            prompt
                                .get("projectId")
                                .and_then(Value::as_str)
                                .zip(prompt.get("sessionId").and_then(Value::as_str))
                        })
                    {
                        schedule_presentation_session_delta(
                            &state, db, repository, project_id, session_id,
                        )?;
                    }
                    Ok(result)
                },
            )
            .await
        }
        "/api/listStashedPrompts" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, _, params, _| repository.list_stashed_prompts(params),
            )
            .await
        }
        "/api/deleteStashedPrompt" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let result = repository.delete_stashed_prompt(params)?;
                    if let Some((project_id, session_id)) = result
                        .get("projectId")
                        .and_then(Value::as_str)
                        .zip(result.get("sessionId").and_then(Value::as_str))
                    {
                        schedule_presentation_session_delta(
                            &state, db, repository, project_id, session_id,
                        )?;
                    }
                    Ok(result)
                },
            )
            .await
        }
        /*
        CDXC:SavedPrompts 2026-08-23:
        The Saved Prompts tag catalogue is daemon-owned like the prompts
        themselves, so every client filters the same rail instead of keeping a
        private list that drifts per machine.
        */
        "/api/saveStashedPromptTag" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, _, params, _| repository.save_stashed_prompt_tag(params),
            )
            .await
        }
        "/api/deleteStashedPromptTag" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, _, params, _| repository.delete_stashed_prompt_tag(params),
            )
            .await
        }
        "/api/setStashedPromptTags" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, _, params, _| repository.set_stashed_prompt_tags(params),
            )
            .await
        }
        /*
        CDXC:SessionNotes 2026-08-24:
        A saved note changes what the sidebar row renders (the note dot and the
        hover tooltip), so the save schedules the same presentation delta
        `/api/updateSession` does instead of asking every client to refetch.
        The read is a pure lookup and schedules nothing.
        */
        "/api/saveSessionAgentNote" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, db, params, _| {
                    let result = repository.save_session_agent_note(params)?;
                    /*
                    Delta targets come from the repository result (the canonical
                    session-row ids), not the raw request params: a coercible
                    non-string id in the body would otherwise schedule a bogus
                    ("", "") delta that broadcasts `sessionRemoved` to every
                    client. Same id source as the /api/createSession arm.
                    */
                    let project_id = result
                        .get("projectId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let session_id = result
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if !project_id.is_empty() && !session_id.is_empty() {
                        schedule_presentation_session_delta(
                            &state,
                            db,
                            repository,
                            &project_id,
                            &session_id,
                        )?;
                    }
                    Ok(result)
                },
            )
            .await
        }
        "/api/readSessionAgentNote" => {
            handle_domain_http(
                state.clone(),
                endpoint.path,
                request_id,
                body_json,
                move |repository, _, params, _| repository.read_session_agent_note(params),
            )
            .await
        }
        // Search by Prompt (desktop) and the phone's Find; `ghostex f` searches in its own process
        // and reports `prompt_find` `opened` itself (ghostex_cli/launchers.rs).
        "/api/searchAgentPrompts" => {
            // Scans every agent's prompt history on disk: off the async workers.
            let response = crate::server::blocking_section(move || {
                handle_search_agent_prompts_http(&state, endpoint.path, request_id, &body_json)
            })
            .await;
            if response.response.status().is_success() {
                crate::telemetry::feature_used(
                    "prompt_find",
                    "searched",
                    crate::telemetry::feature_client_for(&caller),
                );
            }
            response
        }
        "/api/readAgentPromptText" => {
            crate::server::blocking_section(move || {
                handle_read_agent_prompt_text_http(&state, endpoint.path, request_id, &body_json)
            })
            .await
        }
        "/api/toggleAgentPromptFavorite" => {
            crate::server::blocking_section(move || {
                handle_toggle_agent_prompt_favorite_http(
                    &state,
                    endpoint.path,
                    request_id,
                    &body_json,
                )
            })
            .await
        }
        "/api/resolveAgentPromptLaunch" => {
            let response = crate::server::blocking_section(move || {
                handle_resolve_agent_prompt_launch_http(
                    &state,
                    endpoint.path,
                    request_id,
                    &body_json,
                )
            })
            .await;
            if response.response.status().is_success() {
                crate::telemetry::feature_used(
                    "prompt_find",
                    "picked",
                    crate::telemetry::feature_client_for(&caller),
                );
            }
            response
        }
        _ => {
            return Err(RouteHttpRequest {
                state,
                endpoint,
                request_id,
                body_json,
                token_extension_id,
                caller,
            })
        }
    })
}
