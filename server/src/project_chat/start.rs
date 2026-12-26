//! `/api/startProjectChat { text, computers?: [{ name, connected, serverId? }], requestId? }`, from
//! the user's own devices only, answers `{ projectId, sessionId, agentId }`. `computers` are the
//! user's others as the app that asks knows them, since this gxserver doesn't know one that is off.
//! Asked again with the same `requestId` (its answer got lost), it answers the chat it started.

use std::sync::Mutex;

use ghostex_gx_chat_core::session::appended_notes::with_system_notes;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::agents::{
    apply_created_session_identity, create_agent_session_params_for_project, FIRST_PROMPT_TITLE_KEY,
};
use crate::chief::{default_agent, spawn_start_provider};
use crate::domain::{DomainRepository, DomainStateError};
use crate::gbots::bot_agent_rows_from_projects;
use crate::server::{
    queue_session_chat_prompt, restore_parked_project_for_new_session,
    schedule_presentation_session_delta, AppState,
};

pub(crate) const START_PROJECT_CHAT_ENDPOINT: &str = "/api/startProjectChat";

const NOTE: &str = include_str!("note.md");

pub(crate) const PROJECT_CHAT_CAPABILITY: &str = "projectChat";

/// Marks these chats in their `runtimeSettings`: `{ requestId? }`.
pub(crate) const PROJECT_CHAT_KEY: &str = "projectChat";

/// One start at a time, so a repeated one finds the chat the first one made.
static STARTS: Mutex<()> = Mutex::new(());

/// Whether the chat gets a project first. Where it belongs is that project, so Flow does not file
/// it by its words (flow_agent/facts.rs).
pub(crate) fn is_project_chat(session: &Value) -> bool {
    session["runtimeSettings"][PROJECT_CHAT_KEY].is_object()
}

/// CDXC:AddProject 2026-12-25 WHY:
/// The chat starts on `text` as the user's own words, and an agent's session token may not write in the user's name.
pub(crate) fn owner_only() -> DomainStateError {
    DomainStateError {
        code: "forbidden",
        message: "Only your own devices can start this chat.".to_string(),
    }
}

/// The most of the user's words a chat starts with.
const TEXT_MAX_CHARS: usize = 20_000;

pub(crate) fn start(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = params.get("text").and_then(Value::as_str);
    let text = text.map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Err(DomainStateError::bad_request(
            "Say which project you want first.",
        ));
    }
    if text.chars().count() > TEXT_MAX_CHARS {
        return Err(DomainStateError::bad_request("That is too long to send."));
    }
    let request = params.get("requestId").and_then(Value::as_str);
    let request = request.map(str::trim).filter(|request| !request.is_empty());
    let _one_at_a_time = STARTS.lock();
    if let Some(request) = request {
        let started = repository.list_sessions_with_runtime_object(PROJECT_CHAT_KEY)?;
        let of_this = |session: &&Value| {
            session["runtimeSettings"][PROJECT_CHAT_KEY]["requestId"].as_str() == Some(request)
        };
        if let Some(session) = started.iter().find(of_this) {
            return Ok(answer(session));
        }
    }
    let projects = repository.list_projects()?;
    let rows = bot_agent_rows_from_projects(&projects);
    let agent_id = default_agent(&state.paths, db, &rows);
    let Some(agent) = agent_id.as_deref().and_then(|agent_id| {
        rows.iter()
            .find(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id))
    }) else {
        return Err(DomainStateError::bad_request(
            "No agent is set up on this computer yet. Set one up in Settings > Agents first.",
        ));
    };
    let project = crate::no_project::ensure_no_project_project(state, db, &repository)?;
    let mut create = Map::new();
    for (key, value) in [
        ("agentId", json!(agent_id)),
        ("projectId", project["projectId"].clone()),
        ("surface", json!("workspace")),
        ("requireLaunchCommand", json!(true)),
        ("launchSettings", Value::Object(launch_settings(agent))),
        // Only names the chat; the queue below delivers it.
        (
            "runtimeSettings",
            json!({
                "firstUserMessage": text,
                FIRST_PROMPT_TITLE_KEY: super::name::name_for(text),
                PROJECT_CHAT_KEY: { "requestId": request },
            }),
        ),
    ] {
        create.insert(key.to_string(), value);
    }
    let create = create_agent_session_params_for_project(db, &project, &create)?;
    let created = repository.create_session(&create, false)?;
    let session = apply_created_session_identity(repository, &created, &create)?;
    let others = params.get("computers").and_then(Value::as_array);
    let note = note(state, &projects, others.map_or(&[], Vec::as_slice));
    let message = with_system_notes(text, &[&note]);
    if let Err(error) = send_first(state, db, repository, &project, &session, &message) {
        // A chat that never got the words would be what a repeated start finds.
        let _ = repository.remove_session(&key_params(&session));
        return Err(error);
    }
    Ok(answer(&session))
}

/// No permission mode: a mode named here would beat the user's level, and go along into the project.
pub(crate) fn launch_settings(agent: &Value) -> Map<String, Value> {
    [("agentCommand", "command"), ("icon", "icon")]
        .into_iter()
        .filter_map(|(key, field)| Some((key.to_string(), agent.get(field)?.clone())))
        .collect()
}

fn send_first(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    project: &Value,
    session: &Value,
    message: &str,
) -> Result<(), DomainStateError> {
    let id = |key: &str| session[key].as_str().unwrap_or_default();
    let (project_id, session_id) = (id("projectId"), id("sessionId"));
    crate::session_chat_opencode::queue_start_model(db, project, session);
    restore_parked_project_for_new_session(state, db, repository, project_id)?;
    queue_session_chat_prompt(state, project_id, session_id, message, true)?;
    schedule_presentation_session_delta(state, db, repository, project_id, session_id)?;
    spawn_start_provider(state, project_id, session_id);
    Ok(())
}

fn key_params(session: &Value) -> Map<String, Value> {
    ["projectId", "sessionId"]
        .into_iter()
        .map(|key| (key.to_string(), session[key].clone()))
        .collect()
}

fn answer(session: &Value) -> Value {
    json!({
        "projectId": session["projectId"],
        "sessionId": session["sessionId"],
        "agentId": session["agentId"],
    })
}

fn note(state: &AppState, projects: &[Value], others: &[Value]) -> String {
    let (folder, guessed) = super::projects_folder(&state.paths, projects);
    let guessed = match guessed {
        false => "",
        true => " No projects folder is set in Settings > Projects, so this is where most of their projects are; say so when you put something there.",
    };
    let others: Vec<String> = others
        .iter()
        .filter_map(|computer| {
            let name = computer["name"].as_str()?.replace(char::is_control, " ");
            let name = name.trim();
            let state = match computer["connected"].as_bool()? {
                true => "connected",
                false => "off or not connected",
            };
            let id = computer["serverId"].as_str().unwrap_or_default();
            let is_id = !id.is_empty() && id.chars().all(char::is_alphanumeric);
            let id = is_id.then(|| format!("{id}, ")).unwrap_or_default();
            (!name.is_empty()).then(|| format!("{name} ({id}{state})"))
        })
        .collect();
    let others = match others.is_empty() {
        true => String::new(),
        false => format!(
            " Their other computers: {}. Call each one what it is called here; `ghostex` may list it under its system's name, with the same id.",
            others.join(", ")
        ),
    };
    NOTE.replace(
        "{computer}",
        &crate::connected_computers::this_computer_name(),
    )
    .replace("{others}", &others)
    .replace("{folder}", &folder)
    .replace("{guessed}", guessed)
}
