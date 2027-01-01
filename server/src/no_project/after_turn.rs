//! A chat that goes to a project of this computer when its agent is done talking:
//! `/api/moveSessionToProject` with `afterTurn: true`, which is how `ghostex projects open` takes
//! the chat it runs in along (a move stops the agent, and the agent is the one asking). The move
//! itself is move_chat.rs. One that is refused then says so on a card above the chat box.
//!
//! SEE-ALSO: project_chat/ (who asks), session_chat_notice/watchdog_store.rs (the card),
//! session_chat_agent_restart.rs (its buttons).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ghostex_gx_chat_core::extras::chat_move::STILL_WORKING;
use ghostex_gx_chat_core::transcript::internal_wake::GO_ON_IN_PROJECT;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::agents::FIRST_PROMPT_TITLE_KEY;
use crate::domain::{DomainRepository, DomainStateError};
use crate::joined_chat::switch::{is_working, stop_for_move, AGENT_WORKING};
use crate::security::Principal;
use crate::server::{
    internal_rpc, queue_session_chat_prompt, republish_session_chat,
    schedule_presentation_session_delta, AppState,
};
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeAction,
    SessionChatTerminalNoticeActionKind, SessionChatTerminalNoticeSeverity,
    SessionChatTerminalNoticeSource,
};
use crate::storage::open_gxserver_database;

/// The runtime mark on a chat that is about to go to a project.
pub(crate) const GOES_TO_KEY: &str = "goesTo";

/// The card's buttons, answered as `restartAgent` with these ids.
pub(crate) const ACTION_MOVE: &str = "moveChatToItsProject";
pub(crate) const ACTION_STAY: &str = "leaveChatHere";

/// How long after the turn's end the move is tried: the agent's last words reach its transcript a
/// moment after the hook, and it can look busy for a while longer.
const TRIES: [Duration; 4] = [
    Duration::from_millis(1_500),
    Duration::from_secs(3),
    Duration::from_secs(6),
    Duration::from_secs(12),
];

const ONLY_ITS_OWN: &str = "An agent can only take its own chat to a project.";

type Key = (String, String);

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct GoesTo {
    /// The chat this is about, so a copy of its settings (a fork) goes nowhere.
    session_id: String,
    project_id: String,
    /// What the user asked for beyond getting the project, which the agent goes on with there.
    #[serde(skip_serializing_if = "Option::is_none")]
    then: Option<String>,
}

/// Why the chat is still where it was.
#[derive(Clone)]
struct Stayed {
    project: String,
    why: String,
    /// A background job of the agent's runs, which a move ends.
    job: bool,
    at: String,
}

fn stayed() -> &'static Mutex<HashMap<Key, Stayed>> {
    static STAYED: OnceLock<Mutex<HashMap<Key, Stayed>>> = OnceLock::new();
    STAYED.get_or_init(Default::default)
}

fn goes_to(session: &Value) -> Option<GoesTo> {
    let mark = session.pointer(&format!("/runtimeSettings/{GOES_TO_KEY}"))?;
    let goes_to: GoesTo = serde_json::from_value(mark.clone()).ok()?;
    (session["sessionId"].as_str() == Some(&goes_to.session_id)).then_some(goes_to)
}

fn key_of(session: &Value) -> Key {
    let id = |key: &str| session[key].as_str().unwrap_or_default().to_string();
    (id("projectId"), id("sessionId"))
}

/// CDXC:AddProject 2026-12-25 WHY:
/// `then` reaches the chat's agent as Ghostex's own words, without the "Message from another agent" label, so an agent may send it to its own chat only. The user's own devices may send any chat.
pub(super) fn refusal(caller: &Principal, params: &Map<String, Value>) -> Option<&'static str> {
    let after_turn = params.get("afterTurn").and_then(Value::as_bool) == Some(true);
    if !(after_turn || params.contains_key("then")) || caller.is_users_own_caller() {
        return None;
    }
    let names = |key: &str, id: &str| params.get(key).and_then(Value::as_str) == Some(id);
    let own = matches!(caller, Principal::Session { project_id, session_id, .. }
        if names("projectId", project_id) && names("sessionId", session_id));
    (!own).then_some(ONLY_ITS_OWN)
}

/// An agent may take along only a chat that was started to get a project (project_chat/) and has
/// none yet.
pub(super) fn may_take_itself(project: &Value, session: &Value) -> Result<(), DomainStateError> {
    let message = match crate::project_chat::is_project_chat(session) {
        true if super::is_no_project_project(project) => return Ok(()),
        true => "This chat has its project. The user moves it to another one with Move to Project.",
        false => "Only a chat the user started with Ask an agent goes to a project by itself. The user moves this one with Move to Project.",
    };
    Err(DomainStateError {
        code: "forbidden",
        message: message.to_string(),
    })
}

/// The chat is somewhere else now, so nothing is left to say about a move that failed.
pub(super) fn has_moved(project_id: &str, session_id: &str) {
    if let Ok(mut stayed) = stayed().lock() {
        stayed.remove(&(project_id.to_string(), session_id.to_string()));
    }
}

fn internal(error: impl ToString) -> DomainStateError {
    DomainStateError::corrupt_state(format!("The chat was not saved: {}", error.to_string()))
}

/// BLOCKING. Only the mark, and the name that comes with it, is written, onto the row as it is now.
fn mark(
    state: &AppState,
    session: &Value,
    goes_to: Option<&GoesTo>,
) -> Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(internal)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let mut runtime = Map::new();
    let mut members = vec![GOES_TO_KEY];
    if let Some(goes_to) = goes_to {
        runtime.insert(GOES_TO_KEY.to_string(), json!(goes_to));
        // The project it was started to get is known now.
        if crate::project_chat::is_project_chat(session) {
            let target = repository.get_project(&goes_to.project_id)?;
            if let Some(name) = target.as_ref().and_then(|target| target["name"].as_str()) {
                let name = crate::project_chat::named_after(name);
                runtime.insert(FIRST_PROMPT_TITLE_KEY.to_string(), json!(name));
                members.push(FIRST_PROMPT_TITLE_KEY);
            }
        }
    }
    crate::accounts::endpoint::update_session_members(&repository, session, &runtime, &members)?;
    let (project_id, session_id) = key_of(session);
    schedule_presentation_session_delta(state, &db, &repository, &project_id, &session_id)
}

/// BLOCKING. The chat goes to `target` when its agent's turn ends.
pub(super) fn goes_after_turn(
    state: &AppState,
    session: &Value,
    target: &str,
    then: Option<&str>,
) -> Result<Value, DomainStateError> {
    let then = then.map(str::trim).filter(|then| !then.is_empty());
    let goes_to = GoesTo {
        session_id: key_of(session).1,
        project_id: target.to_string(),
        then: then.map(str::to_string),
    };
    mark(state, session, Some(&goes_to))?;
    Ok(json!({ "moves": "afterTurn", "projectId": target }))
}

/// Called beside the other turn-end observers.
pub(crate) fn observe_turn_end(state: &AppState, result: &Value) {
    let Some(session) = result.get("session") else {
        return;
    };
    if goes_to(session).is_none() || !crate::session_status::result_ended_turn(result) {
        return;
    }
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(go(Arc::new(state.clone()), key_of(session)));
    }
}

/// The chats whose move a stop of gxserver cut off go on with it.
pub(crate) fn resume_moves(state: Arc<AppState>) {
    tokio::spawn(async move {
        let worker = state.clone();
        let waiting = tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&worker.paths).ok()?;
            let repository = DomainRepository::new(&db, &worker.metadata.server_id);
            let marked = repository.list_sessions_with_runtime_object(GOES_TO_KEY);
            let marked = marked.ok()?.into_iter();
            Some(marked.filter(|session| goes_to(session).is_some()))
        });
        for session in waiting.await.ok().flatten().into_iter().flatten() {
            tokio::spawn(go(state.clone(), key_of(&session)));
        }
    });
}

enum Tried {
    /// It moved, or it is not to move any more.
    Done,
    /// The agent is at work.
    Busy,
    Refused(Stayed),
}

async fn go(state: Arc<AppState>, key: Key) {
    for wait in TRIES {
        tokio::time::sleep(wait).await;
        match move_now(&state, &key, false).await {
            Tried::Done => return,
            Tried::Busy => {}
            Tried::Refused(why) => return say(&state, &key, Some(why)),
        }
    }
    // The user wrote again, and the end of that turn comes here too.
}

/// Puts the card up, or takes it away.
fn say(state: &AppState, key: &Key, card: Option<Stayed>) {
    if let Ok(mut stayed) = stayed().lock() {
        match card {
            Some(card) => stayed.insert(key.clone(), card),
            None => stayed.remove(key),
        };
    }
    republish_session_chat(state, &key.0, &key.1);
}

/// `ends_job`: the user said that the background job may end.
async fn move_now(state: &Arc<AppState>, key: &Key, ends_job: bool) -> Tried {
    let (worker, ids) = (state.clone(), key.clone());
    let read = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&worker.paths).ok()?;
        let repository = DomainRepository::new(&db, &worker.metadata.server_id);
        let session = repository.get_session(&ids.0, &ids.1).ok()??;
        let goes_to = goes_to(&session)?;
        let target = repository.get_project(&goes_to.project_id).ok().flatten();
        let name = target.as_ref().and_then(|target| target["name"].as_str());
        let name = name.unwrap_or("the project").to_string();
        Some((session, goes_to, name))
    });
    let Some((session, goes_to, project)) = read.await.ok().flatten() else {
        say(state, key, None);
        return Tried::Done;
    };
    let refused = |why: String, job: bool| {
        Tried::Refused(Stayed {
            project: project.clone(),
            why,
            job,
            at: chrono::Utc::now().to_rfc3339(),
        })
    };
    if is_working(&session).await {
        return Tried::Busy;
    }
    if !ends_job {
        match stop_for_move(state, &session, false).await {
            Ok(()) => {}
            Err(error) if error.message == STILL_WORKING => return Tried::Busy,
            Err(error) => return refused(error.message, error.code == AGENT_WORKING),
        }
    }
    let params = json!({
        "projectId": key.0,
        "sessionId": key.1,
        "targetProjectId": goes_to.project_id,
        "stopWorking": ends_job,
    });
    let moved = match internal_rpc(state, "/api/moveSessionToProject", params).await {
        Ok(moved) => moved,
        Err(why) => return refused(why, false),
    };
    if let Some(then) = goes_to.then {
        let (project_id, session_id) = key_of(&moved["session"]);
        // Ghostex's own words and not a note: a chat hides the whole turn a note opens, and the
        // user waits for this answer.
        let then: Vec<&str> = then.split_whitespace().collect();
        let message = format!("{GO_ON_IN_PROJECT}{}", then.join(" "));
        let _ = queue_session_chat_prompt(state, &project_id, &session_id, &message, true);
    }
    Tried::Done
}

/// The card on a chat that stayed where it was.
pub(crate) fn stayed_card(project_id: &str, session_id: &str) -> Option<SessionChatTerminalNotice> {
    let key = (project_id.to_string(), session_id.to_string());
    let card = stayed().lock().ok()?.get(&key)?.clone();
    let why = card.why.trim().trim_end_matches('.');
    let (detail, again) = match card.job {
        true => (
            format!("{why}. Moving the chat to {} ends it.", card.project),
            "Move anyway",
        ),
        false => (
            format!("{why}. It was going to {}.", card.project),
            "Try again",
        ),
    };
    let action = |id: &str, label: &str| SessionChatTerminalNoticeAction {
        id: id.to_string(),
        label: label.to_string(),
        kind: SessionChatTerminalNoticeActionKind::RestartAgent,
        send: None,
    };
    let mut notice = SessionChatTerminalNotice::new(
        "chatStayed",
        SessionChatTerminalNoticeSeverity::Warning,
        SessionChatTerminalNoticeSource::Watchdog,
        "This chat didn't move",
    )
    .with_detail(detail)
    .with_actions(vec![
        action(ACTION_MOVE, again),
        action(ACTION_STAY, "Leave it here"),
    ])
    .with_input_blocking(false);
    notice.detected_at = card.at;
    // Leave it here closes it.
    notice.owns_dismiss = true;
    Some(notice)
}

/// A button of the card.
#[crate::one_copy]
pub(crate) async fn answer_stayed(
    state: &AppState,
    params: &Map<String, Value>,
    moves: bool,
) -> Result<(), DomainStateError> {
    let id = |key: &str| {
        let id = params.get(key).and_then(Value::as_str);
        id.map(str::to_string)
            .ok_or_else(|| DomainStateError::bad_request(format!("{key} is required.")))
    };
    let key = (id("projectId")?, id("sessionId")?);
    let state = Arc::new(state.clone());
    let Some(card) = stayed().lock().ok().and_then(|all| all.get(&key).cloned()) else {
        return Ok(());
    };
    if moves {
        // In a task of its own: the move is a whole request, and one inside another overflows a
        // worker's stack.
        let (mover, chat) = (state.clone(), key.clone());
        let moved = tokio::spawn(async move { move_now(&mover, &chat, card.job).await });
        return match moved.await.map_err(internal)? {
            Tried::Done => Ok(()),
            Tried::Busy => Err(DomainStateError {
                code: AGENT_WORKING,
                message: format!("{STILL_WORKING} The chat moves when it is done."),
            }),
            Tried::Refused(why) => {
                say(&state, &key, Some(why));
                Ok(())
            }
        };
    }
    let (worker, ids) = (state.clone(), key.clone());
    let unmarked = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&worker.paths).map_err(internal)?;
        let repository = DomainRepository::new(&db, &worker.metadata.server_id);
        match repository.get_session(&ids.0, &ids.1)? {
            Some(session) => mark(&worker, &session, None),
            None => Ok(()),
        }
    });
    unmarked.await.map_err(internal)??;
    say(&state, &key, None);
    Ok(())
}
