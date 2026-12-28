//! The "Sign in to …" row above the chat when an agent's call needs a sign-in only the user can do.
//!
//! The row is an ordinary to-do of the chat (`ghostex needs-you`, session_needs_you/) with a
//! command Ghostex can run, so the computer, the web build and the phone already draw it with a
//! button. The button opens the sign-in page in the computer's browser, waits for it, closes the
//! row and tells the agent to go on (session_needs_you/runner.rs).
//!
//! CDXC:Connectors 2026-12-28 DECISION:
//! User (Q3446 `t3-sign-in-button`: "build", on the page about t3code): when a connector's call needs a sign-in, the chat shows a Sign in button. Before, only the agent read that the connection "isn't signed in" and had to pass a command on.
//! SEE-ALSO: packages/gx-chat-core/src/extras/needs_you_command.rs (`run_label`, the allowed command).

use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::domain::DomainRepository;
use crate::security::Principal;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

use super::super::servers::{self, Connection};
use super::calls::blocking;
use super::session::AgentSession;

/// The start of every row's command, which is how an open row is found again.
const COMMAND: &str = "ghostex connectors reconnect";
/// How long the button waits for the user in the browser (a started sign-in is good for as long).
const WAIT_MINUTES: u32 = 10;

fn command_for(workspace: &str, connection: &Connection) -> String {
    format!(
        "{COMMAND} {} --workspace {workspace} --wait {WAIT_MINUTES} --no-todo",
        connection.id
    )
}

/// Asks the user to sign `reference` in, when that is why the agent's call failed. Answers what
/// the agent reads instead of the failure, or `None` when the connection is signed in. Blocking.
pub(super) fn ask(
    state: &Arc<AppState>,
    session: &AgentSession,
    reference: &str,
) -> Option<String> {
    let connection = servers::find_connection(&state.paths, &session.workspace, reference)
        .filter(|connection| !connection.ready())?;
    let name = connection.display_name();
    let command = command_for(&session.workspace, &connection);
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let request = |fields: Value| -> Option<Value> {
        let mut params: Map<String, Value> = fields.as_object().cloned()?;
        params.insert("projectId".into(), json!(session.project_id));
        params.insert("sessionId".into(), json!(session.session_id));
        // As the chat's own agent would ask, so a coordinator's thread asks on its item.
        crate::session_needs_you::handle_needs_you_request_with_window(
            state,
            &Principal::LocalAgent,
            &db,
            &repository,
            &params,
            None,
        )
        .ok()
    };
    let asked = request(json!({ "op": "list" }))
        .and_then(|list| list.get("items").and_then(Value::as_array).cloned())
        .is_some_and(|items| items.iter().any(|item| item["command"] == json!(command)));
    if !asked {
        request(json!({
            "op": "add",
            "title": format!("Sign in to {name}"),
            "detail": format!("The agent needs {name}, and its sign-in has ended or was never finished. Sign in opens {name}'s own page in the browser on this computer; the chat goes on by itself afterwards."),
            "command": command,
        }))?;
    }
    Some(format!(
        "{name} isn't signed in, so this call did not run. The user now sees a \"Sign in to {name}\" row with a button above this chat; don't ask again and don't sign in yourself. Go on with what doesn't need {name}, or end your turn: a message arrives here when the sign-in is done, then repeat the call."
    ))
}

/// Finishes the rows of connections that are signed in again (the user signed in from Settings or
/// another chat), and tells their agents as the button would. A row whose own button is running is
/// left to it.
pub(in crate::connectors) fn finish_signed_in(state: Arc<AppState>, workspace: String) {
    tokio::spawn(async move {
        let reader = state.clone();
        let rows = blocking(move || signed_in_rows(&reader, &workspace)).await;
        for (project_id, session_id, tag) in rows.unwrap_or_default() {
            crate::session_needs_you::finish_elsewhere(&state, &project_id, &session_id, &tag)
                .await;
        }
    });
}

/// The open rows (project, chat, tag) of `workspace`'s connections that are signed in. Blocking.
fn signed_in_rows(state: &AppState, workspace: &str) -> Vec<(String, String, String)> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let chats: Vec<(String, String)> = db
        .prepare(
            "SELECT projectId, sessionId FROM sessions WHERE instr(runtimeSettingsJson, ?1) > 0",
        )
        .and_then(|mut statement| {
            statement
                .query_map([COMMAND], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .unwrap_or_default();
    if chats.is_empty() {
        return Vec::new();
    }
    let done: Vec<String> = servers::connections_of(&state.paths, workspace)
        .iter()
        .filter(|connection| connection.ready())
        .map(|connection| command_for(workspace, connection))
        .collect();
    let mut rows = Vec::new();
    for (project_id, session_id) in chats {
        let Ok(Some(chat)) = repository.get_session(&project_id, &session_id) else {
            continue;
        };
        for item in crate::session_needs_you::NeedsYouRecord::of(&chat).open {
            if done.contains(&item.command)
                && !crate::session_needs_you::command_runs(&project_id, &session_id, &item.tag)
            {
                rows.push((project_id.clone(), session_id.clone(), item.tag));
            }
        }
    }
    rows
}
