//! The chat with Flow: an ordinary agent chat called "Flow", one per computer, made the first time
//! somebody opens it and never before. It runs in the Ghostex config folder like the help chats, on
//! the user's default agent, and changes the lanes with `ghostex lanes` like any other agent, so
//! its changes are in the lanes' history with Undo.
//!
//! Closing it ends it: the next open makes a new one. "Start over" does that too, and puts the old
//! one to sleep under the time it started, as New Chat does for Ghostex AI (chief/session.rs, whose
//! code for that and for picking the agent this uses).

use ghostex_gx_chat_core::session::appended_notes::with_system_notes;
use ghostex_gx_core::flow_lanes::flow_chat_ref;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::agents::{apply_created_session_identity, create_agent_session_params_for_project};
use crate::chief::{chief_agent_rows, dated_title, default_agent, spawn_start_provider};
use crate::domain::{DomainRepository, DomainStateError};
use crate::flow_lanes::{read_flow_document, tell_clients, write_flow_document};
use crate::server::{
    dispatch_zmx_lifecycle_http_blocking, lock_presentation_event_sequence,
    queue_session_chat_prompt, schedule_presentation_session_delta, AppState,
};

use super::store::open;

const FLOW_CHAT_TITLE: &str = "Flow";

const FIRST_MESSAGE: &str = "You are Flow, the agent that keeps the lanes of Ghostex Flow organized. Before your first reply, and again after any context compaction, run `ghostex lanes guide` and follow it. Then greet the user as its \"Your first reply\" section says.";

/// This computer's chat with Flow: its project and session.
type Chat = (String, String);

/// The runtime setting that makes a chat Flow's, for good: an earlier one, and one forked from it,
/// is still Flow's when another took its place.
pub(crate) const FLOW_CHAT_KEY: &str = "flowChat";

/// Whether `session` is a chat with Flow. Only Ghostex Flow shows one: Ghostex Classic, its search
/// and its alerts, and the phone never do.
///
/// CDXC:Islands 2026-12-23 WHY: nothing about Flow may change Ghostex Classic, so its chat is
/// `visibleInSidebarByDefault: false` (presentation/session_projection.rs), which every client,
/// older ones included, already leaves out of its lists, counts and tabs. What reaches people
/// without a list has its own check: Previous Sessions (presentation/snapshot.rs), the bell and
/// pushes (notification_feed/, push/events.rs, session_chat_send_failure.rs), alerts
/// (presentation/attention_alerts.rs), the phone (ghostex_cli/sessions/mobile_summary.rs,
/// live_activity/runtime.rs) and automations (automations/events.rs).
pub(crate) fn is_flow_chat(session: &Value) -> bool {
    session
        .pointer(&format!("/runtimeSettings/{FLOW_CHAT_KEY}"))
        .and_then(Value::as_bool)
        == Some(true)
}

/// The chat as it stands: `None` when there is none, or the user closed it.
pub(super) fn current(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
) -> Result<Option<Chat>, DomainStateError> {
    let document = read_flow_document(db)?;
    let Some((project, session)) = document
        .flow_chat(server_id)
        .and_then(|chat| chat.strip_prefix(server_id)?.strip_prefix(':'))
        .and_then(|chat| chat.split_once(':'))
    else {
        return Ok(None);
    };
    let open = repository
        .get_session(project, session)?
        .is_some_and(|session| crate::presentation::session_attributes::is_active(&session));
    Ok(open.then(|| (project.to_string(), session.to_string())))
}

/// Opens the chat, making it when there is none; `fresh` makes a new one either way.
pub(super) fn open_chat(state: &AppState, fresh: bool) -> Result<Value, DomainStateError> {
    /// Two windows opening it at once get the same chat.
    static MAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _making = MAKING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let db = open(state)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let old = current(&db, &repository, &state.metadata.server_id)?;
    if let Some((project_id, session_id)) = old.as_ref().filter(|_| !fresh) {
        return Ok(answer("existing", project_id, session_id));
    }
    let (project_id, session_id) = make(state, &db, &repository)?;
    spawn_start_provider(state, &project_id, &session_id);
    if let Some(old) = old {
        let state = state.clone();
        // The new chat opens at once; stopping the old one's agent can take a moment.
        std::thread::spawn(move || put_to_sleep(&state, &old));
    }
    Ok(answer("created", &project_id, &session_id))
}

fn answer(status: &str, project_id: &str, session_id: &str) -> Value {
    json!({ "status": status, "projectId": project_id, "sessionId": session_id })
}

fn make(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Result<Chat, DomainStateError> {
    let rows = chief_agent_rows(&repository.list_projects()?);
    let agent_id = default_agent(&state.paths, db, &rows);
    let Some(agent) = agent_id.as_deref().and_then(|agent_id| {
        rows.iter()
            .find(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id))
    }) else {
        return Err(DomainStateError::bad_request(
            "No agent can run Flow yet. Set up Claude, Codex or Antigravity in Settings > Agents first.",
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
    let project = crate::workspaces::config_folder_project(state, repository, db, &Map::new())?;
    let mut params = Map::new();
    for (key, value) in [
        ("agentId", json!(agent_id)),
        ("projectId", project["projectId"].clone()),
        ("surface", json!("workspace")),
        ("requireLaunchCommand", json!(true)),
        ("title", json!(FLOW_CHAT_TITLE)),
        ("launchSettings", Value::Object(launch)),
        // Only says what the chat began with; the queue below delivers it.
        (
            "runtimeSettings",
            json!({ "firstUserMessage": FIRST_MESSAGE, (FLOW_CHAT_KEY): true }),
        ),
    ] {
        params.insert(key.to_string(), value);
    }
    let params = create_agent_session_params_for_project(db, &project, &params)?;
    let created = repository.create_session(&params, false)?;
    let session = apply_created_session_identity(repository, &created, &params)?;
    let id = |key: &str| session[key].as_str().unwrap_or_default().to_string();
    let chat = (id("projectId"), id("sessionId"));
    note(state, db, &chat)?;
    crate::session_chat_opencode::queue_start_model(db, &project, &session);
    schedule_presentation_session_delta(state, db, repository, &chat.0, &chat.1)?;
    // Ghostex's words, not the user's, so they go as a system note, which no chat draws: it begins
    // with Flow's greeting.
    let opening = with_system_notes("", &[FIRST_MESSAGE]);
    queue_session_chat_prompt(state, &chat.0, &chat.1, opening.trim_start(), true)?;
    Ok(chat)
}

/// Saves which chat it is with the lanes, where every client reads it.
fn note(
    state: &AppState,
    db: &Connection,
    (project_id, session_id): &Chat,
) -> Result<(), DomainStateError> {
    let server_id = &state.metadata.server_id;
    {
        let _event_sequence = lock_presentation_event_sequence(state)?;
        let mut document = read_flow_document(db)?;
        let chat = flow_chat_ref(server_id, project_id, session_id);
        document.set_flow_chat(server_id, Some(&chat));
        write_flow_document(db, &document)?;
        tell_clients(state);
    }
    crate::settings_sync::nudge_settings_sync();
    Ok(())
}

/// Flow was turned off: without this its chat would run on where nobody can see or stop it.
pub(crate) fn sleep_with_flow_off(state: &AppState) {
    let Ok(db) = open(state) else {
        return;
    };
    let server_id = &state.metadata.server_id;
    let repository = DomainRepository::new(&db, server_id);
    if let Ok(Some(chat)) = current(&db, &repository, server_id) {
        sleep(state, &db, &repository, &chat);
    }
}

fn put_to_sleep(state: &AppState, chat: &Chat) {
    let Ok(db) = open(state) else {
        return;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let (project_id, session_id) = chat;
    if let Ok(Some(session)) = repository.get_session(project_id, session_id) {
        // A name the user gave it stays.
        if session["title"].as_str() == Some(FLOW_CHAT_TITLE) {
            let started = session["createdAt"].as_str().unwrap_or_default();
            let mut params = ids(chat);
            params.insert(
                "title".to_string(),
                json!(dated_title(FLOW_CHAT_TITLE, started)),
            );
            let _ = repository.update_session(&params);
        }
    }
    sleep(state, &db, &repository, chat);
}

fn sleep(state: &AppState, db: &Connection, repository: &DomainRepository<'_>, chat: &Chat) {
    let _ = dispatch_zmx_lifecycle_http_blocking(
        state,
        "/api/sleepSession".to_string(),
        "flow-chat-sleep".to_string(),
        ids(chat),
    );
    let _ = schedule_presentation_session_delta(state, db, repository, &chat.0, &chat.1);
}

fn ids((project_id, session_id): &Chat) -> Map<String, Value> {
    Map::from_iter([
        ("projectId".to_string(), json!(project_id)),
        ("sessionId".to_string(), json!(session_id)),
    ])
}
