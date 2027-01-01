//! A chat Ghostex starts by itself with its first message, after a press on something other than New
//! Agent: Send Bug / Feedback (feedback/agent.rs) and a Live page's Send to Claude
//! (visual_pages/claude_copy.rs).

use serde_json::{json, Map, Value};

use super::{
    apply_created_session_identity, create_agent_session_params_for_project, read_agent_settings,
};
use crate::{
    domain::{DomainRepository, DomainStateError},
    server::{queue_session_chat_prompt, schedule_presentation_session_delta, AppState},
    sidebar_hud::sidebar_agent_buttons_from_projects,
    zmx::{dispatch_zmx_lifecycle_endpoint, ZmxEndpointError, ZmxServerContext},
};

/// The agents Ghostex can start here by itself: the sidebar's agents that have a launch command.
///
/// CDXC:Feedback 2026-12-16 DECISION: user, on the finished pill (Q1723): "remove claude cloud from being an option here". A bug report runs on this computer, reading its logs and settings, so Claude (cloud) is never offered or started for one.
pub(crate) fn local_agents(projects: &[Value]) -> Vec<Value> {
    let field = |agent: &Value, key: &str| {
        agent[key]
            .as_str()
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    sidebar_agent_buttons_from_projects(projects)
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|agent| {
            field(agent, "agentId") != "claude-cloud"
                && field(agent, "icon") != "claude-cloud"
                && !field(agent, "command").is_empty()
        })
        .collect()
}

/// What to start.
pub(crate) struct NewChat<'a> {
    pub(crate) project: &'a Value,
    /// One of [`local_agents`].
    pub(crate) agent: &'a Value,
    pub(crate) title: &'a str,
    pub(crate) model: Option<String>,
    pub(crate) prompt: &'a str,
    /// A Terminal-based chat, whatever Settings start new ones as.
    pub(crate) in_terminal: bool,
}

/// Creates the chat, starts its agent and queues its first message:
/// `{projectId, sessionId, agentId, agentName, providerStarted, promptQueued}`.
pub(crate) fn start_chat(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    chat: &NewChat,
) -> Result<Value, DomainStateError> {
    // `firstUserMessage` only names the session; the startup send below delivers the prompt.
    let runtime = json!({ "firstUserMessage": chat.prompt });
    let mut result = open_chat(state, db, repository, chat, runtime, None)?;
    let project_id = text_of(&result, "projectId")?;
    let session_id = text_of(&result, "sessionId")?;
    // CDXC:Feedback 2026-10-16 WHY: `runtimeSettings.firstUserMessage` is metadata nothing types, so the live check's Codex sat at an empty prompt. The brief goes through the session's chat queue as its startup send, the way orchestrator threads get their task: the queue holds it until the agent's input box is up, for every agent, and sends it once. A failed provider start still queues it, and the send wakes the session.
    if let Err(error) =
        queue_session_chat_prompt(state, &project_id, &session_id, chat.prompt, true)
    {
        result["promptQueued"] = json!(false);
        result["promptQueueError"] = json!(error.message);
    } else {
        result["promptQueued"] = json!(true);
    }
    Ok(result)
}

/// Creates the chat and starts its agent in "Ask for everything", whatever the project or this
/// computer is set to, without a message: `{projectId, sessionId, agentId, agentName,
/// providerStarted}`. Whether the agent took the level is for the caller to ask it.
pub(crate) fn open_asking_chat(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    chat: &NewChat,
) -> Result<Value, DomainStateError> {
    let runtime = json!({ "acpApprovalLevel": "ask", "acpApprovalLevelPicked": true });
    open_chat(state, db, repository, chat, runtime, Some("disabled"))
}

fn open_chat(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    chat: &NewChat,
    mut runtime: Value,
    accept_all_mode: Option<&str>,
) -> Result<Value, DomainStateError> {
    let agent_id = chat.agent["agentId"].as_str().unwrap_or_default();
    let agent_name = chat.agent["name"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("The agent");
    let mut launch_settings = Map::new();
    for (key, field) in [("agentCommand", "command"), ("icon", "icon")] {
        if let Some(value) = chat.agent.get(field) {
            launch_settings.insert(key.to_string(), value.clone());
        }
    }
    if let Some(mode) = accept_all_mode {
        launch_settings.insert("acceptAllMode".to_string(), json!(mode));
    }
    let mut create_params = Map::new();
    create_params.insert("agentId".to_string(), json!(agent_id));
    create_params.insert(
        "projectId".to_string(),
        json!(text_of(chat.project, "projectId")?),
    );
    create_params.insert("surface".to_string(), json!("workspace"));
    create_params.insert("requireLaunchCommand".to_string(), json!(true));
    create_params.insert("title".to_string(), json!(chat.title));
    create_params.insert("launchSettings".to_string(), Value::Object(launch_settings));
    if let Some(model) = &chat.model {
        create_params.insert("agentModel".to_string(), json!(model));
    }
    if chat.in_terminal {
        // As somebody's own choice for this chat: `runtime_acp_off` in launch_plan.rs.
        runtime[crate::acp::SESSION_NON_CLI_ACTIVE_KEY] = json!(false);
        runtime[crate::acp::SESSION_ACP_ACTIVE_KEY] = json!(false);
    }
    create_params.insert("runtimeSettings".to_string(), runtime);
    let normalized = create_agent_session_params_for_project(db, chat.project, &create_params)?;
    let created = repository.create_session(&normalized, false)?;
    let session = apply_created_session_identity(repository, &created, &normalized)?;
    let project_id = text_of(&session, "projectId")?;
    let session_id = text_of(&session, "sessionId")?;
    crate::session_chat_opencode::queue_start_model(db, chat.project, &session);
    schedule_presentation_session_delta(state, db, repository, &project_id, &session_id)?;

    let mut result = json!({
        "projectId": project_id,
        "sessionId": session_id,
        "agentId": agent_id,
        "agentName": agent_name,
    });
    start_session_provider(state, db, repository, &project_id, &session_id, &mut result)?;
    Ok(result)
}

/// Starts the new session's zmx provider, as `ghostex create-agent` does, so the first message
/// reaches a live agent; a failed start is reported on `result`.
fn start_session_provider(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    result: &mut Value,
) -> Result<(), DomainStateError> {
    let context = zmx_context(state);
    let agent_settings = read_agent_settings(db)?;
    let mut provider_params = Map::new();
    provider_params.insert("projectId".to_string(), json!(project_id));
    provider_params.insert("sessionId".to_string(), json!(session_id));
    match dispatch_zmx_lifecycle_endpoint(
        repository,
        "/api/startSessionProvider",
        &provider_params,
        &context,
        &agent_settings,
    ) {
        Ok(_) => result["providerStarted"] = json!(true),
        Err(error) => {
            let message = match error {
                ZmxEndpointError::DependencyUnavailable(message) => message,
                ZmxEndpointError::Domain(error) => error.message,
            };
            result["providerStarted"] = json!(false);
            result["providerStartError"] = json!(message);
        }
    }
    let _ = schedule_presentation_session_delta(state, db, repository, project_id, session_id);
    Ok(())
}

/// How gxserver reaches itself for a zmx lifecycle call.
pub(crate) fn zmx_context(state: &AppState) -> ZmxServerContext {
    ZmxServerContext {
        auth_token_file: state.paths.auth_token_file.to_string_lossy().to_string(),
        base_url: format!(
            "http://{}:{}",
            state.config.listeners.local.host, state.config.listeners.local.port
        ),
    }
}

fn text_of(value: &Value, key: &str) -> Result<String, DomainStateError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::corrupt_state(format!("Missing {key}.")))
}
