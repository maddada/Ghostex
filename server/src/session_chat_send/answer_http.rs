use super::*;
use crate::server::autopilot_terminal_card::{asks_another, readable_request};
use ghostex_gx_protocol::snooze::SnoozeFor;

/*
CDXC:SessionChat 2026-08-01:
Second source for the question card, used when agent hooks never reported one:
re-read the session's transcript tail and look for an AskUserQuestion tool call
that has no tool result yet. Bounded to a short window and only reached on an
explicit answer action, so the directory scan cost is paid once per answer.
*/
pub(crate) const SESSION_CHAT_PROMPT_SCAN_LIMIT: usize = 60;

pub(crate) fn transcript_pending_question_prompt(
    session: &Value,
) -> Option<crate::session_chat::SessionChatInteractivePrompt> {
    let transcript_agent = crate::session_chat::resolve_session_chat_transcript_agent(
        session_chat_agent_for_session(session).as_deref(),
    )?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        transcript_agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    // Read for every running session on each recovery pass (accounts/recovery.rs) and on sends;
    // kept while the transcript is unchanged (`file_memo`).
    static MEMO: std::sync::LazyLock<
        crate::file_memo::FileMemo<Option<crate::session_chat::SessionChatInteractivePrompt>>,
    > = std::sync::LazyLock::new(crate::file_memo::FileMemo::new);
    MEMO.get_or_read(&path, || {
        let page = crate::session_chat::read_session_chat_tail_page(
            transcript_agent,
            &path,
            SESSION_CHAT_PROMPT_SCAN_LIMIT,
            None,
        )
        .ok()?;
        let crate::session_chat::SessionChatTailPage::Page { messages, .. } = &*page else {
            return None;
        };
        crate::session_chat::scan_transcript_prompt_state(messages)
            .pending()
            .cloned()
    })
}

/*
CDXC:SessionChat 2026-11-29 DECISION:
Supersedes the 2026-11-05 rule that left every Deny unbound (Q199 / #806): an answer that names the approval it showed (`promptTool`, `promptSummary`, `toolUseId`, or `noticeDetectedAt`) is checked against what is showing now on both Allow and Deny, so a late Allow or Deny from a chat card or the voice agent is refused when a different approval replaced it. Answers and Denys from older clients, the CLI or Autopilot that name no card stay unbound and keep working as before.
SEE-ALSO: packages/gx-chat-core/src/questions/terminal_prompts.rs and actions.rs (what the chat core sends), server/src/voice_agent/tools.rs (what the voice agent remembers and sends).
*/
/// Checks that the answer targets the prompt its card showed; returns the notice it was checked
/// against when the answer names one (`noticeDetectedAt`).
#[crate::one_copy]
async fn verify_answer_targets_shown_prompt(
    state: &AppState,
    target: &SessionChatSendTarget,
    params: &serde_json::Map<String, Value>,
) -> Result<Option<crate::session_chat_notice::SessionChatTerminalNotice>, DomainStateError> {
    let changed = prompt_changed;
    let over = || over_approvals::approval_over(&target.project_id, &target.session_id, params);
    if let Some(shown) = params
        .get("noticeDetectedAt")
        .and_then(Value::as_str)
        .filter(|shown| !shown.is_empty())
    {
        let agent = session_chat_agent_for_session(&target.session).map(|agent| {
            crate::session_chat_follower::omp_agent_for_pi_transcript(&target.session, agent)
        });
        let detected = crate::session_chat_options::SessionChatOptionDetector::new(state)
            .detect(
                &target.project_id,
                &target.session_id,
                agent.as_deref(),
                true,
            )
            .await;
        let screen_read = detected.captured;
        let current = crate::session_chat_notice::resolve_session_chat_terminal_notice(
            &target.project_id,
            &target.session_id,
            detected.notice,
        );
        return match current {
            Some(notice) if notice.detected_at == shown => Ok(Some(notice)),
            // Nothing else is asked: an approval that was answered says how it ended.
            None if screen_read
                && (params.get("kind").and_then(Value::as_str) == Some("approval")
                    || over_approvals::how_it_ended(
                        &target.project_id,
                        &target.session_id,
                        params,
                    )
                    .is_some()) =>
            {
                Err(over())
            }
            _ => Err(changed()),
        };
    }
    if let Some(shown_tool) = params.get("promptTool").and_then(Value::as_str) {
        let shown_summary = params.get("promptSummary").and_then(Value::as_str);
        let shown_tool_use_id = params
            .get("toolUseId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty());
        // A Native chat's card is checked against the request its host waits on, not the row's
        // copy (acp/waiting_request.rs).
        let stored = if crate::acp::session_is_acp(&target.session) {
            let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
            let front = tokio::task::spawn_blocking(move || {
                crate::acp::waiting_request::host_front_request(&project_id, &session_id)
            })
            .await
            .unwrap_or(crate::acp::waiting_request::HostRequest::NoAnswer);
            match front {
                crate::acp::waiting_request::HostRequest::Waiting(prompt) => Some(prompt),
                crate::acp::waiting_request::HostRequest::Nothing => return Err(over()),
                crate::acp::waiting_request::HostRequest::NoAnswer => None,
            }
        } else {
            match crate::agents::session_chat_prompt_setting(&target.session) {
                Some(stored) => crate::session_chat::parse_stored_session_chat_prompt(&stored),
                None => return Err(over()),
            }
        };
        let same = match stored {
            Some(crate::session_chat::SessionChatInteractivePrompt::Approval {
                tool,
                summary,
                tool_use_id,
                ..
            }) => {
                tool == shown_tool
                    && summary.as_deref() == shown_summary
                    && match shown_tool_use_id {
                        Some(shown) => tool_use_id.as_deref() == Some(shown),
                        None => true,
                    }
            }
            _ => false,
        };
        if !same {
            return Err(changed());
        }
    }
    Ok(None)
}

/// Refuses an answer to a Native chat's approval once its stored card is right again, so the card
/// the user pressed is gone (or shows what is asked now) by the time they read why.
#[crate::one_copy]
async fn refuse_native_approval(
    state: &AppState,
    target: &SessionChatSendTarget,
    endpoint_path: String,
    request_id: String,
    error: DomainStateError,
) -> RoutedResponse {
    crate::acp::card_check::check(state, &target.project_id, &target.session_id).await;
    domain_error_response(endpoint_path, request_id, error)
}

fn permission_prompt_in(
    notice: Option<crate::session_chat_notice::SessionChatTerminalNotice>,
) -> Option<crate::session_chat_notice::SessionChatTerminalNotice> {
    notice.filter(|notice| notice.shows_approval())
}

/// What the terminal asks now, a plan or another dialog included: a hook's card can stand for any.
async fn question_now(
    state: &AppState,
    target: &SessionChatSendTarget,
) -> Option<crate::session_chat_notice::SessionChatTerminalNotice> {
    let agent = session_chat_agent_for_session(&target.session);
    let read = crate::session_chat_options::SessionChatOptionDetector::new(state)
        .detect(
            &target.project_id,
            &target.session_id,
            agent.as_deref(),
            true,
        )
        .await;
    crate::session_chat_notice::resolve_session_chat_terminal_notice(
        &target.project_id,
        &target.session_id,
        read.notice,
    )
    .filter(|notice| notice.blocks_input() || notice.dialog.is_some())
}

/// Remembers how a terminal approval was answered: on its prompt's rows, or on the hook's card.
fn note_terminal_approval(
    state: &AppState,
    target: &SessionChatSendTarget,
    params: &serde_json::Map<String, Value>,
    permission_notice: Option<crate::session_chat_notice::SessionChatTerminalNotice>,
    allowed: bool,
) {
    if permission_notice.is_none() && params.get("kind").and_then(Value::as_str) != Some("approval")
    {
        return;
    }
    let prompt = crate::agents::session_chat_prompt_setting(&target.session)
        .as_deref()
        .and_then(crate::session_chat::parse_stored_session_chat_prompt);
    // The answer is a key, which goes to the prompt that is up, whatever the hook's card asks: an
    // agent that makes two requests at once shows the first and stores the last.
    let up = permission_notice.or_else(|| {
        permission_prompt_in(
            crate::session_chat_options::cached_session_chat_terminal_notice(
                state,
                &target.project_id,
                &target.session_id,
            ),
        )
    });
    let prompt = prompt.filter(|card| {
        !up.as_ref()
            .and_then(readable_request)
            .is_some_and(|shown| asks_another(&shown, card))
    });
    over_approvals::note_answered_approval(
        &target.project_id,
        &target.session_id,
        prompt.as_ref(),
        up.map(|up| up.detected_at),
        allowed,
    );
    over_approvals::note_typed(&target.project_id, &target.session_id);
}

/// Refuses another agent for `thread` while its account keeps its chats apart.
fn may_switch_agent(state: &AppState, thread: &(String, String)) -> Result<(), DomainStateError> {
    let db = crate::joined_chat::switch::open(state)?;
    let session = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&thread.0, &thread.1)?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
    crate::accounts::apart::leaving::refuse(&db, &session)
}

/*
CDXC:Coordinators 2026-11-05 DECISION:
User: answer a thread's approval card from its coordinator's chat, "and u pick whatever i picked here". The coordinator's chat sends the thread's own answer (the one the thread's card would send) for the thread's session, plus `relayedFrom` naming the coordinator and the card. It is applied only while that card is still the thread's (coordinators/relay.rs `begin_relayed_answer`), then through every guard the thread's own card has; an applied one writes the thread's "Approved from <coordinator>" line. Only a person's click sends one: the CLI refuses `relayedFrom` (ghostex_cli/rpc.rs).
*/
#[crate::one_copy]
pub(crate) async fn handle_answer_session_chat_prompt_http(
    state: &AppState,
    caller: Option<&crate::security::Principal>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    if let Ok(params) = read_domain_rpc_params(body) {
        let thread = (
            params
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
        if let Some(error) = crate::coordinators::refuse_agent_answer(&thread, &params)
            .or_else(|| refuse_unusable_question_bind(&params))
        {
            return domain_error_response(endpoint_path, request_id, error);
        }
    }
    // `peerRelay` stays on the call only when that computer's gxserver sent it (route_http/dispatch.rs
    // `drop_unrelayed_card_answer`), and is taken only in the arm below.
    let peer_relayed = body
        .pointer(&format!(
            "/params/{}",
            crate::coordinators::PEER_RELAY_PARAM
        ))
        .is_some()
        && body.pointer("/params/relayedFrom").is_none();
    let relayed = match read_domain_rpc_params(body) {
        Ok(params) if params.contains_key("relayedFrom") => {
            let worker_state = state.clone();
            let begun = tokio::task::spawn_blocking(move || {
                let thread = (
                    params
                        .get("projectId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    params
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                );
                let db = open_gxserver_database(&worker_state.paths).map_err(|error| {
                    DomainStateError {
                        code: "internalError",
                        message: format!("SQLite gxserver state error: {error}"),
                    }
                })?;
                let repository =
                    DomainRepository::new(&db, worker_state.metadata.server_id.as_str());
                crate::coordinators::begin_relayed_answer(&db, &repository, &thread, &params)
                    .unwrap_or_else(|| Err(DomainStateError::bad_request("No relayed answer.")))
            })
            .await;
            match begun {
                Ok(Ok(relayed)) => Some(relayed),
                Ok(Err(error)) => return domain_error_response(endpoint_path, request_id, error),
                Err(_) => {
                    return domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError {
                            code: "internalError",
                            message: "Could not check the relayed answer.".to_string(),
                        },
                    );
                }
            }
        }
        // The user's pick on this thread's card in a coordinator's chat on another computer, sent
        // by that computer's gxserver (coordinators/remote_relay.rs); `peerRelay` reaches here only
        // from a peer with the header only that gxserver sets (route_http/dispatch.rs).
        Ok(params) if params.contains_key(crate::coordinators::PEER_RELAY_PARAM) => {
            let Some(crate::security::Principal::Peer { server_id, .. }) = caller else {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError::bad_request(
                        "A relayed answer names its coordinator and card.",
                    ),
                );
            };
            let peer_server = server_id.clone();
            let worker_state = state.clone();
            let begun = tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&worker_state.paths).map_err(|error| {
                    DomainStateError {
                        code: "internalError",
                        message: format!("SQLite gxserver state error: {error}"),
                    }
                })?;
                let repository =
                    DomainRepository::new(&db, worker_state.metadata.server_id.as_str());
                crate::coordinators::begin_peer_relayed_answer(&repository, &peer_server, &params)
                    .unwrap_or_else(|| Err(DomainStateError::bad_request("No relayed answer.")))
            })
            .await;
            match begun {
                Ok(Ok(relayed)) => Some(relayed),
                Ok(Err(error)) => return domain_error_response(endpoint_path, request_id, error),
                Err(_) => {
                    return domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError {
                            code: "internalError",
                            message: "Could not check the relayed answer.".to_string(),
                        },
                    );
                }
            }
        }
        _ => None,
    };
    // A relayed answer goes to the thread it was picked for, not to the coordinator's chat the
    // host stamped on the call (coordinators/relay.rs `relayed_thread`), naming the card it was
    // clicked on when it names none (`name_clicked_approval`).
    // Switch to <agent> on a limit card (coordinators/relay.rs `switch_agent_offer`) is Stop on the
    // thread, here or on its computer, and then the same thread goes on with that agent below
    // (joined_chat/switch.rs). One on another computer, or whose new agent did not start, is
    // carried on in a new thread by the coordinator instead.
    let switch_agent = body
        .pointer("/params")
        .filter(|params| params["kind"] == "switchAgent")
        .map(|params| params["agentId"].as_str().unwrap_or("claude").to_string());
    // The same pick on the thread's own card (accounts/next_model.rs `Offer`).
    if let (None, Some(agent_id)) = (&relayed, &switch_agent) {
        return switch_on_own_card(state, caller, endpoint_path, request_id, body, agent_id).await;
    }
    // The thread's own computer looks at its account before the wait is stopped: a coordinator can
    // answer a card without the button, and the card can be from before the account was kept apart.
    // How it waits now, for a switch that doesn't come about: Stop ends the wait.
    let mut waiting = crate::accounts::next_model::Waiting::default();
    let asks_to_switch = switch_agent.is_some()
        || peer_relayed && body.pointer("/params/switchesAgent") == Some(&json!(true));
    if let Some(relayed) = relayed
        .as_ref()
        .filter(|relayed| asks_to_switch && relayed.server_id.is_none())
    {
        let (worker_state, relayed) = (state.clone(), relayed.clone());
        let may = tokio::task::spawn_blocking(move || {
            let may = may_switch_agent(&worker_state, &relayed.thread);
            if may.is_err() {
                crate::coordinators::settle_answer(&worker_state, &relayed, false);
            }
            may.map(|()| crate::accounts::next_model::waiting(&worker_state, &relayed.thread))
        })
        .await
        .unwrap_or_else(|error| Err(DomainStateError::corrupt_state(error.to_string())));
        match may {
            Ok(now) => waiting = now,
            Err(error) => return domain_error_response(endpoint_path, request_id, error),
        }
    }
    let rerouted = relayed.as_ref().map(|relayed| {
        let mut body = body.clone();
        if let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) {
            params.insert("projectId".into(), Value::String(relayed.thread.0.clone()));
            params.insert("sessionId".into(), Value::String(relayed.thread.1.clone()));
            if switch_agent.is_some() {
                params.insert("kind".into(), json!("stopRecovery"));
                params.remove("agentId");
                if relayed.server_id.is_some() {
                    params.insert("switchesAgent".into(), json!(true));
                }
            }
            relayed.name_clicked_approval(params);
        }
        body
    });
    let response = match relayed
        .as_ref()
        .and_then(|relayed| Some((relayed, relayed.server_id.clone()?)))
    {
        // A thread on another computer: the answer goes to that computer, which checks the card
        // is still the one shown and applies it through its own card's checks.
        Some((relayed, server_id)) => {
            let mut params = rerouted
                .as_ref()
                .and_then(|body| body.get("params"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            // Turn on changes that computer's saved accounts, so only the user may click it, as
            // for a thread here; that computer takes it from this gxserver as the user's click.
            if let (Some(caller), Some(params)) = (caller, params.as_object()) {
                if params.get("kind").and_then(Value::as_str) == Some("accountTurnOn") {
                    if let Some(error) = crate::server::accounts_http::refuse_non_user_account_op(
                        caller,
                        "setEnabled",
                        params,
                    ) {
                        return domain_error_response(endpoint_path, request_id, error);
                    }
                }
            }
            if let Some(params) = params.as_object_mut() {
                params.remove("relayedFrom");
                params.insert(
                    crate::coordinators::PEER_RELAY_PARAM.to_string(),
                    relayed.peer_relay(),
                );
            }
            let sent = tokio::task::spawn_blocking(move || {
                let Some(computer) = crate::connected_computers::find(&server_id)
                    .filter(|computer| computer.agent_access)
                else {
                    return Err(
                        "That thread's computer isn't connected. Try again once it is.".to_string(),
                    );
                };
                crate::coordinators::send_relayed_answer(&computer, params)
            })
            .await
            .unwrap_or_else(|_| Err("Could not send the answer.".to_string()));
            match sent {
                Ok(result) => routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, result),
                ),
                Err(message) => domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "invalidState",
                        message,
                    },
                ),
            }
        }
        None => {
            answer_session_chat_prompt(
                state,
                caller,
                endpoint_path,
                request_id,
                rerouted.as_ref().unwrap_or(body),
                relayed.is_some() && peer_relayed,
            )
            .await
        }
    };
    if let (Some(relayed), Some(agent_id)) = (relayed.as_ref(), switch_agent.as_deref()) {
        if response.response.status().is_success() {
            let server_id = relayed
                .server_id
                .clone()
                .unwrap_or_else(|| state.metadata.server_id.to_string());
            let thread_ref = crate::ids::create_global_session_ref(
                &server_id,
                &relayed.thread.0,
                &relayed.thread.1,
            );
            let worker_state = state.clone();
            let thread = relayed.thread.clone();
            let parent = relayed.coordinator.clone();
            let (title, is_coordinator) = tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&worker_state.paths).ok()?;
                let repository =
                    DomainRepository::new(&db, worker_state.metadata.server_id.as_str());
                let title = repository
                    .get_session(&thread.0, &thread.1)
                    .ok()
                    .flatten()
                    .map(|session| crate::coordinators::thread_title_of(&session))
                    .unwrap_or_default();
                let is_coord = crate::coordinators::read_coordinator(&db, &parent.0, &parent.1)
                    .ok()
                    .flatten()
                    .is_some();
                Some((title, is_coord))
            })
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| (String::new(), true));
            let state = std::sync::Arc::new(state.clone());
            let (relayed_thread, coordinator) =
                (relayed.thread.clone(), relayed.coordinator.clone());
            let (here, key) = (relayed.server_id.is_none(), relayed.key.clone());
            let agent_id = agent_id.to_string();
            // The new agent takes a moment to come up; the click is answered before that.
            tokio::spawn(async move {
                let switched = if here {
                    crate::accounts::next_model::switch_from_card(
                        &state,
                        &relayed_thread,
                        &agent_id,
                        waiting,
                    )
                    .await
                } else {
                    None
                };
                let message = if let Some(label) = &switched {
                    crate::coordinators::switched_agent_message(&thread_ref, &title, label)
                } else if is_coordinator {
                    crate::coordinators::switch_agent_message(&thread_ref, &title, &agent_id)
                } else {
                    crate::coordinators::switch_agent_lead_message(&thread_ref, &title, &agent_id)
                };
                let send_id = format!("switch-agent-{}-{key}", relayed_thread.1);
                if let Err(error) =
                    crate::server::send_to_coordinator(&state, &coordinator, &message, &send_id)
                        .await
                {
                    eprintln!(
                        "could not tell the coordinator about the thread's other agent: {error}"
                    );
                }
            });
        }
    }
    // A thread on another computer: that computer's own list follows, and it is read from there.
    let elsewhere = (relayed.as_ref()).is_some_and(|relayed| relayed.server_id.is_some());
    if let Some(relayed) = relayed {
        let applied = response.response.status().is_success();
        // A terminal key or Turn on leaves the card open (`non_final`): the thread still shows it.
        if applied && peer_relayed && !relayed.non_final {
            crate::coordinators::note_peer_answer_applied(&relayed.thread);
        }
        let worker_state = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            crate::coordinators::settle_answer(&worker_state, &relayed, applied)
        })
        .await;
    }
    if response.response.status().is_success() && !elsewhere {
        // Every other answer shows in the readings after it.
        if let Some(params) = read_domain_rpc_params(rerouted.as_ref().unwrap_or(body))
            .ok()
            .filter(|params| {
                let kind = params.get("kind").and_then(Value::as_str);
                matches!(kind, Some("approval" | "terminalChoice"))
            })
        {
            crate::coordinators::question_answered(state, &params).await;
        }
    }
    response
}

/// Switch to <model> on a limited thread's own card: its wait ends like Stop, then the same thread
/// goes on with that agent, which takes a moment to come up.
async fn switch_on_own_card(
    state: &AppState,
    caller: Option<&crate::security::Principal>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    agent_id: &str,
) -> RoutedResponse {
    let mut stop = body.clone();
    let mut thread = (String::new(), String::new());
    if let Some(params) = stop.get_mut("params").and_then(Value::as_object_mut) {
        let id = |key: &str| {
            let value = params.get(key).and_then(Value::as_str);
            value.unwrap_or_default().to_string()
        };
        thread = (id("projectId"), id("sessionId"));
        params.insert("kind".into(), json!("stopRecovery"));
        params.remove("agentId");
    }
    let (worker, key, wanted) = (state.clone(), thread.clone(), agent_id.to_string());
    let may = tokio::task::spawn_blocking(move || {
        may_switch_agent(&worker, &key)?;
        crate::accounts::next_model::offers(&worker, &key, &wanted)?;
        Ok(crate::accounts::next_model::waiting(&worker, &key))
    })
    .await
    .unwrap_or_else(|error| Err(DomainStateError::corrupt_state(error.to_string())));
    let waiting = match may {
        Ok(waiting) => waiting,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let response =
        answer_session_chat_prompt(state, caller, endpoint_path, request_id, &stop, false).await;
    if response.response.status().is_success() {
        let (state, agent_id) = (std::sync::Arc::new(state.clone()), agent_id.to_string());
        tokio::spawn(async move {
            crate::accounts::next_model::switch_from_card(&state, &thread, &agent_id, waiting)
                .await;
        });
    }
    response
}

#[crate::one_copy]
async fn answer_session_chat_prompt(
    state: &AppState,
    caller: Option<&crate::security::Principal>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    // The user's click in a coordinator's chat on another computer, checked there and here
    // (`peerRelay` with the header only that computer's gxserver sets, its thread and live card).
    peer_user_click: bool,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let target = match resolve_session_chat_send_target(state, &params, "answerSessionChatPrompt") {
        Ok(target) => target,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let kind = params
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // The limit card's "Continue with Opus 5.5 on ST" (server/src/accounts/model_fallback.rs):
    // the same step as `agentAccounts` `continueWithModel`, so it runs where account switches run.
    // The Compact first checkbox on the coordinator's stopped-threads card or on the limit card
    // after a restart (CDXC:AgentProviders 2026-11-14 in server/src/carry_on_compaction.rs).
    if kind == "compactFirst" {
        let checked = params.get("checked").and_then(Value::as_bool) == Some(true);
        let coordinator = (target.project_id.clone(), target.session_id.clone());
        // One thread's tick on the stopped-threads card (Q68); absent from older clients' single box.
        let thread = params
            .get("threadProjectId")
            .and_then(Value::as_str)
            .zip(params.get("threadSessionId").and_then(Value::as_str))
            .map(|(project, session)| (project.to_string(), session.to_string()));
        let result = if crate::coordinators::set_stopped_threads_compact(
            &coordinator,
            thread.as_ref(),
            checked,
        ) {
            Ok(())
        } else {
            let mut request = params.clone();
            request.insert("operation".to_string(), json!("compactFirst"));
            let state = state.clone();
            tokio::task::spawn_blocking(move || {
                crate::accounts::endpoint::dispatch(&state, &request).map(|_| ())
            })
            .await
            .unwrap_or_else(|_| {
                Err(DomainStateError {
                    code: "internalError",
                    message: "Could not change Compact first.".to_string(),
                })
            })
        };
        let agent = session_chat_agent_for_session(&target.session);
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            agent.as_deref(),
        );
        return match result {
            Ok(()) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "queued": false })),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    // The stopped-threads card's Automatically continue next time (W541): the Settings >
    // Coordinators switch, saved the way every settings write is, then the card redrawn.
    if kind == crate::coordinators::AUTO_CONTINUE_WORKERS_ANSWER {
        let checked = params.get("checked").and_then(Value::as_bool) == Some(true);
        let mut patch = serde_json::Map::new();
        patch.insert(
            crate::coordinators::CONTINUE_WORKERS_AFTER_RESTART_SETTING.to_string(),
            json!(checked),
        );
        let mut payload = serde_json::Map::new();
        payload.insert("patch".to_string(), Value::Object(patch));
        payload.insert("source".to_string(), json!("chat:autoContinueWorkers"));
        let saved = crate::server::save_settings_patch(state, payload, 10_000).await;
        let agent = session_chat_agent_for_session(&target.session);
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            agent.as_deref(),
        );
        return match saved {
            Ok(_) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "queued": false })),
            ),
            Err(failure) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: failure.message,
                },
            ),
        };
    }
    // The every-account-full card's Sign in opens Settings > Accounts in the app that drew it
    // (gx-chat-core questions/account_wait.rs); an app that predates it sends it here instead.
    if kind == "accountSignIn" {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "invalidParams",
                message: "Sign in to this account in Settings > Accounts.".to_string(),
            },
        );
    }
    // The limit card's Continue (a wait a restart paused), Wait (acknowledge pool limit), Not now
    // and Stop (CDXC:AgentProviders 2026-11-14 in server/src/accounts/recovery.rs, Q4472), and the
    // every-account-full card's Turn on and Use it for this session (CDXC:AgentProviders
    // 2026-11-22 in accounts/limit_wait.rs): the same steps as `agentAccounts`.
    if matches!(
        kind,
        "continueWithModel"
            | "resumeRecovery"
            | "stopRecovery"
            | "acknowledgeLimitWait"
            | "accountTurnOn"
            | "accountUse"
    ) {
        let mut request = params.clone();
        match kind {
            "accountTurnOn" => {
                request.insert("operation".to_string(), json!("setEnabled"));
                request.insert(
                    "id".to_string(),
                    params.get("accountId").cloned().unwrap_or_default(),
                );
                request.insert("enabled".to_string(), json!(true));
                // The coordinator's computer refused it there unless the user clicked it.
                if let Some(caller) = caller.filter(|_| !peer_user_click) {
                    if let Some(error) = crate::server::accounts_http::refuse_non_user_account_op(
                        caller,
                        "setEnabled",
                        &request,
                    ) {
                        return domain_error_response(endpoint_path, request_id, error);
                    }
                }
            }
            "accountUse" => {
                request.insert("operation".to_string(), json!("select"));
            }
            _ => {
                request.insert("operation".to_string(), json!(kind));
            }
        }
        crate::accounts::named_by::mark_call(caller, peer_user_click, &mut request);
        let state = state.clone();
        let result = tokio::task::spawn_blocking(move || {
            crate::accounts::endpoint::dispatch(&state, &request)
        })
        .await;
        return match result {
            Ok(Ok(_)) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "queued": false })),
            ),
            Ok(Err(error)) => domain_error_response(endpoint_path, request_id, error),
            Err(_) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: "Could not continue on the other model.".to_string(),
                },
            ),
        };
    }
    // The usage warning's Use a reset (accounts/usage_warning.rs `answer_use_reset`): a reset is
    // the person's own, so only they spend it from here.
    if kind == "useReset" {
        if !caller.is_some_and(crate::security::Principal::is_users_own_caller) {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "forbidden",
                    message: "Only you can press this, on one of your own devices.".to_string(),
                },
            );
        }
        let (worker_state, request) = (state.clone(), params.clone());
        let answer = tokio::task::spawn_blocking(move || {
            crate::accounts::usage_warning::answer_use_reset(&worker_state, &request)
        })
        .await;
        let account = params
            .get("accountId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect();
        crate::server::accounts_http::record_reset_claim(account, &answer);
        let refused = |message: &str| DomainStateError {
            code: "invalidState",
            message: if message.is_empty() {
                "The reset was not used.".to_string()
            } else {
                message.to_string()
            },
        };
        return match answer {
            Ok(Ok(result)) if result["outcome"] == "success" => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "queued": false })),
            ),
            Ok(Ok(result)) => domain_error_response(
                endpoint_path,
                request_id,
                refused(result["message"].as_str().unwrap_or_default()),
            ),
            Ok(Err(error)) => domain_error_response(endpoint_path, request_id, error),
            Err(_) => domain_error_response(endpoint_path, request_id, refused("")),
        };
    }
    // Starring a page is the chat's own bookkeeping too: nothing reaches the agent
    // (session_chat_open_questions/starred_pages.rs `set_starred`).
    if kind == "pageStar" {
        let Some(page_id) = params
            .get("questionId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 4096)
            .map(str::to_string)
        else {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message: "A page ID is required.".to_string(),
                },
            );
        };
        let starred = params
            .get("starred")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let worker_state = state.clone();
        let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
        let result = tokio::task::spawn_blocking(move || {
            crate::session_chat_open_questions::set_starred(
                &worker_state,
                &project_id,
                &session_id,
                &page_id,
                starred,
            )
        })
        .await;
        return match result {
            Ok(Ok(())) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "starred": starred })),
            ),
            Ok(Err(error)) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: error.to_string(),
                },
            ),
            Err(_) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: "Could not save the page's star.".to_string(),
                },
            ),
        };
    }
    // The Inbox's Mark all read on its Pings is the chat's own bookkeeping too: the pings keep their
    // rows but leave the count, nothing reaches the agent (session_chat_open_questions/
    // `set_pings_read`). `pingsUnread` is its Undo.
    if kind == "pingsRead" || kind == "pingsUnread" {
        let unread = kind == "pingsUnread";
        let keys: Vec<String> = params
            .get("keys")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|key| !key.is_empty() && key.len() <= 4096)
            .take(500)
            .map(str::to_string)
            .collect();
        if keys.is_empty() {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message: "Name the pings to mark read.".to_string(),
                },
            );
        }
        let worker_state = state.clone();
        let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
        let result = tokio::task::spawn_blocking(move || {
            crate::session_chat_open_questions::set_pings_read(
                &worker_state,
                &project_id,
                &session_id,
                &keys,
                unread,
            )
        })
        .await;
        return match result {
            Ok(Ok(())) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "read": !unread })),
            ),
            Ok(Err(error)) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: error.to_string(),
                },
            ),
            Err(_) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: "Could not mark the pings read.".to_string(),
                },
            ),
        };
    }
    // Opening a page that waits only to be seen is the chat's own bookkeeping too: it leaves the
    // count, nothing reaches the agent (session_chat_open_questions/opened_pages.rs `set_opened`).
    if kind == "pageOpened" || kind == "pageUnopened" {
        let unopen = kind == "pageUnopened";
        let Some(page_id) = params
            .get("questionId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 4096)
            .map(str::to_string)
        else {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message: "A page ID is required.".to_string(),
                },
            );
        };
        let worker_state = state.clone();
        let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
        let result = tokio::task::spawn_blocking(move || {
            if unopen {
                crate::session_chat_open_questions::unset_opened(
                    &worker_state,
                    &project_id,
                    &session_id,
                    &page_id,
                )
            } else {
                crate::session_chat_open_questions::set_opened(
                    &worker_state,
                    &project_id,
                    &session_id,
                    &page_id,
                )
            }
        })
        .await;
        return match result {
            Ok(Ok(())) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "opened": !unopen })),
            ),
            Ok(Err(error)) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: error.to_string(),
                },
            ),
            Err(_) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: "Could not save the page's open.".to_string(),
                },
            ),
        };
    }
    // Dismissing a thread's card in its coordinator's chat answers nothing and reaches no agent
    // (coordinators/dismissed_cards.rs).
    if kind == crate::coordinators::DISMISS_CARD_KIND {
        if let Some(refusal) = crate::coordinators::refuse_dismissal(caller, &params) {
            return domain_error_response(endpoint_path, request_id, refusal);
        }
        let key = params
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let dismissed = params
            .get("dismissed")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let coordinator = (target.project_id.clone(), target.session_id.clone());
        let worker_state = state.clone();
        let result = tokio::task::spawn_blocking(move || {
            crate::coordinators::set_dismissed(&worker_state, &coordinator, &key, dismissed)
        })
        .await
        .unwrap_or_else(|error| {
            Err(DomainStateError {
                code: "internalError",
                message: error.to_string(),
            })
        });
        return match result {
            Ok(()) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "dismissed": dismissed })),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    // A snooze of what holds the agent (a permission, a secret, a thread's wait) quiets its dots
    // and answers nothing (session_snoozed_waits.rs). Only the user's: an agent never hides one.
    if kind == crate::session_snoozed_waits::SNOOZE_WAIT_KIND {
        use crate::session_snoozed_waits::Which;
        let refuse = |message: &str| DomainStateError {
            code: "invalidParams",
            message: message.to_string(),
        };
        if params.contains_key("agentCaller")
            || matches!(caller, Some(crate::security::Principal::Session { .. }))
        {
            return domain_error_response(
                endpoint_path,
                request_id,
                refuse("Only the user can snooze what waits for them."),
            );
        }
        let mut session = (target.project_id.clone(), target.session_id.clone());
        let which = match params.get("secret").and_then(Value::as_str) {
            Some(secret) => {
                // A thread's secret is snoozed in its coordinator's chat too.
                match crate::secret_requests::sessions_of(secret) {
                    Some((owner, shown_in))
                        if owner == session || shown_in.as_ref() == Some(&session) =>
                    {
                        session = owner;
                        Which::Secret(secret.to_string())
                    }
                    _ => {
                        return domain_error_response(
                            endpoint_path,
                            request_id,
                            refuse("This secret request no longer exists."),
                        );
                    }
                }
            }
            None if params.get("all").and_then(Value::as_bool) == Some(true) => Which::All,
            None => Which::Card,
        };
        let later = params.get("later").and_then(Value::as_bool).unwrap_or(true);
        let until = if later {
            let length = SnoozeFor::from_params(&params).unwrap_or(SnoozeFor::Hours(1));
            match length.ends_at(chrono::Utc::now().timestamp_millis()) {
                Ok(until) => Some(until),
                Err(message) => {
                    return domain_error_response(endpoint_path, request_id, refuse(message));
                }
            }
        } else {
            None
        };
        let worker_state = state.clone();
        let result = tokio::task::spawn_blocking(move || {
            crate::session_snoozed_waits::set(&worker_state, &session.0, &session.1, &which, until)
        })
        .await
        .unwrap_or_else(|error| Err(error.into()));
        return match result {
            Ok(()) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "later": later })),
            ),
            Err(error) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: error.to_string(),
                },
            ),
        };
    }
    // "For later" and removing a question form or page without answering it are the chat's own
    // bookkeeping: nothing reaches the agent now (session_chat_open_questions/for_later.rs, `set_later` and
    // `set_removed`). A removal that is the user's Dismiss names the question (`dismissed`), which
    // the next message the agent gets anyway tells it of (session_chat_dismissed.rs).
    if kind == "questionForLater" || kind == "questionRemove" || kind == "questionRestore" {
        let Some(question_id) = params
            .get("questionId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 4096)
            .map(str::to_string)
        else {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message: "A question ID is required.".to_string(),
                },
            );
        };
        let remove = kind == "questionRemove";
        let restore = kind == "questionRestore";
        let later = params.get("later").and_then(Value::as_bool).unwrap_or(true);
        // Snooze: For later with an end (session_chat_open_questions/for_later.rs `LATER_UNTIL_KEY`). No
        // length, or hours out of range, is For later with none.
        let snooze_end = match SnoozeFor::from_params(&params).filter(|_| later) {
            None => None,
            Some(length) => match length.ends_at(chrono::Utc::now().timestamp_millis()) {
                Ok(end) => Some(end),
                Err(_) if matches!(length, SnoozeFor::Hours(_)) => None,
                Err(message) => {
                    return domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError {
                            code: "invalidParams",
                            message: message.to_string(),
                        },
                    );
                }
            },
        };
        // The name a Dismiss or Seen records for the agent; on a restore (the Inbox's Undo), the
        // name to forget so an undone removal is never told.
        let dismissed = params
            .get("dismissed")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| (remove || restore) && !name.is_empty())
            .map(str::to_string)
            // The page's own window knows no Q tags: it says only that the user dismissed it.
            .or_else(|| {
                ((remove || restore) && params.get("dismissed") == Some(&Value::Bool(true)))
                    .then(|| crate::visual_pages::dismissal_name(state, &question_id))
                    .flatten()
            });
        // A Dismiss taken back from Recent's Mark as unread: the agent hears the question is open
        // again when it was already told of the Dismiss (session_chat_dismissed.rs `reopen`).
        let reopened = restore
            && params
                .get("reopened")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        // Seen on a coordinator flow page records its answered state and `flow_page_seen`
        // silently via `submit` (visual_pages/answers.rs `mark_flow_page_seen`).
        let dismissed = if remove
            && dismissed.is_some()
            && crate::visual_pages::mark_flow_page_seen(state, &question_id).await
        {
            None
        } else {
            dismissed
        };
        let worker_state = state.clone();
        let (project_id, session_id) = (target.project_id.clone(), target.session_id.clone());
        let result = tokio::task::spawn_blocking(move || {
            if remove {
                crate::session_chat_open_questions::set_removed(
                    &worker_state,
                    &project_id,
                    &session_id,
                    &question_id,
                )?;
                if let Some(name) = dismissed {
                    {
                        let db = crate::storage::open_gxserver_database(&worker_state.paths)?;
                        crate::session_chat_dismissed::record(&db, &project_id, &session_id, &name);
                    }
                    crate::visual_pages::dismiss_elsewhere(
                        &worker_state,
                        &(project_id, session_id),
                        &question_id,
                        &name,
                    )?;
                }
                Ok(())
            } else if restore {
                crate::session_chat_open_questions::unset_removed(
                    &worker_state,
                    &project_id,
                    &session_id,
                    &question_id,
                )?;
                if let Some(name) = dismissed {
                    if reopened {
                        crate::visual_pages::reopen_elsewhere(
                            &worker_state,
                            &(project_id.clone(), session_id.clone()),
                            &question_id,
                            &name,
                        )?;
                    }
                    let db = crate::storage::open_gxserver_database(&worker_state.paths)?;
                    if reopened {
                        crate::session_chat_dismissed::reopen(&db, &project_id, &session_id, &name);
                    } else {
                        crate::session_chat_dismissed::forget(
                            &db,
                            &project_id,
                            &session_id,
                            &[name],
                        );
                    }
                }
                Ok(())
            } else {
                crate::session_chat_open_questions::set_later(
                    &worker_state,
                    &project_id,
                    &session_id,
                    &question_id,
                    later,
                    snooze_end,
                )
            }
        })
        .await;
        return match result {
            Ok(Ok(())) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "later": later, "removed": remove })),
            ),
            Ok(Err(error)) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: error.to_string(),
                },
            ),
            Err(_) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: "Could not save the question's state.".to_string(),
                },
            ),
        };
    }
    let settles_card = may_settle_stored_card(&params, &target.session);
    // A Connectors approval card is answered in gxserver: the agent waits inside a tool call, so
    // nothing is typed (crate::connectors::agent). Only a question answer can be meant for one.
    if let Some(answered) = settles_card
        .then(|| {
            crate::connectors::answer_connector_card_from_chat(state, &target.session, &params)
        })
        .flatten()
    {
        return match answered {
            Ok(result) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    // A Media Gen model-picker or spend-approval card is answered in gxserver (crate::media::cards).
    if let Some(answered) = settles_card
        .then(|| {
            let own_call = caller.is_some_and(|caller| {
                crate::server::own_call_card_gate::is_session_itself(
                    caller,
                    &target.project_id,
                    &target.session_id,
                )
            });
            crate::media::answer_media_card_from_chat(state, &target.session, &params, own_call)
        })
        .flatten()
    {
        return match answered {
            Ok(result) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    // A notice action (Install OpenCode 2, Restart) is answered by gxserver, not by the OpenCode
    // conversation, which may not exist yet (session_chat_agent_restart.rs).
    if session_chat_agent_for_session(&target.session).as_deref() == Some("opencode")
        && !matches!(
            kind,
            "restartAgent" | "asyncQuestion" | "dismissAsyncQuestion"
        )
        && !crate::acp::session_is_acp(&target.session)
        && crate::acp::channel::live(&target.project_id, &target.session_id, "approve").is_none()
    {
        let id = match crate::session_chat_opencode::session_id(&target.session) {
            Ok(id) => id,
            Err(error) => return domain_error_response(endpoint_path, request_id, error),
        };
        let (session, answer_params) = (target.session.clone(), params.clone());
        let result = tokio::task::spawn_blocking(move || {
            answer_opencode_prompt(&id, &session, &answer_params)
        })
        .await;
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return domain_error_response(endpoint_path, request_id, error),
            Err(_) => {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    crate::session_chat_opencode::error("OpenCode answer task failed."),
                );
            }
        }
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            Some("opencode"),
        );
        return routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, json!({"answered":true})),
        );
    }
    if matches!(kind, "asyncQuestion" | "dismissAsyncQuestion") {
        let Some(question_id) = params
            .get("questionId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 4096)
        else {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message: "A question ID is required.".to_string(),
                },
            );
        };
        // CDXC:SessionChat 2026-12-31 WHY:
        // Skip only takes the card away, so it never depends on the agent: an old question of Codex's in a chat another agent has now, or one Codex's terminal can't close, stayed for good (GitHub #3598). Codex goes on without an answer either way.
        let skip = kind == "dismissAsyncQuestion";
        let codex_has_chat =
            session_chat_agent_for_session(&target.session).as_deref() == Some("codex");
        if !codex_has_chat && !skip {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "conflict",
                    message: "Codex asked this earlier and doesn't have this chat any more, so your answer was not sent.".into(),
                },
            );
        }
        let answer_text = if kind == "asyncQuestion" {
            let Some(text) = params
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| {
                    !text.is_empty()
                        && text.len() <= 32_768
                        && !text
                            .chars()
                            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
                })
            else {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "invalidParams",
                        message: "A non-empty question answer is required (up to 32 KB).".into(),
                    },
                );
            };
            Some(text.to_string())
        } else {
            None
        };
        if !codex_has_chat || crate::acp::session_is_acp(&target.session) {
            if let Some(text) = answer_text {
                if let Err(error) = crate::acp::channel::steer(&state.paths, &target, &text).await {
                    return domain_error_response(endpoint_path, request_id, error);
                }
            }
            return match crate::session_chat_async_questions::dismiss(
                state,
                &target.project_id,
                &target.session_id,
                question_id,
            ) {
                Ok(()) => routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, json!({ "queued": false })),
                ),
                Err(error) => domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "internalError",
                        message: error.to_string(),
                    },
                ),
            };
        }
        let session = target.session.clone();
        let id = question_id.to_string();
        let answer = tokio::task::spawn_blocking(move || {
            crate::session_chat_codex_async_answer::resolve(&session, &id, answer_text)
        })
        .await;
        let answer = match answer {
            Ok(Ok(answer)) => answer,
            _ if skip => None,
            result => {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "invalidParams",
                        message: match result {
                            Ok(Err(message)) => message,
                            _ => "Could not read Codex's question.".into(),
                        },
                    },
                );
            }
        };
        // A skipped card is gone at once; closing the question in Codex's own list too is an extra.
        if skip {
            if let Err(error) = crate::session_chat_async_questions::dismiss(
                state,
                &target.project_id,
                &target.session_id,
                question_id,
            ) {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "internalError",
                        message: error.to_string(),
                    },
                );
            }
        }
        if let Some(answer) = answer {
            let driven = execute_session_chat_send(
                &target.project_id,
                &target.session_id,
                &target.zmx_name,
                "asyncQuestion",
                vec![SessionChatSendStep::DriveCodexAsyncQuestion(answer)],
            )
            .await;
            if let Err(error) = driven {
                if skip {
                    eprintln!(
                        "[gxserver] a skipped question stays in Codex's own list: {}",
                        error.message
                    );
                    return routed_json(
                        Some(endpoint_path),
                        StatusCode::OK,
                        rpc_success(request_id, json!({ "queued": false })),
                    );
                }
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "agentBusy",
                        message: error.message,
                    },
                );
            }
        }
        return match crate::session_chat_async_questions::dismiss(
            state,
            &target.project_id,
            &target.session_id,
            question_id,
        ) {
            Ok(()) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "queued": false })),
            ),
            Err(error) => domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message: error.to_string(),
                },
            ),
        };
    }
    if kind == "restartAgent" {
        let action_id = params.get("actionId").and_then(Value::as_str);
        // CDXC:Security 2026-11-30 WHY:
        // These buttons are the person's own: only they press them, at this computer's app, the
        // `ghostex` CLI in their own terminal, or a paired phone (`is_users_own_caller`); an
        // agent, in a Ghostex pane or on another computer, can't.
        // - Close on a Native host's notice (`dismissAgentNote`) takes it off every client of the
        //   chat, so the chat's own agent can't close "Auto-review denied a command" before the
        //   person saw it; anyone else's request is answered as done and changes nothing.
        // - "I've verified, continue" on Antigravity's "Verify your Google account" card sends
        //   "Continue" as the person's own message (session_chat_antigravity_turn_error.rs).
        // - Sign in, Cancel and "Sign in another way" on a chat's sign-in card open or stop the
        //   agent's sign-in, and its finish restarts the chat (session_chat_agent_sign_in.rs).
        //   Sign in on a terminal sign-in card answers the agent's sign-in menu with Enter. Try
        //   again on the card of an agent Ghostex can't sign in itself restarts the chat and sends the
        //   message the sign-in failure ate once more, and that card's Sign in runs the agent's
        //   sign-in command in a new terminal.
        // - Reconnect and Sign in on a saved account's card (session_chat_account_sign_in.rs).
        // - Move anyway and Leave it here on "This chat didn't move" (no_project/after_turn.rs):
        //   the move ends the chat's background job.
        let persons_own = matches!(
            action_id,
            Some(
                crate::session_chat_agent_restart::ACTION_DISMISS_AGENT_NOTE
                    | crate::session_chat_antigravity_turn_error::ACTION_CONTINUE
                    | crate::session_chat_agent_sign_in::ACTION_SIGN_IN
                    | crate::session_chat_agent_sign_in::ACTION_CANCEL
                    | crate::session_chat_agent_sign_in::ACTION_OTHER_WAY
                    | crate::session_chat_agent_sign_in::ACTION_RETRY
                    | crate::session_chat_agent_sign_in::ACTION_OPEN_TERMINAL
                    | crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_SIGN_IN_TERMINAL
                    | crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_RECONNECT
                    | crate::accounts::removed_account::ACTION_USE_OWN_LOGIN
                    | crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_SIGN_IN
                    | crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_REWIND_LAST_MESSAGE
                    | crate::session_chat_notice::SESSION_CHAT_NOTICE_ACTION_COMPACT_FULL_CHAT
                    | crate::no_project::ACTION_MOVE
                    | crate::no_project::ACTION_STAY
            )
        );
        if persons_own && !caller.is_some_and(crate::security::Principal::is_users_own_caller) {
            if action_id == Some(crate::session_chat_agent_restart::ACTION_DISMISS_AGENT_NOTE) {
                return routed_json(
                    Some(endpoint_path),
                    StatusCode::OK,
                    rpc_success(request_id, json!({ "queued": false })),
                );
            }
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "forbidden",
                    message: "Only you can press this, on one of your own devices.".to_string(),
                },
            );
        }
        return match crate::session_chat_agent_restart::restart(state, &params).await {
            Ok(()) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "queued": false })),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    if kind == "recoverCodexConversation" {
        let result = crate::session_chat_codex_lock::recover(state, &params).await;
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            Some("codex"),
        );
        return match result {
            Ok(()) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, json!({ "queued": false })),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    if kind == "terminalKey" {
        let Some(agent) = crate::agents::identity::normalize_agent_id(
            session_chat_agent_for_session(&target.session).as_deref(),
        ) else {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message: "This session has no agent to send keys to.".to_string(),
                },
            );
        };
        let agent =
            crate::session_chat_follower::omp_agent_for_pi_transcript(&target.session, agent);
        // OMP's tool approval card passes no keys (CDXC:SessionChat 2026-11-26 DECISION above
        // `answer_terminal_key` in session_chat_resume_picker.rs).
        if agent == "omp" {
            if let Err(error) = refuse_key_on_omp_tool_approval(state, &target).await {
                return domain_error_response(endpoint_path, request_id, error);
            }
        }
        let result =
            crate::session_chat_resume_picker::answer_terminal_key(&target, &agent, &params).await;
        // The card draws the screen the key changed; republish it now, not on the next probe.
        crate::session_chat_options::SessionChatOptionDetector::new(state)
            .detect(&target.project_id, &target.session_id, Some(&agent), true)
            .await;
        crate::session_chat_options::session_chat_terminal_notice_publisher(
            state,
            &target.project_id,
            &target.session_id,
        )();
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            Some(&agent),
        );
        return match result {
            Ok(result) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    if kind == "terminalDialog" {
        let agent = crate::session_chat_options::session_chat_option_agent(
            session_chat_agent_for_session(&target.session).as_deref(),
        );
        let picker = crate::session_chat_resume_picker::is_picker_answer(&params);
        let (agent_name, result) = match agent {
            Some(crate::session_chat_options::SessionChatOptionAgent::Codex) if picker => (
                "codex",
                crate::session_chat_resume_picker::answer_resume_picker(&target, "codex", &params)
                    .await,
            ),
            Some(crate::session_chat_options::SessionChatOptionAgent::Claude) if picker => (
                "claude",
                crate::session_chat_resume_picker::answer_resume_picker(&target, "claude", &params)
                    .await,
            ),
            Some(crate::session_chat_options::SessionChatOptionAgent::Codex) => (
                "codex",
                crate::session_chat_codex_dialog::answer_codex_dialog(state, &target, &params)
                    .await,
            ),
            Some(crate::session_chat_options::SessionChatOptionAgent::Claude) => (
                "claude",
                crate::session_chat_claude_dialog::answer_claude_dialog(&target, &params).await,
            ),
            _ => {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "invalidParams",
                        message: "This agent does not offer terminal dialogs.".to_string(),
                    },
                );
            }
        };
        crate::session_chat_options::SessionChatOptionDetector::new(state)
            .detect(
                &target.project_id,
                &target.session_id,
                Some(agent_name),
                true,
            )
            .await;
        crate::session_chat_options::session_chat_terminal_notice_publisher(
            state,
            &target.project_id,
            &target.session_id,
        )();
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            Some(agent_name),
        );
        return match result {
            Ok(result) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    if kind == "trustAndRemember" {
        let result =
            crate::session_chat_trust_memory::answer_trust_and_remember(state, &target).await;
        let agent = session_chat_agent_for_session(&target.session);
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            agent.as_deref(),
        );
        return match result {
            Ok(result) => routed_json(
                Some(endpoint_path),
                StatusCode::OK,
                rpc_success(request_id, result),
            ),
            Err(error) => domain_error_response(endpoint_path, request_id, error),
        };
    }
    // Set when the terminal row answered is the No of a tool permission prompt.
    let mut denied_permission_row = false;
    // When the permission prompt the answer was checked against was seen in the terminal.
    let mut permission_notice = None;
    let steps = match kind {
        "approval" => {
            // An ACP-mode session answers pending `session/request_permission` requests directly
            // through `ghostex acp-host` without typing keystrokes into the PTY.
            if crate::acp::session_is_acp(&target.session) {
                let option_id = params
                    .get("optionId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let approval_send = params.get("approvalSend").and_then(Value::as_str);
                let decision = match params
                    .get("decision")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(explicit) => explicit,
                    None => match approval_send {
                        // In Ghostex's approval card contract, an empty `approvalSend` or ESC is
                        // Deny (never Allow).
                        Some("") => "deny",
                        Some(send) if send == crate::session_chat_send::SESSION_CHAT_INTERRUPT => {
                            "escape"
                        }
                        Some(send) => send,
                        None if option_id.is_some() => "allow",
                        None => "deny",
                    },
                };
                if let Err(error) =
                    verify_answer_targets_shown_prompt(state, &target, &params).await
                {
                    return refuse_native_approval(
                        state,
                        &target,
                        endpoint_path,
                        request_id,
                        error,
                    )
                    .await;
                }
                let named = params
                    .get("toolUseId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_string);
                // CDXC:Autopilot 2026-11-30 WHY: the host answers whichever open request the id names, or with no id the first approval it holds, even one behind a question, but every check (the flagged-removal gate, Autopilot's rules, the supervisor's check) judges the request the host waits on first. So an approval answer is taken only for that front request, from every caller: the front's own id goes to the host whether or not the caller named one, an id for another request is refused, and so is any answer while a question or nothing is in front. The request in front can change between the gate's read and this one (two Allows sent a few milliseconds apart), so who may answer it is decided again on this read (`native_answer_refusal` in server/flagged_card_gate.rs). The host is asked, not the row's copy, which the chat can clear (acp/waiting_request.rs).
                let (project_id, session_id) =
                    (target.project_id.clone(), target.session_id.clone());
                let front = tokio::task::spawn_blocking(move || {
                    crate::acp::waiting_request::host_front_request(&project_id, &session_id)
                })
                .await
                .unwrap_or(crate::acp::waiting_request::HostRequest::NoAnswer);
                let declines = matches!(decision, "deny" | "escape");
                let refused = |front| {
                    crate::server::native_answer_refusal(
                        caller,
                        front,
                        declines,
                        &target.project_id,
                        &target.session_id,
                    )
                    .map(|message| DomainStateError {
                        code: "forbidden",
                        message: message.to_string(),
                    })
                };
                let mut answered = None;
                let tool_use_id = match front {
                    crate::acp::waiting_request::HostRequest::Waiting(
                        prompt @ crate::session_chat::SessionChatInteractivePrompt::Approval {
                            ..
                        },
                    ) => {
                        if let Some(error) = refused(Some(&prompt)) {
                            return domain_error_response(endpoint_path, request_id, error);
                        }
                        let front_id = prompt.tool_use_id().map(str::to_string);
                        answered = Some(prompt);
                        match (front_id, named) {
                            (Some(front), Some(named)) if front != named => {
                                return refuse_native_approval(
                                    state,
                                    &target,
                                    endpoint_path,
                                    request_id,
                                    prompt_changed(),
                                )
                                .await;
                            }
                            (Some(front), _) => Some(front),
                            (None, named) => named,
                        }
                    }
                    crate::acp::waiting_request::HostRequest::Waiting(_) => {
                        return refuse_native_approval(
                            state,
                            &target,
                            endpoint_path,
                            request_id,
                            prompt_changed(),
                        )
                        .await;
                    }
                    crate::acp::waiting_request::HostRequest::Nothing => {
                        let over = over_approvals::approval_over(
                            &target.project_id,
                            &target.session_id,
                            &params,
                        );
                        return refuse_native_approval(
                            state,
                            &target,
                            endpoint_path,
                            request_id,
                            over,
                        )
                        .await;
                    }
                    crate::acp::waiting_request::HostRequest::NoAnswer => {
                        if let Some(error) = refused(None) {
                            return domain_error_response(endpoint_path, request_id, error);
                        }
                        named
                    }
                };
                return match crate::acp::channel::answer_permission(
                    &target.project_id,
                    &target.session_id,
                    decision,
                    option_id,
                    tool_use_id.as_deref(),
                    params.get("declinedBy").and_then(Value::as_str),
                )
                .await
                {
                    Ok(_) => {
                        if let Some(prompt) = &answered {
                            over_approvals::note_answered_approval(
                                &target.project_id,
                                &target.session_id,
                                Some(prompt),
                                None,
                                !declines,
                            );
                        }
                        crate::acp::card_check::check_after_answer(
                            state,
                            &target.project_id,
                            &target.session_id,
                        );
                        let agent =
                            crate::session_chat_follower::session_chat_display_agent_for_session(
                                &target.session,
                            );
                        schedule_session_chat_option_redetect(
                            state,
                            &target.project_id,
                            &target.session_id,
                            agent.as_deref(),
                        );
                        routed_json(
                            Some(endpoint_path),
                            StatusCode::OK,
                            rpc_success(request_id, json!({ "queued": false })),
                        )
                    }
                    Err(error) => domain_error_response(endpoint_path, request_id, error),
                };
            }
            // Allow → the option's raw send byte ("1"); Deny/empty → ESC.
            // Raw, no bracketed paste, no delayed Enter (upstream chat spec §8.3).
            let approval_send = params
                .get("approvalSend")
                .and_then(Value::as_str)
                .unwrap_or_default();
            // A Hermes approval card's button names the gateway prompt and choice; the gateway
            // answers it, checking the prompt itself (CDXC:HermesGateway 2026-11-05 in
            // hermes_gateway.rs).
            if let Some((prompt_id, choice)) = approval_send
                .strip_prefix(crate::hermes_gateway::APPROVAL_SEND_PREFIX)
                .and_then(|rest| rest.rsplit_once(':'))
            {
                let (session, prompt_id, choice) = (
                    target.session.clone(),
                    prompt_id.to_string(),
                    choice.to_string(),
                );
                let answered = tokio::task::spawn_blocking(move || {
                    crate::hermes_gateway::answer_approval(&session, &prompt_id, &choice)
                })
                .await;
                crate::hermes_gateway::invalidate(&target.session);
                return match answered {
                    Ok(Ok(())) => {
                        schedule_session_chat_option_redetect(
                            state,
                            &target.project_id,
                            &target.session_id,
                            Some("hermes-agent"),
                        );
                        routed_json(
                            Some(endpoint_path),
                            StatusCode::OK,
                            rpc_success(request_id, json!({ "queued": false })),
                        )
                    }
                    Ok(Err(reason)) => domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError {
                            code: crate::session_chat_send::ANSWER_IN_TERMINAL,
                            message: format!("{reason}. Answer it in the terminal."),
                        },
                    ),
                    Err(error) => domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError {
                            code: "internalError",
                            message: error.to_string(),
                        },
                    ),
                };
            }
            // Checks the shown prompt (`noticeDetectedAt`, or `promptTool`/`promptSummary`/
            // `toolUseId`) on both Allow and Deny when the caller names it; unbound Denys from
            // older clients or the CLI still pass. Keeps the verified notice so OMP's Approve
            // row is typed only into that notice's dialog (below).
            let verified = match verify_answer_targets_shown_prompt(state, &target, &params).await {
                Ok(verified) => verified,
                Err(error) => return domain_error_response(endpoint_path, request_id, error),
            };
            permission_notice = permission_prompt_in(verified.clone());
            let omp = session_chat_agent_for_session(&target.session)
                .map(|agent| {
                    crate::session_chat_follower::omp_agent_for_pi_transcript(
                        &target.session,
                        agent,
                    )
                })
                .as_deref()
                == Some("omp");
            // The hook's card names no prompt, and the key goes to the one that is up: one that
            // certainly asks something else (another request made at the same time) gets nothing.
            if permission_notice.is_none() && !omp && params.contains_key("promptTool") {
                permission_notice = question_now(state, &target).await;
                let card = crate::agents::session_chat_prompt_setting(&target.session)
                    .as_deref()
                    .and_then(crate::session_chat::parse_stored_session_chat_prompt);
                let shown = permission_notice.as_ref().and_then(readable_request);
                if (shown.zip(card)).is_some_and(|(shown, card)| asks_another(&shown, &card)) {
                    return domain_error_response(endpoint_path, request_id, prompt_changed());
                }
            }
            // CDXC:SessionChat 2026-11-29 WHY: An Allow that names no card (an older client, the CLI) was typed as `1` whatever the screen showed, so on an Antigravity panel whose card is answered only in the terminal it ran "Yes, run command" (the security review of #862). A terminal Antigravity session stores no hook card (agy fires no hook that names its request), so only a row pick, which reads the screen as it is written, ever answers its panel: every such Allow is refused, also when the screen cannot be read or changes before the queued key is written (the security review of #866). For other agents an Allow is refused while the card shown is answered only in the terminal. Deny stays an Escape. A Native session answered above.
            if !approval_send.is_empty() && !omp {
                let antigravity =
                    crate::session_chat_options::session_chat_option_agent(
                        session_chat_agent_for_session(&target.session).as_deref(),
                    ) == Some(crate::session_chat_options::SessionChatOptionAgent::Antigravity);
                let shown_terminal_only =
                    crate::session_chat_options::cached_session_chat_terminal_notice(
                        state,
                        &target.project_id,
                        &target.session_id,
                    )
                    .is_some_and(|notice| notice.is_answered_in_terminal());
                if antigravity || shown_terminal_only {
                    return domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError {
                            code: crate::session_chat_send::ANSWER_IN_TERMINAL,
                            message: if antigravity {
                                "Pick a row on Antigravity's card, or answer it in the terminal."
                            } else {
                                "This approval can only be answered in the terminal."
                            }
                            .to_string(),
                        },
                    );
                }
            }
            // The hook's approval card (no `noticeDetectedAt`) is applied to OMP's dialog only when
            // that dialog shows the card's request (`verify_omp_hook_answer_targets_dialog`), its
            // Deny included: OMP's Deny is an Escape into whatever dialog is up.
            let omp_card = if omp && !params.contains_key("noticeDetectedAt") {
                let screen =
                    crate::session_chat_send::capture_session_terminal_text(&target.zmx_name).await;
                match verify_omp_hook_answer_targets_dialog(
                    &target.session,
                    &params,
                    screen.as_deref(),
                ) {
                    Ok(card) => Some(card),
                    Err(error) => return domain_error_response(endpoint_path, request_id, error),
                }
            } else {
                None
            };
            if let Some((tool, summary)) = omp_card {
                // The dialog is checked again, and the keys read, at the front of the send queue
                // from the screen they go to (`GuardOmpApprovalRequest` in steps.rs).
                vec![
                    crate::session_chat_send::SessionChatSendStep::GuardOmpApprovalRequest {
                        tool,
                        summary,
                        allow: !approval_send.is_empty(),
                    },
                ]
            } else if approval_send.is_empty() {
                let escape = crate::session_chat_send::SESSION_CHAT_INTERRUPT;
                (!omp)
                    .then(|| approval_key_steps(&target, escape, verified.as_ref()))
                    .flatten()
                    .unwrap_or_else(|| {
                        vec![crate::session_chat_send::SessionChatSendStep::Write(
                            escape.to_string(),
                        )]
                    })
            } else if omp {
                // OMP reads a typed "1" as the start of a "deny and send" message, so a notice's
                // Allow is the Approve row of the dialog it shows now (`detect_omp_permission_picker`).
                // That row goes through the same guard as a row pick (`GuardOmpApprovalRow`), bound
                // to the notice the answer was verified against: a dialog that replaced it between
                // the check and the keys gets nothing.
                let screen =
                    crate::session_chat_send::capture_session_terminal_text(&target.zmx_name).await;
                let Some(approve) = screen
                    .as_deref()
                    .and_then(crate::session_chat_omp_blocking::detect_omp_permission_picker)
                    .and_then(|picker| {
                        picker.rows.iter().position(|row| {
                            matches!(row.label.as_str(), "Approve" | "Approve Once")
                        })
                    })
                else {
                    return domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError {
                            code: "invalidState",
                            message: "OMP's approval is no longer on screen.".to_string(),
                        },
                    );
                };
                match omp_row_pick_on_verified_notice(screen.as_deref(), approve, verified.as_ref())
                {
                    Ok(pick) => {
                        vec![
                            crate::session_chat_send::SessionChatSendStep::GuardOmpApprovalRow(
                                pick,
                            ),
                        ]
                    }
                    Err(error) => return domain_error_response(endpoint_path, request_id, error),
                }
            } else {
                approval_key_steps(&target, approval_send, verified.as_ref()).unwrap_or_else(|| {
                    vec![crate::session_chat_send::SessionChatSendStep::Write(
                        approval_send.to_string(),
                    )]
                })
            }
        }
        "question" => {
            if crate::acp::session_is_acp(&target.session) {
                let raw_selections: Vec<Value> = params
                    .get("selections")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let native = match native_question_answer(&target, &params).await {
                    Ok(native) => native,
                    Err(error) => return domain_error_response(endpoint_path, request_id, error),
                };
                let tool_use_id = native.tool_use_id.as_deref();
                if let Some(error) = crate::model_switch_question::refuse_unless_user(
                    caller,
                    &params,
                    &target.session,
                    tool_use_id,
                    peer_user_click,
                ) {
                    return domain_error_response(endpoint_path, request_id, error);
                }
                let blocking_res = match tool_use_id
                    .filter(|id| crate::model_switch_question::is_model_switch_id(Some(id)))
                {
                    Some(card) => {
                        crate::model_switch_question::take_back::answer(
                            state,
                            &target,
                            &raw_selections,
                            card,
                        )
                        .await
                    }
                    None => {
                        crate::acp::channel::answer_question(
                            &target.project_id,
                            &target.session_id,
                            &raw_selections,
                            tool_use_id,
                        )
                        .await
                    }
                };
                let final_res = match blocking_res {
                    Ok(ok) => Ok(ok),
                    Err(err) if err.code == "noPendingQuestion" && !native.may_be_message => {
                        Err(prompt_changed())
                    }
                    Err(err) if err.code == "noPendingQuestion" => {
                        // Turn-ending question tools (e.g. Antigravity's `ask_question` over ACP)
                        // finish the turn and expect the user's selection as the next prompt.
                        let stored_prompt = match bound_card(&params, &target.session, None) {
                            Ok(card) => card,
                            Err(error) => {
                                return domain_error_response(endpoint_path, request_id, error)
                            }
                        };
                        if let Some(crate::session_chat::SessionChatInteractivePrompt::Question {
                            questions,
                            tool_use_id: stored_tool_use_id,
                        }) = stored_prompt
                        {
                            let answered_tool_use_id =
                                tool_use_id.map(str::trim).filter(|id| !id.is_empty());
                            if answered_tool_use_id.is_some()
                                && stored_tool_use_id.as_deref() != answered_tool_use_id
                            {
                                Err(DomainStateError::bad_request(
                                    "That question changed before your answer arrived. Look at the chat again.",
                                ))
                            } else {
                                let typed_selections: Vec<
                                    crate::session_chat::SessionChatQuestionSelection,
                                > = serde_json::from_value(Value::Array(raw_selections))
                                    .unwrap_or_default();
                                if crate::session_chat_send::has_ask_answer(&typed_selections) {
                                    let answer_text =
                                        crate::session_chat_question_liveness::format_ask_answer_message(
                                            &questions,
                                            &typed_selections,
                                        );
                                    crate::acp::channel::send(
                                        &state.paths,
                                        &target,
                                        &answer_text,
                                        &[],
                                        false,
                                    )
                                    .await
                                } else {
                                    Ok(json!({ "dismissed": true }))
                                }
                            }
                        } else {
                            Err(err)
                        }
                    }
                    Err(err) => Err(err),
                };
                return match final_res {
                    Ok(_) => {
                        let agent =
                            crate::session_chat_follower::session_chat_display_agent_for_session(
                                &target.session,
                            );
                        schedule_session_chat_option_redetect(
                            state,
                            &target.project_id,
                            &target.session_id,
                            agent.as_deref(),
                        );
                        routed_json(
                            Some(endpoint_path),
                            StatusCode::OK,
                            rpc_success(request_id, json!({ "queued": false })),
                        )
                    }
                    Err(error) => domain_error_response(endpoint_path, request_id, error),
                };
            }
            let agent = session_chat_agent_for_session(&target.session);
            let screen_prompt =
                if crate::session_chat_options::session_chat_questions_only_on_screen(
                    agent.as_deref(),
                ) {
                    crate::session_chat_options::SessionChatOptionDetector::new(state)
                        .detect(
                            &target.project_id,
                            &target.session_id,
                            agent.as_deref(),
                            true,
                        )
                        .await
                        .prompt
                } else {
                    None
                };
            let stored_prompt = match bound_card(&params, &target.session, screen_prompt) {
                Ok(card) => card,
                Err(error) => return domain_error_response(endpoint_path, request_id, error),
            };
            let Some(crate::session_chat::SessionChatInteractivePrompt::Question {
                questions,
                tool_use_id: stored_tool_use_id,
            }) = stored_prompt
            else {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "invalidParams",
                        message: "The session has no pending question prompt.".to_string(),
                    },
                );
            };
            if let Some(answered_tool_use_id) = params
                .get("toolUseId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                if stored_tool_use_id.as_deref() != Some(answered_tool_use_id) {
                    return domain_error_response(
                        endpoint_path,
                        request_id,
                        DomainStateError::bad_request(
                            "That question changed before your answer arrived. Look at the chat again.",
                        ),
                    );
                }
            }
            let selections: Vec<crate::session_chat::SessionChatQuestionSelection> =
                match params.get("selections").cloned() {
                    None => Vec::new(),
                    Some(value) => match serde_json::from_value(value) {
                        Ok(selections) => selections,
                        Err(error) => {
                            return domain_error_response(
                                endpoint_path,
                                request_id,
                                DomainStateError {
                                    code: "invalidParams",
                                    message: format!(
                                        "answerSessionChatPrompt selections are malformed: {error}"
                                    ),
                                },
                            );
                        }
                    },
                };
            // One agent can host different asking tools with different
            // terminal UIs (omp ships its own `ask` dialog next to the pi
            // cursor bridge), so the key plan follows the tool that asked.
            let question_tool = questions
                .first()
                .and_then(|question| question.tool_name.as_deref())
                .map(crate::session_chat::normalize_session_chat_tool_name);
            // Pi and OMP answer through the dialogs their extension sees (pi_chat_actions.rs).
            let channel_answered = if agent.as_deref() == Some("pi") {
                match crate::pi_chat_actions::answer_questions(&target, &questions, &selections)
                    .await
                {
                    Some(Ok(())) => true,
                    Some(Err(error)) => {
                        return domain_error_response(endpoint_path, request_id, error);
                    }
                    None => false,
                }
            } else {
                false
            };
            match agent.as_deref() {
                Some("pi") if channel_answered => Vec::new(),
                Some("claude" | "openclaude") => {
                    // See CDXC:AgentScreenDetection in session_chat_question_liveness.rs.
                    use crate::session_chat_claude_question_answer::ClaudeQuestionScreen;
                    let screen =
                        crate::session_chat_claude_question_answer::read_claude_question_screen(
                            &target.zmx_name,
                            &questions,
                        )
                        .await;
                    if screen == ClaudeQuestionScreen::Unreadable {
                        return domain_error_response(
                            endpoint_path,
                            request_id,
                            DomainStateError {
                                code: "invalidState",
                                message: "Your answer was not sent. The agent's terminal could not be read."
                                    .to_string(),
                            },
                        );
                    }
                    let preview_question_without_option = (screen != ClaudeQuestionScreen::Gone)
                        .then(|| claude_preview_question_without_option(&questions, &selections))
                        .flatten();
                    if let Some(question) = preview_question_without_option {
                        return domain_error_response(
                            endpoint_path,
                            request_id,
                            DomainStateError {
                                code: "invalidParams",
                                message: format!(
                                    "Pick an option for \"{}\": Claude only takes typed text as a note on the option you pick for this question.",
                                    question.header.as_deref().unwrap_or(&question.question)
                                ),
                            },
                        );
                    }
                    let answer_message = || {
                        crate::session_chat_send::build_session_chat_message_steps(
                            agent.as_deref(),
                            &crate::session_chat_question_liveness::format_ask_answer_message(
                                &questions,
                                &selections,
                            ),
                            &[],
                            false,
                        )
                    };
                    let has_answer = crate::session_chat_send::has_ask_answer(&selections);
                    match screen {
                        ClaudeQuestionScreen::Placed(position) => {
                            // See CDXC:SessionChat in session_chat_question_liveness.rs.
                            let mut groups =
                                crate::session_chat_question_liveness::claude_question_selector_reset_keys(
                                    position,
                                );
                            groups.extend(crate::session_chat_send::build_claude_ask_answer_keys(
                                &questions,
                                &selections,
                            ));
                            crate::session_chat_send::build_ask_answer_steps(&groups)
                        }
                        ClaudeQuestionScreen::Gone if is_bound(&params) => {
                            return domain_error_response(
                                endpoint_path,
                                request_id,
                                prompt_changed(),
                            );
                        }
                        ClaudeQuestionScreen::Gone if !has_answer => Vec::new(),
                        ClaudeQuestionScreen::Gone => answer_message(),
                        // See CDXC:SessionChat on `claude_question_dialog_at_bottom`.
                        ClaudeQuestionScreen::Unplaced { cancellable: true } if has_answer => {
                            let mut steps = vec![
                                crate::session_chat_send::SessionChatSendStep::CancelClaudeQuestion(
                                    questions.clone(),
                                ),
                            ];
                            steps.extend(answer_message());
                            steps
                        }
                        ClaudeQuestionScreen::Unplaced { .. }
                        | ClaudeQuestionScreen::Unreadable => {
                            return domain_error_response(
                                endpoint_path,
                                request_id,
                                DomainStateError {
                                    code: crate::session_chat_send::ANSWER_IN_TERMINAL,
                                    message: "Claude's question is on screen, but Ghostex could not read where its highlight sits, so the answer was not sent. Open the terminal to answer it there."
                                        .to_string(),
                                },
                            );
                        }
                    }
                }
                Some("codex") => crate::session_chat_send::build_ask_answer_steps(
                    &crate::session_chat_send::build_codex_ask_answer_keys(&questions, &selections),
                ),
                Some("antigravity") => {
                    if let Err(error) = crate::session_chat_send::answer_antigravity_question(
                        &target,
                        &questions,
                        &selections,
                    )
                    .await
                    {
                        crate::session_chat_send::refresh_card_after_refusal(state, &target);
                        return domain_error_response(endpoint_path, request_id, error);
                    }
                    Vec::new()
                }
                Some("copilot") => {
                    let keys =
                        crate::session_chat_send::capture_session_terminal_text(&target.zmx_name)
                            .await
                            .and_then(|screen_text| {
                                crate::session_chat_copilot_question::detect_copilot_question_form(
                                    &screen_text,
                                )
                            })
                            .and_then(|form| {
                                crate::session_chat_copilot_question::build_copilot_ask_answer_keys(
                                    &form,
                                    &questions,
                                    &selections,
                                )
                            });
                    let Some(keys) = keys else {
                        return domain_error_response(
                            endpoint_path,
                            request_id,
                            DomainStateError {
                                code: crate::session_chat_send::ANSWER_IN_TERMINAL,
                                message: "Copilot's question is not on screen the way the card shows it, so the answer was not sent. Answer it in the terminal."
                                    .to_string(),
                            },
                        );
                    };
                    crate::session_chat_send::build_ask_answer_steps(&keys)
                }
                Some("freebuff") => {
                    let form = crate::session_chat_send::capture_session_terminal_text(
                        &target.zmx_name,
                    )
                    .await
                    .and_then(|screen_text| {
                        crate::session_chat_freebuff_question::detect_freebuff_question_form(
                            &screen_text,
                        )
                    })
                    .filter(|form| {
                        questions
                            .iter()
                            .any(|question| question.question == form.question.question)
                    });
                    let Some(form) = form else {
                        return domain_error_response(
                            endpoint_path,
                            request_id,
                            DomainStateError {
                                code: crate::session_chat_send::ANSWER_IN_TERMINAL,
                                message: "Freebuff's question is not on screen, so the answer was not sent. Answer it in the terminal."
                                    .to_string(),
                            },
                        );
                    };
                    crate::session_chat_send::build_ask_answer_steps(
                        &crate::session_chat_freebuff_question::build_freebuff_ask_answer_keys(
                            &form,
                            &questions,
                            &selections,
                        ),
                    )
                }
                Some("empryo") if !crate::session_chat_send::has_ask_answer(&selections) => {
                    Vec::new()
                }
                Some("empryo") => {
                    let keys =
                        crate::session_chat_send::capture_session_terminal_text(&target.zmx_name)
                            .await
                            .and_then(|screen_text| {
                                crate::session_chat_empryo_question::build_empryo_ask_answer_keys(
                                    &screen_text,
                                    &questions,
                                    &selections,
                                )
                            });
                    let Some(keys) = keys else {
                        return domain_error_response(
                            endpoint_path,
                            request_id,
                            DomainStateError {
                                code: crate::session_chat_send::ANSWER_IN_TERMINAL,
                                message: "Empryo's question is not on screen, so the answer was not sent. Answer it in the terminal."
                                    .to_string(),
                            },
                        );
                    };
                    crate::session_chat_send::build_ask_answer_steps(&keys)
                }
                Some("cursor") => crate::session_chat_send::build_ask_answer_steps(
                    &crate::session_chat_send::build_cursor_ask_answer_keys(
                        &questions,
                        &selections,
                    ),
                ),
                // omp's built-in `ask` renders its rich dialog; every other
                // question on a pi-family session is the pi-tui select the
                // cursor bridge owns while a cursor_ask_question is pending.
                Some("pi") if question_tool.as_deref() == Some("ask") => {
                    crate::session_chat_send::build_ask_answer_steps(
                        &crate::session_chat_send::build_omp_ask_answer_keys(
                            &questions,
                            &selections,
                        ),
                    )
                }
                Some("pi") => crate::session_chat_send::build_ask_answer_steps(
                    &crate::session_chat_send::build_pi_ask_answer_keys(&questions, &selections),
                ),
                Some("grok") => {
                    let on_screen =
                        crate::session_chat_send::capture_session_terminal_text(&target.zmx_name)
                            .await
                            .is_some_and(|screen_text| {
                                crate::session_chat_grok_question::grok_question_card_on_screen(
                                    &questions,
                                    &screen_text,
                                )
                            });
                    if !on_screen {
                        return domain_error_response(
                            endpoint_path,
                            request_id,
                            DomainStateError {
                                code: crate::session_chat_send::ANSWER_IN_TERMINAL,
                                message: "Grok Build's question is not on screen, so the answer was not sent. Answer it in the terminal."
                                    .to_string(),
                            },
                        );
                    }
                    crate::session_chat_send::build_ask_answer_steps(
                        &crate::session_chat_grok_question::build_grok_ask_answer_keys(
                            &questions,
                            &selections,
                        ),
                    )
                }
                // ZCode's question list replaces its input box while it waits, so the answer is
                // driven through the list (session_chat_zcode_question.rs).
                Some("zcode") => {
                    let on_screen =
                        crate::session_chat_send::capture_session_terminal_text(&target.zmx_name)
                            .await
                            .is_some_and(|screen_text| {
                                crate::session_chat_zcode_question::zcode_question_on_screen(
                                    &questions,
                                    &screen_text,
                                )
                            });
                    if !on_screen {
                        return domain_error_response(
                            endpoint_path,
                            request_id,
                            DomainStateError {
                                code: crate::session_chat_send::ANSWER_IN_TERMINAL,
                                message: "ZCode's question is not on screen at its first question, so the answer was not sent. Answer it in the terminal."
                                    .to_string(),
                            },
                        );
                    }
                    crate::session_chat_send::build_ask_answer_steps(
                        &crate::session_chat_zcode_question::build_zcode_ask_answer_keys(
                            &questions,
                            &selections,
                        ),
                    )
                }
                // Hermes' clarify panel owns the composer while it is open (the
                // Enter binding routes buffer text to the clarify queue), so
                // the composer fallback would corrupt it; drive the panel's
                // digit/freetext keys instead.
                // Hermes 0.22 takes a one-question answer through its gateway, which closes the
                // panel in every terminal viewer (CDXC:HermesGateway 2026-11-05 in hermes_gateway.rs).
                Some("hermes") => {
                    let answer = crate::session_chat_send::hermes_clarify_answer_text(
                        &questions,
                        &selections,
                    );
                    let session = target.session.clone();
                    let answered = match answer {
                        Some(answer) => tokio::task::spawn_blocking(move || {
                            crate::hermes_gateway::answer_clarify(&session, &answer)
                        })
                        .await
                        .ok(),
                        None => None,
                    };
                    match answered {
                        Some(Ok(())) => {
                            crate::hermes_gateway::invalidate(&target.session);
                            Vec::new()
                        }
                        Some(Err(crate::hermes_gateway::GatewayError::Refused(reason))) => {
                            return domain_error_response(
                                endpoint_path,
                                request_id,
                                DomainStateError {
                                    code: "invalidState",
                                    message: format!("Hermes did not take the answer: {reason}"),
                                },
                            );
                        }
                        other => {
                            if let Some(Err(reason)) = other {
                                crate::hermes_gateway::log_screen_fallback(
                                    &target.project_id,
                                    &target.session_id,
                                    "answerQuestion",
                                    &reason.to_string(),
                                );
                            }
                            crate::session_chat_send::build_ask_answer_steps(
                                &crate::session_chat_send::build_hermes_ask_answer_keys(
                                    &questions,
                                    &selections,
                                ),
                            )
                        }
                    }
                }
                _ => {
                    /*
                    Non-stepping agents: the formatted answer text goes
                    through the normal send path (upstream chat spec §8.6).

                    That path's clear burst is kept deliberately. These agents
                    render no selector that owns the input line — the answer is
                    an ordinary message typed into the composer and submitted —
                    so a draft already sitting there would be prepended to the
                    answer and submitted as part of it. The tool is waiting for
                    the answer text and nothing else, so writing verbatim would
                    corrupt the answer AND send the draft; clearing first is the
                    only write that is correct. It also keeps the paste
                    verification, so an answer the composer never took is never
                    followed by an Enter.
                    */
                    if !crate::session_chat_send::has_ask_answer(&selections) {
                        Vec::new()
                    } else {
                        crate::session_chat_send::build_session_chat_message_steps(
                            agent.as_deref(),
                            &crate::session_chat_send::format_ask_answer(&questions, &selections),
                            &[],
                            false,
                        )
                    }
                }
            }
        }
        /*
        CDXC:SessionChat 2026-08-21:
        A row of an on-screen picker (Claude Code's resume-usage chooser), which
        the chat surface renders from the `choices` its terminal notice carries.

        The keystroke is derived from a capture taken RIGHT NOW rather than from
        the detection that painted the card: the notice can be seconds old, and
        the picker may have been answered in the terminal — or repainted with
        different rows — in between. A picker that is no longer on screen is an
        error, never a blind keystroke into whatever replaced it.
        */
        "terminalChoice" => {
            let Some(choice_index) = params
                .get("choiceIndex")
                .and_then(Value::as_u64)
                .map(|index| index as usize)
            else {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "invalidParams",
                        message:
                            "answerSessionChatPrompt kind \"terminalChoice\" requires choiceIndex."
                                .to_string(),
                    },
                );
            };
            let verified = match verify_answer_targets_shown_prompt(state, &target, &params).await {
                Ok(verified) => verified,
                Err(error) => return domain_error_response(endpoint_path, request_id, error),
            };
            permission_notice = permission_prompt_in(verified.clone());
            let agent = session_chat_agent_for_session(&target.session).map(|agent| {
                crate::session_chat_follower::omp_agent_for_pi_transcript(&target.session, agent)
            });
            let screen =
                crate::session_chat_send::capture_session_terminal_text(&target.zmx_name).await;
            if let Some(error) = crate::model_switch_question::refuse_menu_unless_user(
                caller,
                &params,
                screen.as_deref(),
                peer_user_click,
            ) {
                return domain_error_response(endpoint_path, request_id, error);
            }
            let skips_outright = screen.as_deref().is_some_and(|text| {
                crate::session_chat_options::session_chat_option_agent(agent.as_deref())
                    == Some(crate::session_chat_options::SessionChatOptionAgent::Cursor)
                    && crate::session_chat_cursor_decision::cursor_decision_skips_outright(
                        text,
                        choice_index,
                    )
            });
            let answer_key = screen
                    .as_deref()
                    .and_then(|text| {
                        let option_agent = crate::session_chat_options::session_chat_option_agent(
                            agent.as_deref(),
                        );
                        if agent.as_deref() == Some("empryo") {
                            crate::session_chat_empryo_question::empryo_approval_answer_key(
                                text,
                                choice_index,
                            )
                        } else if option_agent
                            == Some(crate::session_chat_options::SessionChatOptionAgent::Pi)
                        {
                            crate::session_chat_pi_blocking::pi_trust_answer_key(text, choice_index)
                        } else if option_agent
                            == Some(crate::session_chat_options::SessionChatOptionAgent::Antigravity)
                            && crate::session_chat_antigravity_permission::detect_antigravity_permission_picker(text)
                                .is_some()
                        {
                            crate::session_chat_antigravity_permission::detect_antigravity_permission_picker(text)
                                .and_then(|picker| picker.answer_key(choice_index))
                        } else if option_agent
                            == Some(crate::session_chat_options::SessionChatOptionAgent::Copilot)
                            && crate::session_chat_copilot_permission::detect_copilot_permission_picker(text)
                                .is_some()
                        {
                            crate::session_chat_copilot_permission::detect_copilot_permission_picker(text)
                                .and_then(|picker| picker.answer_key(choice_index))
                        } else if option_agent
                            == Some(crate::session_chat_options::SessionChatOptionAgent::Omp)
                        {
                            crate::session_chat_omp_blocking::detect_omp_permission_picker(text)
                                .and_then(|picker| picker.answer_key(choice_index))
                        } else if option_agent
                            == Some(crate::session_chat_options::SessionChatOptionAgent::Grok)
                            && crate::session_chat_grok_permission::detect_grok_permission_picker(text)
                                .is_some()
                        {
                            crate::session_chat_grok_permission::detect_grok_permission_picker(text)
                                .and_then(|picker| picker.answer_key(choice_index))
                        } else if option_agent
                            == Some(crate::session_chat_options::SessionChatOptionAgent::Cursor)
                            && crate::session_chat_cursor_decision::detect_cursor_decision(text)
                                .is_some()
                        {
                            crate::session_chat_cursor_decision::cursor_decision_answer_key(
                                text,
                                choice_index,
                            )
                        } else {
                            crate::session_chat_workspace_trust::workspace_trust_answer_key(
                        agent.as_deref(),
                        text,
                        choice_index,
                    )
                    .or_else(|| {
                        crate::session_chat_resume_prompt::detect_session_chat_terminal_picker(text)
                            .and_then(|picker| picker.answer_key(choice_index))
                    })
                        }
                    });
            // OMP's own rows go through the same guard as its hook card, bound to the exact
            // request of the notice the answer was verified against; a pick bound to none is
            // answered in the terminal (`omp_row_pick_on_verified_notice`).
            let omp_row =
                (crate::session_chat_options::session_chat_option_agent(agent.as_deref())
                    == Some(crate::session_chat_options::SessionChatOptionAgent::Omp))
                .then(|| {
                    omp_row_pick_on_verified_notice(
                        screen.as_deref(),
                        choice_index,
                        verified.as_ref(),
                    )
                })
                .transpose();
            let omp_row = match omp_row {
                Ok(pick) => pick,
                Err(error) => return domain_error_response(endpoint_path, request_id, error),
            };
            // A row of Antigravity's permission panel goes through a guard of its own, bound to
            // the panel the pick was made on (antigravity_row_answer.rs).
            let antigravity_row =
                (crate::session_chat_options::session_chat_option_agent(agent.as_deref())
                    == Some(crate::session_chat_options::SessionChatOptionAgent::Antigravity))
                .then(|| {
                    crate::session_chat_send::antigravity_row_pick_on_screen(
                        screen.as_deref(),
                        choice_index,
                        verified.as_ref(),
                    )
                })
                .flatten()
                .transpose();
            let antigravity_row = match antigravity_row {
                Ok(pick) => pick,
                Err(error) => {
                    crate::session_chat_send::refresh_card_after_refusal(state, &target);
                    return domain_error_response(endpoint_path, request_id, error);
                }
            };
            let Some(answer_key) = answer_key else {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "invalidState",
                        message: "The picker on screen no longer offers that option.".to_string(),
                    },
                );
            };
            denied_permission_row = screen.as_deref().is_some_and(|text| {
                crate::session_chat_resume_prompt::permission_prompt_row_denies(text, choice_index)
            });
            if skips_outright {
                vec![
                    crate::session_chat_send::SessionChatSendStep::Write("\u{1b}".to_string()),
                    crate::session_chat_send::SessionChatSendStep::SkipCursorInsteadBox,
                ]
            } else if let Some(pick) = omp_row {
                vec![crate::session_chat_send::SessionChatSendStep::GuardOmpApprovalRow(pick)]
            } else if let Some(pick) = antigravity_row {
                if let Err(error) =
                    crate::session_chat_send::answer_antigravity_row(&target, pick).await
                {
                    crate::session_chat_send::refresh_card_after_refusal(state, &target);
                    return domain_error_response(endpoint_path, request_id, error);
                }
                Vec::new()
            } else {
                (verified.as_ref())
                    .and_then(|notice| approval_key_steps(&target, &answer_key, Some(notice)))
                    .unwrap_or_else(|| {
                        crate::session_chat_send::build_terminal_picker_answer_steps(&answer_key)
                    })
            }
        }
        _ => {
            return domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "invalidParams",
                    message:
                        "answerSessionChatPrompt kind must be \"question\", \"approval\" or \"terminalChoice\"."
                            .to_string(),
                },
            );
        }
    };
    let queued = !steps.is_empty();
    if is_omp_approval_guard(&steps) {
        if let Err(error) = answer_through_omp_guard(&target, steps).await {
            return domain_error_response(endpoint_path, request_id, error);
        }
    } else if queued {
        crate::session_chat_send::enqueue_session_chat_send(
            &target.project_id,
            &target.session_id,
            &target.zmx_name,
            "session-chat-answer",
            steps,
        );
    }
    /*
    CDXC:SessionChat 2026-10-28 WHY: the chat's approval card answers Claude's permission prompt
    through its numbered rows (`terminalChoice`), and its No row interrupts the tool call just as
    silently as Deny's Escape: no PostToolUse, no Stop. The stored card outlived the answer, so the
    session sat idle under the red "waiting for approval" dot until its next turn (found testing
    plan mode on Linux; gxserver, every platform). The No row retires the card like Deny does.
    */
    let denied_approval = denied_permission_row
        || kind == "approval"
            && params
                .get("approvalSend")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .is_empty();
    if kind == "approval" || kind == "terminalChoice" {
        note_terminal_approval(state, &target, &params, permission_notice, !denied_approval);
    }
    if denied_approval {
        if let Some(answered) = crate::agents::session_chat_prompt_setting(&target.session)
            .as_deref()
            .and_then(crate::session_chat::parse_stored_session_chat_prompt)
            .filter(|prompt| {
                matches!(
                    prompt,
                    crate::session_chat::SessionChatInteractivePrompt::Approval { .. }
                )
            })
        {
            crate::session_chat_interactive::retire_denied_session_chat_approval(
                state,
                &target.project_id,
                &target.session_id,
                &answered,
            );
        }
    }
    /*
    CDXC:SessionChat 2026-08-21:
    The card the user just answered is a TERMINAL NOTICE, and notices only
    retire when a fresh capture proves the screen is clean. Left to the
    follower's ~30s probe the answered picker would stay on screen in chat for
    half a minute, so borrow the post-dispatch redetect: it re-reads the screen
    at +2s and +6s and republishes, which is exactly the window the picker
    needs to tear down.
    */
    if matches!(kind, "terminalChoice" | "question" | "approval") {
        let agent =
            crate::session_chat_follower::session_chat_display_agent_for_session(&target.session);
        schedule_session_chat_option_redetect(
            state,
            &target.project_id,
            &target.session_id,
            agent.as_deref(),
        );
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, json!({ "queued": queued })),
    )
}
