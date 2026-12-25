//! This computer's chats that are new to Flow: started since it organizes here, with a title of
//! their own, and in no project.

use std::collections::HashMap;

use chrono::{DateTime, SecondsFormat, Utc};
use ghostex_gx_core::flow_lanes::{flow_chat_ref, FlowMemory, FlowNewcomer};
use rusqlite::{params, Connection};
use serde_json::Value;

use crate::agents::is_terminal_auto_working_directory_title;
use crate::domain::{sql_error, DomainRepository, DomainStateError};
use crate::server::title_generation::{first_prompt_agent_name, is_generic_agent_session_title};
use crate::server::{read_runtime_text, read_session_text};

/// How many of the newest chats count as new. Well under half of what [`FlowMemory`] keeps, so no
/// chat Flow has looked at is forgotten while it still counts, which would ask about it for ever.
const NEWEST: usize = 200;

/// The chats still open for Flow, by [`flow_chat_ref`]. gx-core has the last word on each: it
/// knows where they are.
pub(super) fn newcomers(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    memory: &FlowMemory,
) -> Result<HashMap<String, FlowNewcomer>, DomainStateError> {
    let mut found = HashMap::new();
    let mut projects: HashMap<String, bool> = HashMap::new();
    for (project_id, session_id) in chats_since(db, memory.since_ms)? {
        let loose = match projects.get(&project_id) {
            Some(loose) => *loose,
            None => {
                let project = repository.get_project(&project_id)?;
                let loose = project.as_ref().is_some_and(holds_loose_chats);
                projects.insert(project_id.clone(), loose);
                loose
            }
        };
        if !loose {
            continue;
        }
        let Some(session) = repository.get_session(&project_id, &session_id)? else {
            continue;
        };
        if crate::project_chat::is_project_chat(&session) {
            continue;
        }
        let Some(title) = own_title(&session) else {
            continue;
        };
        let chat = flow_chat_ref(server_id, &project_id, &session_id);
        if memory.is_settled(&chat, &title) || crate::gbots::chat_of(&session).is_some() {
            continue;
        }
        found.insert(chat.clone(), FlowNewcomer { chat, title });
    }
    Ok(found)
}

/// The newest agent chats started since `since_ms` that are not closed.
fn chats_since(db: &Connection, since_ms: u64) -> Result<Vec<(String, String)>, DomainStateError> {
    let since = DateTime::<Utc>::from_timestamp_millis(since_ms as i64)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut statement = db
        .prepare_cached(
            "SELECT projectId, sessionId FROM sessions WHERE kind = 'agent' AND createdAt >= ?1 \
             AND lifecycleState IN ('running', 'sleeping', 'missing', 'unknown') \
             ORDER BY createdAt DESC LIMIT ?2",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map(params![since, NEWEST], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(sql_error)?;
    rows.collect::<Result<_, _>>().map_err(sql_error)
}

/// The home and "No project" hold chats about anything. The Ghostex config folder's are Ghostex's
/// own (help, reports, Flow itself).
fn holds_loose_chats(project: &Value) -> bool {
    crate::chief::is_home_project(project) || crate::no_project::is_no_project_project(project)
}

/// The chat's title once it says what the chat is about, and none is being made any more.
pub(super) fn own_title(session: &Value) -> Option<String> {
    let title = read_session_text(session, "title")?;
    let still_to_come = read_runtime_text(session, "titleSource").as_deref() == Some("placeholder")
        || read_runtime_text(session, "gxserverFirstPromptAutoTitleStatus").as_deref()
            == Some("running")
        || is_terminal_auto_working_directory_title(session)
        || is_generic_agent_session_title(
            first_prompt_agent_name(session).as_deref(),
            Some(&title),
        );
    (!still_to_come).then_some(title)
}

/// What the chat began with, when that can be read: the hooks of a chat in CLI mode save it with
/// the session, for one in Native mode it is in the agent's transcript only.
pub(super) fn first_message(
    repository: &DomainRepository<'_>,
    server_id: &str,
    chat: &str,
) -> Option<String> {
    let (project_id, session_id) = chat
        .strip_prefix(server_id)?
        .strip_prefix(':')?
        .split_once(':')?;
    let session = repository.get_session(project_id, session_id).ok()??;
    let message = read_runtime_text(&session, "firstUserMessage").or_else(|| {
        crate::agent_transcripts::recent_session_user_prompts(
            &crate::session_chat_follower::session_chat_agent_for_session(&session)?,
            read_runtime_text(&session, "agentSessionId").as_deref(),
            read_runtime_text(&session, "agentSessionPath").as_deref(),
        )
        .into_iter()
        .next()
    })?;
    let message = crate::coordinators::strip_agent_message_header(&message).trim();
    (!message.is_empty()).then(|| message.to_string())
}
