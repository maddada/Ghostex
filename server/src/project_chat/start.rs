//! `/api/startProjectChat { text, computers?: [{ name, connected, serverId? }] }` answers `{ projectId,
//! sessionId, agentId }`. `computers` are the user's others as the app that asks knows them, since
//! this gxserver doesn't know one that is off.

use ghostex_gx_chat_core::session::appended_notes::with_system_notes;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::agents::{apply_created_session_identity, create_agent_session_params_for_project};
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

/// Marks these chats in their `runtimeSettings`.
const PROJECT_CHAT_KEY: &str = "projectChat";

/// Whether the chat gets a project first. Where it belongs is that project, so Flow does not file
/// it by its words (flow_agent/facts.rs).
pub(crate) fn is_project_chat(session: &Value) -> bool {
    session["runtimeSettings"][PROJECT_CHAT_KEY] == true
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
    let mut launch = Map::new();
    for (key, field) in [("agentCommand", "command"), ("icon", "icon")] {
        if let Some(value) = agent.get(field) {
            launch.insert(key.to_string(), value.clone());
        }
    }
    // Codex's sandbox below Full keeps `ghostex` from reaching gxserver, as for Ghostex AI.
    if crate::coordinators::coordinator_launcher_family(agent) == Some("codex") {
        launch.insert("acceptAllMode".to_string(), json!("enabled"));
    }
    let project = crate::no_project::ensure_no_project_project(state, db, &repository)?;
    let mut create = Map::new();
    for (key, value) in [
        ("agentId", json!(agent_id)),
        ("projectId", project["projectId"].clone()),
        ("surface", json!("workspace")),
        ("requireLaunchCommand", json!(true)),
        ("launchSettings", Value::Object(launch)),
        // Only names the chat; the queue below delivers it.
        (
            "runtimeSettings",
            json!({ "firstUserMessage": text, PROJECT_CHAT_KEY: true }),
        ),
    ] {
        create.insert(key.to_string(), value);
    }
    let create = create_agent_session_params_for_project(db, &project, &create)?;
    let created = repository.create_session(&create, false)?;
    let session = apply_created_session_identity(repository, &created, &create)?;
    let id = |key: &str| session[key].as_str().unwrap_or_default().to_string();
    let (project_id, session_id) = (id("projectId"), id("sessionId"));
    crate::session_chat_opencode::queue_start_model(db, &project, &session);
    restore_parked_project_for_new_session(state, db, repository, &project_id)?;
    schedule_presentation_session_delta(state, db, repository, &project_id, &session_id)?;
    let others = params.get("computers").and_then(Value::as_array);
    let note = note(state, &projects, others.map_or(&[], Vec::as_slice));
    let message = with_system_notes(text, &[&note]);
    queue_session_chat_prompt(state, &project_id, &session_id, &message, true)?;
    spawn_start_provider(state, &project_id, &session_id);
    Ok(json!({
        "projectId": project_id,
        "sessionId": session_id,
        "agentId": agent_id,
    }))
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
            let name = computer["name"].as_str()?.trim();
            let state = match computer["connected"].as_bool()? {
                true => "connected",
                false => "off or not connected",
            };
            let id = computer["serverId"].as_str().map(|id| format!("{id}, "));
            let id = id.unwrap_or_default();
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
