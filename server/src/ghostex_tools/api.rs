//! What the routes of Ghostex's tools do: decide a call (async, since it may wait on a card),
//! cancel a waiting one, and list or take away what a project always allows.

use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::acp::AcpApprovalLevel;
use crate::connectors::{
    ask_with_card, cancel_card_of_call, ConnectorCardAnswer as Answer, CARD_TIMEOUT,
};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::storage::open_gxserver_database;

use super::argv::{command_of, Command};
use super::card::{question, title, CARD};
use super::decide::{decide, send_goes_to, Ask, Decision};
use super::rules;
use super::scope::Here;

/// How much of a chat's title a card shows.
const TITLE_SHOWN: usize = 80;

/// The session a call comes from.
struct Caller {
    project_id: String,
    project_path: std::path::PathBuf,
    session_id: String,
    /// The project whose rules count: a worktree follows its main project.
    rules_project: String,
    /// A GBot's chat opened through its API, where strangers write the messages.
    api_chat: bool,
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> &'a str {
    params.get(key).and_then(Value::as_str).unwrap_or_default()
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, DomainStateError> + Send + 'static,
) -> Result<T, DomainStateError> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| {
        Err(DomainStateError::corrupt_state(
            "The call stopped unexpectedly.",
        ))
    })
}

/// Blocking.
fn resolve(state: &AppState, params: &Map<String, Value>) -> Result<Caller, DomainStateError> {
    let (project_id, session_id) = (text(params, "projectId"), text(params, "sessionId"));
    let db = open_gxserver_database(&state.paths).map_err(|error| {
        DomainStateError::corrupt_state(format!("SQLite gxserver state error: {error}"))
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| DomainStateError::not_found("This session no longer exists."))?;
    let project = repository
        .get_project(project_id)?
        .ok_or_else(|| DomainStateError::not_found("This session's project no longer exists."))?;
    Ok(Caller {
        project_id: project_id.to_string(),
        project_path: project
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        session_id: session_id.to_string(),
        rules_project: crate::autopilot::main_project_of(&project)
            .unwrap_or_else(|| project_id.to_string()),
        api_chat: crate::agents::is_gbot_api_chat(
            session.get("runtimeSettings").and_then(Value::as_object),
        ),
    })
}

fn refused(text: impl Into<String>) -> Value {
    json!({ "refused": text.into() })
}

/// `/api/callGhostexTool` (`tool`, `arguments`, `callId`): `{ run: { args, stdin } }`, the command
/// the caller's MCP server runs as its session, or `{ refused }` with what to tell the agent.
pub(crate) async fn call_ghostex_tool(
    state: Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let (caller, mut command, decision) = {
        let state = state.clone();
        let params = params.clone();
        let result = blocking(move || {
            let caller = resolve(&state, &params)?;
            if caller.api_chat {
                return Ok(Err("This chat has no Ghostex tools.".to_string()));
            }
            let empty = Map::new();
            let arguments = params
                .get("arguments")
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            Ok(command_of(text(&params, "tool"), arguments).map(|command| {
                let decision = decide(
                    &command,
                    state.metadata.server_id.as_str(),
                    &caller.project_path,
                    &Here {
                        state: &state,
                        project_id: &caller.project_id,
                        session_id: &caller.session_id,
                    },
                );
                (caller, command, decision)
            }))
        })
        .await?;
        match result {
            Ok(call) => call,
            Err(why) => return Ok(refused(why)),
        }
    };
    if let Decision::Ask(mut ask) = decision {
        if let Some(name) = message_goes_to(&state, &command).await {
            ask.asks = format!("send a message to \u{201c}{name}\u{201d}");
        }
        let call_id = Some(text(&params, "callId")).filter(|id| !id.is_empty());
        if let Err(why) = permitted(&state, &caller, call_id, &mut ask, &command).await {
            return Ok(refused(why));
        }
        if let Some(folder) = ask.screenshot_folder {
            command.args.extend(["--new-png-in".into(), folder]);
        }
    }
    Ok(json!({ "run": { "args": command.args, "stdin": command.stdin } }))
}

/// The title of the chat `agents send` names by its reference here, on one line, for the card.
async fn message_goes_to(state: &Arc<AppState>, command: &Command) -> Option<String> {
    let own = state.metadata.server_id.to_string();
    let reference = send_goes_to(&command.args)
        .filter(|reference| {
            crate::ghostex_cli::rpc::is_gxserver_global_session_ref(reference)
                && reference.split(':').next() == Some(own.as_str())
        })?
        .to_string();
    let state = state.clone();
    let title = blocking(move || {
        let mut ids = reference.split(':').skip(1);
        let (project, session) = (
            ids.next().unwrap_or_default(),
            ids.next().unwrap_or_default(),
        );
        let db = open_gxserver_database(&state.paths)
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        DomainRepository::new(&db, own.as_str()).get_session(project, session)
    })
    .await
    .ok()??;
    let title = title.get("title").and_then(Value::as_str)?;
    let title: String = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(TITLE_SHOWN)
        .collect();
    (!title.is_empty()).then_some(title)
}

/// Whether a command that asks may run: the chat skips permissions, its project always allows it,
/// or the user says so on the card.
async fn permitted(
    state: &Arc<AppState>,
    caller: &Caller,
    call_id: Option<&str>,
    ask: &mut Ask,
    command: &Command,
) -> Result<(), String> {
    let paths = state.paths.clone();
    let project = caller.rules_project.clone();
    let allowed = blocking(move || Ok(rules::load(&paths, &project)))
        .await
        .unwrap_or_default();
    if allowed.iter().any(|entry| entry.rule == ask.rule) {
        return Ok(());
    }
    let legacy = ask.screenshot_folder.is_some() && {
        let exact = super::decide::exact_rule(command);
        allowed.iter().any(|entry| entry.rule == exact)
    };
    if legacy
        || crate::acp::channel::current_approval_level(
            state,
            &caller.project_id,
            &caller.session_id,
        )
        .await
            == AcpApprovalLevel::FullAccess
    {
        // Exact grants and Skip permissions keep the CLI's existing overwrite behavior.
        ask.screenshot_folder = None;
        return Ok(());
    }
    let answer = ask_with_card(
        state,
        &caller.project_id,
        &caller.session_id,
        call_id,
        title(ask),
        question(ask, command),
        CARD,
        None,
        CARD_TIMEOUT,
    )
    .await;
    match answer {
        // Its card offers no whole app.
        Answer::Approve | Answer::AlwaysApp => Ok(()),
        Answer::Always => {
            let (paths, project, ask, command) = (
                state.paths.clone(),
                caller.rules_project.clone(),
                ask.clone(),
                command.clone(),
            );
            // The user said yes to this one either way.
            if let Err(error) = blocking(move || {
                rules::allow(&paths, &project, &ask, &command)
                    .map_err(DomainStateError::bad_request)
            })
            .await
            {
                eprintln!("Ghostex's tools: {}", error.message);
            }
            Ok(())
        }
        Answer::Deny => Err("The user said no, so the command didn't run.".to_string()),
        Answer::Held => Err("Autopilot held this for the user, so the command didn't run. The user hasn't said no: it waits in their Inbox, and you'll hear it if they allow it. Go on without it.".to_string()),
        Answer::Unread => Err("Autopilot couldn't read this for certain, so the command didn't run. Its message says how to write it instead.".to_string()),
        Answer::Expired => Err(format!(
            "Nobody answered within {} minutes, so the command didn't run.",
            CARD_TIMEOUT.as_secs() / 60
        )),
        Answer::Cancelled => Err("The call was cancelled, so the command didn't run.".to_string()),
        Answer::Restarting => {
            Err("Ghostex restarted before anyone answered, so the command didn't run.".to_string())
        }
    }
}

/// `/api/cancelGhostexToolCall` (`callId`): the agent stopped a call of its session; its card goes
/// away. Blocking.
pub(crate) fn cancel_ghostex_tool_call(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    Ok(json!({
        "cancelled": cancel_card_of_call(
            state,
            text(params, "projectId"),
            text(params, "sessionId"),
            text(params, "callId"),
        )
    }))
}

/// `/api/ghostexToolRules`: what each project always allows, or only `projectId`'s. `op: "forget"`
/// first takes away that project's `number` (as listed, from 1), or all of them. Nothing here can
/// add one. Blocking.
pub(crate) fn ghostex_tool_rules(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| {
        DomainStateError::corrupt_state(format!("SQLite gxserver state error: {error}"))
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let named = match text(params, "projectId") {
        "" => None,
        id => {
            Some(match repository.get_project(id)? {
                // A worktree follows its main project.
                Some(project) => {
                    crate::autopilot::main_project_of(&project).unwrap_or_else(|| id.to_string())
                }
                // A removed project's list can still be read and taken back.
                None if !rules::load(&state.paths, id).is_empty() => id.to_string(),
                None => return Err(DomainStateError::not_found("There is no such project.")),
            })
        }
    };
    if text(params, "op") == "forget" {
        let project = named
            .as_deref()
            .ok_or_else(|| DomainStateError::bad_request("Name the project: --project-id <id>."))?;
        let number = params
            .get("number")
            .and_then(Value::as_u64)
            .map(|number| number as usize);
        rules::forget(&state.paths, project, number).map_err(DomainStateError::bad_request)?;
    }
    let projects = match named {
        Some(project) => vec![project],
        None => rules::projects(&state.paths),
    };
    let projects = projects
        .into_iter()
        .map(|id| {
            let name = repository
                .get_project(&id)
                .ok()
                .flatten()
                .and_then(|project| {
                    project
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            json!({
                "projectId": id,
                "name": name.unwrap_or_else(|| "A removed project".to_string()),
                "allowed": rules::load(&state.paths, &id),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({ "projects": projects }))
}
