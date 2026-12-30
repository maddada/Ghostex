//! Creating and promoting coordinators: their role, playbook and first message.

use super::*;

/// `/api/createAgentSession` with a `coordinator` object: marks the session as one that takes its
/// role from the `ghostex-coordinator` skill, so the older role channels (ZCode's SessionStart
/// pointer) leave it alone.
pub(crate) fn prepare_coordinator_create_params(
    params: &Map<String, Value>,
) -> std::result::Result<Map<String, Value>, DomainStateError> {
    let mut params = params.clone();
    if !params.get("coordinator").is_some_and(Value::is_object) {
        return Ok(params);
    }
    let skill_only_start = coordinators::coordinator_create_request(&params)?
        .is_some_and(|request| request.first_request.is_empty());
    let runtime = params
        .entry("runtimeSettings".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(runtime) = runtime.as_object_mut() {
        runtime.insert(
            coordinators::COORDINATOR_ROLE_SETTING.to_string(),
            json!(coordinators::COORDINATOR_ROLE_SKILL),
        );
        if skill_only_start {
            runtime.insert(
                coordinators::COORDINATOR_SKILL_ONLY_START_SETTING.to_string(),
                json!(true),
            );
        }
    }
    Ok(params)
}

/// Hands a just-created orchestrator its role: installs the `ghostex-coordinator` skill for its
/// agent and queues its first message (the skill line, then the create's first request) as a
/// startup send, or, when the create asked to hold it (`coordinator.holdFirstMessage`), keeps it
/// typed in the agent's box until the user starts it (session_chat_first_message.rs). A ZCode
/// orchestrator's chosen model goes first as a `/model` line and an OpenCode one's as a deferred
/// session-only model pick with its variant (GitHub #1845), because neither has a launch model flag
/// and the first message must run on the model the user picked.
pub(crate) fn start_orchestrator_role(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    family: &str,
    params: &Map<String, Value>,
) -> std::result::Result<(), DomainStateError> {
    // A saved model starts on the newest version of its family here too, as the session's own
    // launch did (agent_model_follow.rs); the switch is read from the shared settings file.
    let followed = crate::agent_model_follow::follow_saved_pick(params, Some(family), &Map::new());
    let params = followed.as_ref().map_or(params, |(followed, _)| followed);
    pick_start_model(state, project_id, session_id, family, params)?;
    let first_request = coordinators::coordinator_create_request(params)?
        .map(|request| request.first_request)
        .unwrap_or_default();
    let first_message = coordinators::orchestrator_first_message(family, &first_request);
    // New Coordinator and `ghostex coordinator create` keep it unsent until the user starts it
    // (CDXC:Coordinators 2026-11-18 in session_chat_first_message.rs).
    if crate::session_chat_first_message::create_holds_first_message(params) {
        return crate::session_chat_first_message::hold(
            state,
            project_id,
            session_id,
            &first_message,
        );
    }
    queue_session_chat_prompt(state, project_id, session_id, &first_message, true)
}

/// Queues the model `params` name for an orchestrator whose agent takes none on its launch line.
pub(crate) fn pick_start_model(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    family: &str,
    params: &Map<String, Value>,
) -> std::result::Result<(), DomainStateError> {
    if let Some(Value::Object(mut selection)) =
        coordinators::coordinator_model_selection(family, params)
    {
        selection.insert("projectId".to_string(), json!(project_id));
        selection.insert("sessionId".to_string(), json!(session_id));
        crate::session_chat_model_selection::enqueue_for_caller(state, &selection, true)?;
    } else if let Some(line) = coordinators::coordinator_model_line(family, params) {
        queue_session_chat_prompt(state, project_id, session_id, &line, true)?;
    }
    Ok(())
}

/// Queues a message in a session's chat queue and tells its viewers. A `startup_send` is a new
/// session's first message: the queue holds it until the agent's input box is up (the feedback
/// agent's brief, server/src/feedback/agent.rs, goes this way too).
pub(crate) fn queue_session_chat_prompt(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    text: &str,
    startup_send: bool,
) -> std::result::Result<(), DomainStateError> {
    let mut queue_params = Map::new();
    queue_params.insert("projectId".to_string(), json!(project_id));
    queue_params.insert("sessionId".to_string(), json!(session_id));
    queue_params.insert("text".to_string(), json!(text));
    queue_params.insert("startupSend".to_string(), json!(startup_send));
    let result = crate::session_chat_queue::handle_session_chat_queue_endpoint(
        &state.paths,
        state.metadata.server_id.as_str(),
        "/api/queueSessionChatPrompt",
        &queue_params,
    )?;
    if result.broadcast {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
            state, project_id, session_id,
        );
    }
    Ok(())
}

/// `/api/promoteCoordinator`: makes an existing session a coordinator, then types its playbook
/// into the session's chat the way Enter in the chat box does (`send_playbook_now`).
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User: "when we make session into a coordinator from the sidebar then please send the message right away don't queue it". The playbook used to go into the session's chat queue, which holds it like a Tab-queued message until the agent is idle. It now goes through the same send the chat's Send and `ghostex agents send` use: typed and submitted now, picked up by a busy agent at its next input boundary (no interrupt), and a sleeping or closed session is woken and holds it as its first message. The sidebar menu and `ghostex coordinator promote` both reach this one handler. The later "playbook changed" messages (coordinators/playbook/) are unchanged.
/// See also the CDXC:Coordinators decision on `promote_session_to_coordinator`.
pub(crate) async fn handle_promote_coordinator_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    // The database handle is not Send, so it is dropped before the send below awaits.
    let promoted = {
        let db = match open_gxserver_database(&state.paths) {
            Ok(db) => db,
            Err(error) => {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "internalError",
                        message: format!("SQLite gxserver state error: {error}"),
                    },
                );
            }
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let _identity_source =
            crate::session_identity_log::identity_write_source(format!("endpoint:{endpoint_path}"));
        promote_coordinator(state, &db, &repository, &params)
    };
    let promoted = match promoted {
        Ok(promoted) => promoted,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    // The coordinator record is committed, so a failure from here on is reported, not raised.
    // A draft promoted at first-send time (`forDraft: true`) sends its own first prompt carrying
    // `COORDINATOR_GUIDE_LINE`, so skip the extra mid-conversation playbook message.
    let playbook_error = if promoted.playbook_message.is_empty() {
        None
    } else {
        send_playbook_now(state, &promoted.key, &promoted.playbook_message)
            .await
            .err()
    };
    let (project_id, session_id) = &promoted.key;
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "ok": true,
                "globalRef": crate::ids::create_global_session_ref(state.metadata.server_id.as_str(), project_id, session_id),
                "title": promoted.title,
                // The key keeps its old name for clients that read it: the message is sent, not queued.
                "playbookQueued": playbook_error.is_none(),
                "playbookError": playbook_error,
            }),
        ),
    )
}

/// A promotion's stored record, before its playbook message is sent.
pub(super) struct PromotedCoordinator {
    pub(super) key: SessionKey,
    pub(super) title: String,
    playbook_message: String,
}

fn promote_coordinator(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> std::result::Result<PromotedCoordinator, DomainStateError> {
    let promotion = coordinators::promote_session_to_coordinator(
        db,
        state.metadata.server_id.as_str(),
        params,
    )?;
    let (project_id, session_id) = &promotion.key;
    schedule_presentation_session_delta(state, db, repository, project_id, session_id)?;
    Ok(PromotedCoordinator {
        key: promotion.key,
        title: promotion.title,
        playbook_message: promotion.playbook_message,
    })
}

/// Sends a promoted session its playbook through the chat's own send: the default `ghostex agents
/// send` delivery (typed now, a busy agent takes it at its next input boundary, a sleeping session
/// is woken and holds it as its first message), not the chat queue.
async fn send_playbook_now(
    state: &AppState,
    key: &SessionKey,
    message: &str,
) -> std::result::Result<(), String> {
    let body = json!({
        "params": {
            "projectId": key.0,
            "sessionId": key.1,
            "text": message,
            "sendRequestId": Uuid::new_v4().to_string(),
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    if routed.response.status().is_success() {
        return Ok(());
    }
    let bytes = to_bytes(routed.response.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    Err(String::from_utf8_lossy(&bytes).to_string())
}

#[cfg(test)]
mod skill_only_start_tests {
    use super::prepare_coordinator_create_params;
    use serde_json::{json, Map, Value};

    fn prepared(coordinator: Value) -> Value {
        let params = json!({ "coordinator": coordinator });
        let params: Map<String, Value> = params.as_object().unwrap().clone();
        Value::Object(prepare_coordinator_create_params(&params).unwrap())
    }

    #[test]
    fn a_coordinator_without_a_first_request_is_marked_skill_only() {
        let params = prepared(json!({ "goal": "Ship it" }));
        assert_eq!(
            params["runtimeSettings"]["coordinatorSkillOnlyStart"],
            json!(true)
        );
    }

    #[test]
    fn a_coordinator_with_a_first_request_is_not() {
        let params = prepared(json!({ "firstRequest": "Fix the build" }));
        assert!(params["runtimeSettings"]
            .get("coordinatorSkillOnlyStart")
            .is_none());
    }
}
