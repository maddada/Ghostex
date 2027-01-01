//! `/api/switchChatAgent { projectId, sessionId, agentId, agentModel?, agentEffort?, stopWorking? }`:
//! another agent takes over a chat that already has a conversation, in the same chat.
//!
//! CDXC:SessionChat 2026-12-23 DECISION:
//! User (Q2392, `when working`): one click switches an idle chat; while the agent is working the
//! person is asked first, so this refuses with `agentWorking` until `stopWorking` says they agreed.
//!
//! The order matters. Everything that can say no is asked first (the new agent is installed, the
//! chat can be read), then the old agent stops, its part is saved, and one write changes the row.
//! If the new agent then cannot start or is not signed in, the row goes back exactly as it was and
//! the old agent has the chat again: the saved part is a longer file nobody's record names.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use ghostex_gx_chat_core::extras::chat_move::STILL_WORKING;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::lead_in;
use super::leave::{self, Change};
use super::record::{JoinedChat, LeadIn, Part, PartStart, JOINED_CHAT_KEY};
use super::role::Role;
use crate::agents::{object_field, read_text_from_map};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{
    domain_error_response, internal_rpc, read_runtime_text, read_session_text, routed_json,
    AppState, RoutedResponse,
};
use crate::storage::{open_gxserver_database, GxserverDatabase};

/// The agent is in the middle of something and `stopWorking` was not given.
pub(crate) const AGENT_WORKING: &str = "agentWorking";
/// The caller tells the thread's coordinator about the change itself.
const COORDINATOR_TOLD: &str = "coordinatorTold";
/// What the line in the chat says instead of "Switched from Claude to Codex". Only gxserver's own.
const SWITCHED_BECAUSE: &str = "switchedBecause";
/// The new agent did not start; the chat is as it was.
pub(crate) const AGENT_NOT_STARTED: &str = "agentNotStarted";
/// The new agent is not signed in; the chat is as it was.
pub(crate) const AGENT_NOT_SIGNED_IN: &str = "agentNotSignedIn";

/// How long a stopped turn may take to end before its terminal is put to sleep anyway.
const STOP_WAIT: Duration = Duration::from_secs(15);
/// How long the new agent has to show it is up, or that it is signed out.
const START_WAIT: Duration = Duration::from_secs(20);

/// A chat's settings come from its own row and from gxserver (`fresh_row`), not from the request;
/// no client sends any.
pub(crate) fn read_request(body: &Value) -> Result<Map<String, Value>, DomainStateError> {
    let mut params = read_domain_rpc_params(body)?;
    params.remove("runtimeSettings");
    params.remove(SWITCHED_BECAUSE);
    Ok(params)
}

pub(crate) async fn handle_switch_chat_agent(
    state: Arc<AppState>,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    caller: &Principal,
) -> RoutedResponse {
    let params = match read_request(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let id = |key: &str| read_text_from_map(&params, key).unwrap_or_default();
    let key = (id("projectId"), id("sessionId"));
    if crate::chief::chief_key(&state.paths) == Some(key) && !crate::chief::may_change_chief(caller)
    {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "forbidden",
                message: "Only you can change Ghostex AI's agent.".to_string(),
            },
        );
    }
    match change_agent(&state, params).await {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// Gives the chat in `params` another agent.
pub(crate) async fn change_agent(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    // Nothing was said yet: the agent is just replaced, with no line (agents/drafts.rs).
    if has_no_conversation(state, &params).await {
        let mut params = params;
        params.remove("stopWorking");
        return internal_rpc(state, "/api/switchDraftAgent", Value::Object(params))
            .await
            .map_err(refuse);
    }
    // Its own task, so a client that goes away half way never leaves a chat between two agents.
    let state = state.clone();
    tokio::spawn(async move { switch(&state, params).await })
        .await
        .unwrap_or_else(|error| Err(DomainStateError::corrupt_state(error.to_string())))
}

/// The thread `key` goes on with `agent_id` and is told to carry on, for a pick on its usage limit
/// card (session_chat_send/answer_http.rs) or by itself (accounts/next_model.rs), on `model` and
/// `effort` when named, with `because` as the chat's line. Whether it did; nothing changed when not.
pub(crate) async fn carry_on_with(
    state: &Arc<AppState>,
    key: &(String, String),
    agent_id: &str,
    (model, effort): (&str, &str),
    because: Option<&str>,
) -> bool {
    let mut params = Map::new();
    params.insert("projectId".into(), json!(key.0));
    params.insert("sessionId".into(), json!(key.1));
    params.insert("agentId".into(), json!(agent_id));
    params.insert("stopWorking".into(), json!(true));
    params.insert(COORDINATOR_TOLD.into(), json!(true));
    for (name, value) in [
        ("agentModel", model),
        ("agentEffort", effort),
        (SWITCHED_BECAUSE, because.unwrap_or_default()),
    ] {
        if !value.is_empty() {
            params.insert(name.into(), json!(value));
        }
    }
    let model_named = !model.is_empty();
    let picked = params.clone();
    let Ok(changed) = change_agent(state, params).await else {
        return false;
    };
    // An agent that had this chat before goes on with the model it had.
    let new_here = changed.get("returned").and_then(Value::as_bool) != Some(true);
    let (worker, key) = (state.clone(), key.clone());
    blocking(move || {
        // With no model picked, a Terminal-based OpenCode or Neon Hub starts on its default.
        // A switch from the model picker sends its pick itself once the agent runs.
        let db = open(&worker)?;
        let repository = DomainRepository::new(&db, &worker.metadata.server_id);
        if let (true, Some(project), Some(session)) = (
            new_here && !model_named,
            repository.get_project(&key.0)?,
            repository.get_session(&key.0, &key.1)?,
        ) {
            crate::session_chat_opencode::queue_start_model(&db, &project, &session);
        }
        // OpenCode's and ZCode's terminal apps take their model as a line of the chat.
        if let (Some(project), Some(session)) = (
            repository.get_project(&key.0)?,
            repository.get_session(&key.0, &key.1)?,
        ) {
            if let Some(line) = crate::agents::session_agent_family_id(&project, &session)
                .filter(|_| !crate::acp::session_is_acp(&session))
                .and_then(|family| crate::coordinators::coordinator_model_line(&family, &picked))
            {
                crate::server::queue_session_chat_prompt(&worker, &key.0, &key.1, &line, false)?;
            }
        }
        crate::server::queue_session_chat_prompt(
            &worker,
            &key.0,
            &key.1,
            "Carry on where the last agent stopped.",
            false,
        )
    })
    .await
    .is_ok()
}

pub(super) fn refuse(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "invalidState",
        message: message.into(),
    }
}

async fn has_no_conversation(state: &Arc<AppState>, params: &Map<String, Value>) -> bool {
    let (worker, params) = (state.clone(), params.clone());
    blocking(move || {
        let db = open(&worker)?;
        let session = DomainRepository::new(&db, &worker.metadata.server_id).get_session(
            &required(&params, "projectId")?,
            &required(&params, "sessionId")?,
        )?;
        Ok(
            session
                .is_some_and(|session| crate::agents::session_has_no_conversation(&db, &session)),
        )
    })
    .await
    .unwrap_or(false)
}

/// Why this chat keeps its agent.
pub(crate) fn keeps_its_agent(db: &Connection, session: &Value) -> Option<&'static str> {
    if session.get("kind").and_then(Value::as_str) != Some("agent") {
        Some("Only an agent's chat can change its agent.")
    } else if crate::agentbox::is_agentbox_session(session)
        || session
            .pointer("/runtimeSettings/claudeCloud")
            .is_some_and(Value::is_object)
    {
        // Its conversation is in the box or on claude.ai, and this chat never shows it.
        Some("This chat runs in a box, so its agent stays.")
    } else if crate::side_chats::parent_of(session).is_some() {
        Some("A side chat keeps the agent of its chat.")
    } else if crate::gbots::is_api_chat(session) {
        Some("A chat an app opened with this GBot keeps its agent.")
    } else if Role::of(db, session).is_visiting_bot(session) {
        Some("This GBot's chat runs for another computer, so its agent stays.")
    } else if crate::flow_agent::is_flow_chat(session) {
        Some("The chat with Flow keeps its agent.")
    } else {
        None
    }
}

/// Why this chat can't go to another project or computer. The kinds of chat that are more than a
/// conversation stay: what is behind them (threads, a GBot's folder) is here.
pub(crate) fn kept_apart(db: &Connection, session: &Value) -> Option<&'static str> {
    keeps_its_agent(db, session).or_else(|| Role::of(db, session).stays())
}

/// Whether the chat may change its agent in place; its agents are published as `chatAgents`.
pub(crate) fn offered(db: &Connection, session: &Value) -> bool {
    keeps_its_agent(db, session).is_none()
        && crate::session_chat::resolve_session_chat_transcript_agent(
            crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
        )
        .is_some()
        && !matches!(
            read_session_text(session, "lifecycleState").as_deref(),
            Some("stopped")
        )
}

/// What an agent is called in this project.
pub(crate) fn agent_name(project: &Value, agent_id: &str) -> String {
    let config = crate::agents::resolve_project_agent_config(project, agent_id, None);
    read_text_from_map(&config, "name")
        .or_else(|| crate::sidebar_hud::default_agent_name(agent_id).map(str::to_string))
        .unwrap_or_else(|| agent_id.to_string())
}

struct Plan {
    project: Value,
    session: Value,
    from_id: String,
    from_name: String,
    to_id: String,
    to_name: String,
    to_family: String,
    /// The logo the line shows: the agent's own, or its family's.
    to_icon: String,
    running: bool,
}

pub(crate) fn open(state: &AppState) -> Result<GxserverDatabase, DomainStateError> {
    open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))
}

fn required(params: &Map<String, Value>, key: &str) -> Result<String, DomainStateError> {
    read_text_from_map(params, key)
        .ok_or_else(|| DomainStateError::bad_request(format!("switchChatAgent needs {key}.")))
}

fn plan(state: &AppState, params: &Map<String, Value>) -> Result<Plan, DomainStateError> {
    let (project_id, session_id) = (
        required(params, "projectId")?,
        required(params, "sessionId")?,
    );
    let to_id = required(params, "agentId")?;
    let db = open(state)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let project = repository
        .get_project(&project_id)?
        .ok_or_else(|| DomainStateError::not_found(format!("No project {project_id}.")))?;
    let session = repository
        .get_session(&project_id, &session_id)?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
    if let Some(reason) = keeps_its_agent(&db, &session) {
        return Err(refuse(reason));
    }
    if read_session_text(&session, "lifecycleState").as_deref() == Some("stopped") {
        return Err(refuse("Open this chat again first."));
    }
    crate::agents::retired::refuse_new_session(Some(&to_id))?;
    let config = crate::agents::resolve_project_agent_config(&project, &to_id, None);
    let to_family =
        crate::agents::resume_agent_family_id(Some(to_id.clone()), &config, &Map::new())
            .unwrap_or_else(|| to_id.clone());
    let to_name = agent_name(&project, &to_id);
    if crate::agents::chat_supported_base_agent_id(Some(&to_family)).is_none() {
        return Err(refuse(format!(
            "{to_name} has no chat view, so this chat can't move to it."
        )));
    }
    Role::of(&db, &session).check_agent(&project, &session, &to_id, Some(&to_family))?;
    let from_id = read_session_text(&session, "agentId")
        .or_else(|| read_runtime_text(&session, "launchAgentId"))
        .ok_or_else(|| refuse("This chat has no agent yet."))?;
    let to_icon = read_text_from_map(&config, "icon")
        .filter(|icon| !icon.contains([':', '/', '\\']))
        .or_else(|| {
            crate::sidebar_hud::default_sidebar_agent_identity(&to_id)
                .map(|(_, icon)| icon.to_string())
        })
        .unwrap_or_else(|| to_family.clone());
    let plan = Plan {
        from_name: agent_name(&project, &from_id),
        running: crate::presentation::effective_lifecycle_state(&session) == "running",
        project,
        session,
        from_id,
        to_id,
        to_name,
        to_icon,
        to_family,
    };
    // Asked before anything stops: a CLI that is not installed, an account that can't be used.
    fresh_row(&db, &plan.project, &plan.session, &plan.to_id, params)?;
    if !plan.from_id.eq_ignore_ascii_case(&plan.to_id) {
        crate::accounts::apart::leaving::refuse(&db, &plan.session)?;
    }
    Ok(plan)
}

/// The settings a new conversation of `agent_id` in `project` starts with, on `session`'s row.
/// `params` may name an `agentModel` and an `agentEffort`, and `runtimeSettings` the new
/// conversation keeps (its account).
pub(crate) fn fresh_row(
    db: &Connection,
    project: &Value,
    session: &Value,
    agent_id: &str,
    params: &Map<String, Value>,
) -> Result<(Map<String, Value>, Map<String, Value>), DomainStateError> {
    let (_, mut runtime) = split_runtime(session);
    let (_, launch) = split_launch(session);
    if let Some(kept) = params.get("runtimeSettings").and_then(Value::as_object) {
        runtime.extend(kept.clone());
    }
    let mut create = Map::new();
    create.insert("projectId".into(), json!(project.get("projectId")));
    create.insert("agentId".into(), json!(agent_id));
    create.insert("requireLaunchCommand".into(), json!(true));
    create.insert("draft".into(), json!(false));
    create.insert("runtimeSettings".into(), Value::Object(runtime));
    create.insert("launchSettings".into(), Value::Object(launch));
    for key in ["agentModel", "agentEffort"] {
        if let Some(value) = params.get(key).filter(|value| !value.is_null()) {
            create.insert(key.to_string(), value.clone());
        }
    }
    Role::of(db, session).prepare_launch(&mut create, project, session, agent_id);
    let resolved = crate::agents::create_agent_session_params_for_project(db, project, &create)?;
    let settings = |key: &str| {
        resolved
            .get(key)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let mut runtime = settings("runtimeSettings");
    // The chat keeps its name, also one whose source is not recorded (a thread's, from its
    // coordinator), which the launch above would mark as a stand-in.
    if session.pointer("/runtimeSettings/titleSource").is_none() {
        runtime.remove("titleSource");
    }
    // The first message is still ahead of the new agent, whatever the chat's own first one was.
    runtime.insert(
        "agentActivity".to_string(),
        crate::agents::default_activity(Some(agent_id), None),
    );
    // An agent with no conversation id yet must not pick up one this terminal had before.
    runtime.insert(
        crate::agents::CLAUDE_CONVERSATIONS_SET_ASIDE_AT.to_string(),
        json!(chrono::Utc::now().to_rfc3339()),
    );
    Ok((runtime, settings("launchSettings")))
}

fn split(
    settings: Map<String, Value>,
    owned: fn(&str) -> bool,
) -> (Map<String, Value>, Map<String, Value>) {
    settings.into_iter().partition(|(key, _)| owned(key))
}

/// The session's runtime settings: the agent's own, and the chat's.
pub(crate) fn split_runtime(session: &Value) -> (Map<String, Value>, Map<String, Value>) {
    split(
        object_field(session, "runtimeSettings"),
        crate::agents::agent_owns_runtime_key,
    )
}

pub(crate) fn split_launch(session: &Value) -> (Map<String, Value>, Map<String, Value>) {
    split(
        object_field(session, "launchSettings"),
        agent_owns_launch_key,
    )
}

fn agent_owns_launch_key(key: &str) -> bool {
    crate::agents::AGENT_OWNED_LAUNCH_KEYS.contains(&key)
}

/// Runtime settings that say how the agent stood when it left, which mean nothing when it returns.
const PASSING_KEYS: [&str; 16] = [
    "agentActivity",
    "accountSwitch",
    "accountSwitchAttempt",
    "accountSwitchQueued",
    "accountRecovery",
    // Stopping the agent for the switch sets it: kept, its next limit after it returns showed
    // neither a card nor moved it to another account.
    "accountRecoverySuppressed",
    crate::accounts::carry_on::RUNTIME_KEY,
    "quotaLimit",
    "sessionChatCompactingDetectedAt",
    "sessionChatFleetDetectedAt",
    "sessionChatMonitorDetectedAt",
    "backgroundWorkDetectedAt",
    "sessionChatSendFailure",
    "sessionChatPendingCodexRewind",
    "sessionChatAsyncQuestionIds",
    crate::session_chat_model_selection_alert::MODEL_SELECTION_FAILURE_KEY,
];

/// Where a row keeps the model its agent starts with, next to its launch settings.
const MODEL_KEYS: [&str; 4] = [
    crate::agent_model_pins::SESSION_PIN_KEY,
    "agentCommand",
    "accountBaseCommand",
    "accountCommand",
];

/// The agent that has the chat now, as it has to be to get it back.
pub(crate) fn part_of(session: &Value, agent_id: &str, turns: usize) -> Option<Part> {
    let agent_session_id = read_runtime_text(session, "agentSessionId")?;
    let (_, path) = super::current_transcript(session)?;
    let (mut runtime, _) = split_runtime(session);
    let (launch, _) = split_launch(session);
    for key in PASSING_KEYS {
        runtime.remove(key);
    }
    Some(Part {
        agent_id: agent_id.to_string(),
        agent_session_id,
        agent_session_path: path.to_string_lossy().into_owned(),
        turns,
        runtime_settings: runtime,
        launch_settings: launch,
    })
}

/// The row as the new agent's, not written yet.
struct NewRow {
    runtime: Map<String, Value>,
    launch: Map<String, Value>,
    /// The agent resumes the conversation it already had here.
    returning: bool,
    /// What the agent that leaves said last.
    last_words: Option<String>,
}

fn new_row(
    state: &AppState,
    db: &Connection,
    plan: &Plan,
    params: &Map<String, Value>,
) -> Result<NewRow, DomainStateError> {
    let session = &plan.session;
    let role = Role::of(db, session);
    let said_here = super::current_part(session);
    let nothing_said = said_here.as_ref().is_ok_and(|rows| rows.is_empty());
    let last_words = said_here
        .ok()
        .and_then(|rows| super::role::last_words(&rows));
    let mut joined = leave::save(
        state,
        session,
        &plan.from_id,
        Change::Agent {
            from: &last_name(plan, session, nothing_said),
            to: &plan.to_name,
            to_id: &plan.to_id,
            to_icon: &plan.to_icon,
            because: params.get(SWITCHED_BECAUSE).and_then(Value::as_str),
        },
    )?;
    let returning = joined
        .part(&plan.to_id)
        .filter(|part| std::path::Path::new(&part.agent_session_path).is_file())
        .cloned();
    let project_path = read_session_text(session, "cwd")
        .or_else(|| read_session_text(&plan.project, "path"))
        .map(PathBuf::from);
    let handover = leave::write_handover(
        &state.paths.app_data_dir,
        session,
        &mut joined,
        project_path.as_deref(),
        returning.as_ref().map(|part| part.turns),
    )?;
    let title = read_session_text(session, "title").unwrap_or_default();
    let said = handover.map(|handover| match returning {
        Some(_) => lead_in::for_returning_agent(&title, &plan.from_name, &handover.recent),
        None => lead_in::for_new_agent(
            &title,
            &plan.from_name,
            &handover.recent,
            handover.whole.as_deref(),
        ),
    });
    if !nothing_said {
        joined
            .parts
            .retain(|part| !part.agent_id.eq_ignore_ascii_case(&plan.from_id));
        joined
            .parts
            .extend(part_of(session, &plan.from_id, joined.turns));
    }
    let (mut runtime, launch) = match &returning {
        Some(part) => {
            joined.start = Some(PartStart {
                path: part.agent_session_path.clone(),
                offset: std::fs::metadata(&part.agent_session_path)
                    .map(|meta| meta.len())
                    .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?,
            });
            let (_, mut runtime) = split_runtime(session);
            let (_, mut launch) = split_launch(session);
            runtime.extend(part.runtime_settings.clone());
            launch.extend(part.launch_settings.clone());
            // It had a model of its own here; one picked now replaces it. A GBot allowed less since
            // then starts by what it is allowed now.
            if params.get("agentModel").is_some_and(Value::is_string)
                || role.allowed_less_than(&part.launch_settings, session, &plan.to_family)
            {
                let mut picked = params.clone();
                let account: Map<String, Value> = part
                    .runtime_settings
                    .iter()
                    .filter(|(key, value)| {
                        super::place::ACCOUNT_KEYS.contains(&key.as_str())
                            && !MODEL_KEYS.contains(&key.as_str())
                            && !value.is_null()
                    })
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
                picked.insert("runtimeSettings".into(), Value::Object(account));
                let (fresh, fresh_launch) =
                    fresh_row(db, &plan.project, session, &plan.to_id, &picked)?;
                for key in MODEL_KEYS {
                    match fresh.get(key) {
                        Some(value) => runtime.insert(key.to_string(), value.clone()),
                        None => runtime.remove(key),
                    };
                }
                launch = fresh_launch;
                // CDXC:SessionChat 2026-12-24 WHY:
                // A new launch is queued to run at the next start, and a queued launch goes before the resume: going back to an agent with a model picked started an empty conversation that was told it had this chat before.
                if let Some(Value::Object(relevant)) = launch.get_mut("runtimeRelevant") {
                    relevant.insert("queueProviderStartupText".into(), json!(false));
                }
            }
            runtime.insert("agentSessionId".into(), json!(part.agent_session_id));
            runtime.insert("agentSessionPath".into(), json!(part.agent_session_path));
            runtime.insert(
                "agentActivity".into(),
                crate::agents::default_activity(Some(&plan.to_id), None),
            );
            (runtime, launch)
        }
        None => fresh_row(db, &plan.project, session, &plan.to_id, params)?,
    };
    let next = json!({
        "agentId": plan.to_id,
        "runtimeSettings": runtime,
        "launchSettings": launch,
    });
    let told = role.told(
        state,
        db,
        &plan.project,
        session,
        &super::role::NewAgent {
            family: &plan.to_family,
            session: &next,
            returning: returning.is_some(),
        },
        &joined,
    )?;
    joined.lead_in = lead_in::with_role(told, said).map(|text| LeadIn {
        text,
        sent_at: None,
    });
    // Nobody said anything yet: there is nothing to keep and no change to point out.
    if !(nothing_said && joined.last_agent_id.is_empty()) {
        joined.write_to(&mut runtime);
    }
    Ok(NewRow {
        runtime,
        launch,
        returning: returning.is_some(),
        last_words,
    })
}

/// Who the line says the chat came from: the agent that said the last of it, which is not the
/// current one when that one never answered.
fn last_name(plan: &Plan, session: &Value, nothing_said: bool) -> String {
    JoinedChat::of_session(session)
        .filter(|joined| {
            nothing_said
                && super::dividers::is_switch(&joined.divider)
                && !joined.last_agent_id.is_empty()
        })
        .map(|joined| agent_name(&plan.project, &joined.last_agent_id))
        .unwrap_or_else(|| plan.from_name.clone())
}

/// `now` with the agent's own settings, and the chat's record, taken from `wanted`.
fn with_settings(
    now: Map<String, Value>,
    wanted: Map<String, Value>,
    owned: fn(&str) -> bool,
) -> Map<String, Value> {
    let mut merged: Map<String, Value> = now
        .into_iter()
        .filter(|(key, _)| !owned(key) && key != JOINED_CHAT_KEY)
        .collect();
    for (key, value) in wanted {
        if owned(&key) || key == JOINED_CHAT_KEY || !merged.contains_key(&key) {
            merged.insert(key, value);
        }
    }
    merged
}

pub(crate) fn with_runtime(
    now: Map<String, Value>,
    wanted: Map<String, Value>,
) -> Map<String, Value> {
    with_settings(now, wanted, crate::agents::agent_owns_runtime_key)
}

pub(crate) fn with_launch(
    now: Map<String, Value>,
    wanted: Map<String, Value>,
) -> Map<String, Value> {
    with_settings(now, wanted, agent_owns_launch_key)
}

fn write_row(
    state: &AppState,
    db: &Connection,
    session: &Value,
    agent_id: &str,
    runtime: Map<String, Value>,
    launch: Map<String, Value>,
) -> Result<(), DomainStateError> {
    let repository = DomainRepository::new(db, &state.metadata.server_id);
    let id = |key: &str| read_session_text(session, key).unwrap_or_default();
    let (project_id, session_id) = (id("projectId"), id("sessionId"));
    // Only the keys the switch owns are replaced on the row as it is now: a rename, a pin or a
    // queued message that landed meanwhile stays.
    let current = repository
        .get_session(&project_id, &session_id)?
        .ok_or_else(|| DomainStateError::not_found("That chat no longer exists."))?;
    let mut update = Map::new();
    update.insert("projectId".into(), json!(project_id));
    update.insert("sessionId".into(), json!(session_id));
    update.insert("agentId".into(), json!(agent_id));
    update.insert(
        "runtimeSettings".into(),
        Value::Object(with_runtime(
            object_field(&current, "runtimeSettings"),
            runtime,
        )),
    );
    update.insert(
        "launchSettings".into(),
        Value::Object(with_launch(
            object_field(&current, "launchSettings"),
            launch,
        )),
    );
    let updated = repository.update_session(&update)?;
    if let (Some(from), Some(to)) = (
        JoinedChat::notes_key(&current),
        read_runtime_text(&updated, "agentSessionId"),
    ) {
        repository.rekey_session_agent_note(&from, &to)?;
        repository.rekey_stashed_prompt_agent_sessions(&from, &to)?;
    }
    crate::session_chat_model_selection::discard_for_agent_switch(db, &project_id, &session_id);
    crate::session_chat_options::forget_session_chat_options(state, &project_id, &session_id);
    crate::server::schedule_presentation_session_delta(
        state,
        db,
        &repository,
        &project_id,
        &session_id,
    )
}

pub(crate) async fn lifecycle(
    state: &Arc<AppState>,
    path: &str,
    project_id: &str,
    session_id: &str,
) -> Result<Value, String> {
    internal_rpc(
        state,
        path,
        json!({ "projectId": project_id, "sessionId": session_id, "reason": "switchChatAgent" }),
    )
    .await
}

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, DomainStateError> + Send + 'static,
) -> Result<T, DomainStateError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?
}

/// Whether the agent is in the middle of something a switch would end.
pub(crate) async fn is_working(session: &Value) -> bool {
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return false;
    }
    crate::presentation::presentation_activity(session, &crate::presentation::now_iso())
        == "working"
        || crate::session_chat_queue_runtime::agent_is_busy(session).await
}

/// What a move would end in this chat, in words for the question the apps ask first; `None` when
/// its agent is idle and left nothing running.
///
/// CDXC:SessionChat 2026-12-25 DECISION:
/// The background jobs of an agent whose turn is over end with it, and a move in 14.2.0 ended them
/// without a word. Asked for (W1015): "the same question the app already asks before moving a
/// working chat, naming the job … No new kind of dialog". So it is the same refusal
/// ([`AGENT_WORKING`]), and apps from before this ask their usual question for it.
/// SEE-ALSO: packages/gx-chat-core/src/extras/chat_move.rs (`working_words`).
pub(crate) async fn work_a_move_ends(state: &Arc<AppState>, session: &Value) -> Option<String> {
    if is_working(session).await {
        return Some(STILL_WORKING.to_string());
    }
    // What Ghostex keeps running for it (kept_commands/), also while it sleeps.
    let mut jobs: Vec<String> = match (
        read_session_text(session, "projectId"),
        read_session_text(session, "sessionId"),
    ) {
        (Some(project_id), Some(session_id)) => {
            crate::kept_commands::tasks_of(&project_id, &session_id)
                .iter()
                .filter_map(|task| task["title"].as_str().map(str::to_string))
                .collect()
        }
        _ => Vec::new(),
    };
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return jobs_still_running(&jobs);
    }
    let (worker, session) = (state.clone(), session.clone());
    tokio::task::spawn_blocking(move || {
        jobs.extend(
            match crate::session_chat_composer::session_chat_composer_agent_id(&session).as_deref()
            {
                Some("claude" | "openclaude") => {
                    crate::session_chat_claude_fleet::read_claude_background_tasks(
                        &session,
                        u64::MAX,
                    )
                    .unwrap_or_default()
                }
                Some("codex") => {
                    crate::session_details::read_codex_running_background_tasks(&session)
                }
                _ => Vec::new(),
            }
            .into_iter()
            .map(|job| job.title.split_whitespace().collect::<Vec<_>>().join(" ")),
        );
        jobs_still_running(&jobs).or_else(|| {
            // Work that has no name to give: a background subagent, another agent's job.
            crate::session_details::session_has_running_background_work(
                &worker,
                &read_session_text(&session, "projectId")?,
                &read_session_text(&session, "sessionId")?,
                &session,
            )
            .then(|| "A background job is still running.".to_string())
        })
    })
    .await
    .ok()
    .flatten()
}

/// "A background job is still running: Build the app."
fn jobs_still_running(jobs: &[String]) -> Option<String> {
    const NAME_MAX_CHARS: usize = 60;
    let short = |name: &String| match name.char_indices().nth(NAME_MAX_CHARS) {
        Some((end, _)) => format!("{}\u{2026}", name[..end].trim_end()),
        None => name.clone(),
    };
    match jobs {
        [] => None,
        [only] => Some(format!(
            "A background job is still running: {}.",
            short(only)
        )),
        [first, second] => Some(format!(
            "2 background jobs are still running: {} and {}.",
            short(first),
            short(second)
        )),
        [first, rest @ ..] => Some(format!(
            "{} background jobs are still running: {} and {} more.",
            jobs.len(),
            short(first),
            rest.len()
        )),
    }
}

/// Before a chat moves: stops its turn when `may_stop` says its person agreed, and otherwise
/// refuses while a move would end anything.
pub(crate) async fn stop_for_move(
    state: &Arc<AppState>,
    session: &Value,
    may_stop: bool,
) -> Result<(), DomainStateError> {
    if !may_stop {
        return match work_a_move_ends(state, session).await {
            Some(message) => Err(DomainStateError {
                code: AGENT_WORKING,
                message,
            }),
            None => Ok(()),
        };
    }
    if is_working(session).await {
        if let (Some(project_id), Some(session_id)) = (
            read_session_text(session, "projectId"),
            read_session_text(session, "sessionId"),
        ) {
            stop_turn(state, &project_id, &session_id).await;
        }
    }
    if let (Some(project_id), Some(session_id)) = (
        read_session_text(session, "projectId"),
        read_session_text(session, "sessionId"),
    ) {
        crate::kept_commands::stop_for_move(state, &project_id, &session_id).await?;
    }
    Ok(())
}

/// Stops the running turn and waits for it to end, so its last words reach the transcript.
pub(crate) async fn stop_turn(state: &Arc<AppState>, project_id: &str, session_id: &str) {
    let _ = lifecycle(state, "/api/interruptSessionChat", project_id, session_id).await;
    let started = Instant::now();
    while started.elapsed() < STOP_WAIT {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let (worker, project, session) = (
            state.clone(),
            project_id.to_string(),
            session_id.to_string(),
        );
        let row = blocking(move || {
            let db = open(&worker)?;
            DomainRepository::new(&db, &worker.metadata.server_id).get_session(&project, &session)
        })
        .await;
        match row {
            Ok(Some(row)) if is_working(&row).await => {}
            _ => return,
        }
    }
}

#[crate::one_copy]
async fn switch(
    state: &Arc<AppState>,
    params: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_id = required(&params, "projectId")?;
    let session_id = required(&params, "sessionId")?;
    // Sends wait for this lock and are held for the new agent; hooks and screens the old agent
    // still reports are left out while the guard is up (agents/draft_switch.rs).
    let _sends_wait = crate::acp::channel::session_switch_lock(&project_id, &session_id)
        .lock_owned()
        .await;
    crate::session_chat_send_wake::wake_is_over(&project_id, &session_id).await?;
    let _guard = crate::agents::DraftAgentSwitch::begin(&project_id, &session_id)?;
    let (worker, wanted) = (state.clone(), params.clone());
    let mut plan = blocking(move || plan(&worker, &wanted)).await?;
    if plan.from_id.eq_ignore_ascii_case(&plan.to_id) {
        return Ok(json!({ "switched": false, "agentId": plan.to_id }));
    }
    // No agent can start without the chat's folder: the one it has stays, and is not stopped first.
    let (worker, session) = (state.clone(), plan.session.clone());
    if let Some(folder) = blocking(move || folder_away(&worker, &session)).await? {
        return Err(DomainStateError {
            code: AGENT_NOT_STARTED,
            message: format!(
                "This chat's folder can't be reached: {folder}. Switch again once it's back. This chat is still on {}, and nothing was lost.",
                plan.from_name
            ),
        });
    }
    let mut stopped = false;
    if is_working(&plan.session).await {
        if params.get("stopWorking").and_then(Value::as_bool) != Some(true) {
            return Err(DomainStateError {
                code: AGENT_WORKING,
                message: format!("{} is still working.", plan.from_name),
            });
        }
        stop_turn(state, &project_id, &session_id).await;
        stopped = true;
    }
    if plan.running {
        lifecycle(state, "/api/sleepSession", &project_id, &session_id)
            .await
            .map_err(|error| refuse(format!("{} could not be stopped: {error}", plan.from_name)))?;
    }

    let worker = state.clone();
    let wanted = params.clone();
    let prepared = blocking(move || {
        let db = open(&worker)?;
        // The row as the stopped agent left it.
        if let Some(session) = DomainRepository::new(&db, &worker.metadata.server_id).get_session(
            &read_session_text(&plan.session, "projectId").unwrap_or_default(),
            &read_session_text(&plan.session, "sessionId").unwrap_or_default(),
        )? {
            plan.session = session;
        }
        let row = new_row(&worker, &db, &plan, &wanted).and_then(|row| {
            write_row(
                &worker,
                &db,
                &plan.session,
                &plan.to_id,
                row.runtime,
                row.launch,
            )?;
            // A Cloud Box signs in the agent it was started with (cloud_boxes/box_mode/logins.rs).
            crate::cloud_boxes::box_mode::logins::sign_in_another_agent(
                &plan.to_family,
                read_session_text(&plan.session, "cwd").as_deref(),
            );
            Ok((row.returning, row.last_words))
        });
        Ok((plan, row))
    })
    .await?;
    let (plan, row) = prepared;
    let (returning, last_words) = match row {
        Ok(row) => row,
        Err(error) => {
            give_back(state, &plan, &project_id, &session_id, false).await;
            return Err(error);
        }
    };

    let start = if returning {
        "/api/wakeSession"
    } else {
        "/api/startSessionProvider"
    };
    let started = match lifecycle(state, start, &project_id, &session_id).await {
        Ok(_) => {
            // Read after the start, which may have changed how the agent runs.
            let (worker, project, session) =
                (state.clone(), project_id.clone(), session_id.clone());
            let native = blocking(move || {
                let db = open(&worker)?;
                let row = DomainRepository::new(&db, &worker.metadata.server_id)
                    .get_session(&project, &session)?;
                Ok(row
                    .filter(crate::acp::session_is_acp)
                    .and_then(|row| read_runtime_text(&row, crate::acp::SESSION_ACP_FAMILY_KEY)))
            })
            .await
            .unwrap_or(None);
            watch_start(
                state,
                &project_id,
                &session_id,
                &plan.to_family,
                native.as_deref(),
            )
            .await
        }
        Err(error) => Start::Failed(error),
    };
    let (code, message) = match started {
        Start::Up => {
            let (worker, params) = (state.clone(), params.clone());
            let (to_id, to_name) = (plan.to_id.clone(), plan.to_name.clone());
            let (pid, sid) = (project_id.clone(), session_id.clone());
            let _ = blocking(move || {
                let db = open(&worker)?;
                let role = Role::of(&db, &plan.session);
                role.follow(
                    &worker,
                    &plan.session,
                    &plan.to_id,
                    &plan.to_family,
                    &params,
                );
                role.settle_thread(
                    &db,
                    &plan.session,
                    &plan.from_name,
                    &plan.to_name,
                    stopped,
                    last_words,
                    params.contains_key(COORDINATOR_TOLD),
                );
                crate::session_chat_send_failure::clear_send_failure(&worker, &pid, &sid);
                crate::session_chat_wake_recovery::recover_wake_failed_prompts_on_session_ready_with_db(
                    &worker, &db, &pid, &sid,
                );
                Ok(())
            })
            .await;
            crate::session_chat_queue_runtime::kick_session_chat_queue();
            return Ok(json!({
                "switched": true,
                "agentId": to_id,
                "agentName": to_name,
                "returned": returning,
            }));
        }
        Start::SignedOut => (
            AGENT_NOT_SIGNED_IN,
            format!(
                "You are not signed in to {}. This chat is still on {}, and nothing was lost.",
                plan.to_name, plan.from_name
            ),
        ),
        Start::Failed(error) => {
            log_failure(state, &plan, &error);
            (
                AGENT_NOT_STARTED,
                format!(
                    "{} did not start. This chat is still on {}, and nothing was lost.",
                    plan.to_name, plan.from_name
                ),
            )
        }
    };
    let _ = lifecycle(state, "/api/sleepSession", &project_id, &session_id).await;
    give_back(state, &plan, &project_id, &session_id, true).await;
    Err(DomainStateError { code, message })
}

/// The chat's folder when it is not there, as on a drive that isn't connected. None for a chat of
/// a removed worktree, which starts in its project's folder.
fn folder_away(state: &AppState, session: &Value) -> Result<Option<String>, DomainStateError> {
    let Some(folder) =
        read_session_text(session, "cwd").filter(|folder| !std::path::Path::new(folder).is_dir())
    else {
        return Ok(None);
    };
    let db = open(state)?;
    let project = DomainRepository::new(&db, &state.metadata.server_id)
        .get_project(&read_session_text(session, "projectId").unwrap_or_default())?
        .unwrap_or_default();
    let moves =
        crate::worktree_sessions::plan_removed_worktree_move(session, &project, "").is_some();
    Ok((!moves).then_some(folder))
}

fn log_failure(state: &AppState, plan: &Plan, error: &str) {
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: "chatAgentSwitchFailed".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error.to_string()),
        details: Some(json!({
            "from": plan.from_id,
            "to": plan.to_id,
            "sessionId": plan.session.get("sessionId"),
        })),
    });
}

/// Puts the chat back on the agent it had, running again when it was running.
async fn give_back(
    state: &Arc<AppState>,
    plan: &Plan,
    project_id: &str,
    session_id: &str,
    rewritten: bool,
) {
    if rewritten {
        let (worker, session, agent_id) =
            (state.clone(), plan.session.clone(), plan.from_id.clone());
        let _ = blocking(move || {
            let db = open(&worker)?;
            write_row(
                &worker,
                &db,
                &session,
                &agent_id,
                object_field(&session, "runtimeSettings"),
                object_field(&session, "launchSettings"),
            )
        })
        .await;
    }
    // The other agent's failed start is told in the answer, so its own notice leaves the chat.
    crate::acp::startup_error::clear(project_id, session_id);
    if plan.running {
        let _ = lifecycle(state, "/api/wakeSession", project_id, session_id).await;
    }
    if let Ok(mut cache) = state.session_chat_option_cache.lock() {
        cache.remove(&crate::server::session_observer_key(project_id, session_id));
    }
    crate::session_chat_options::schedule_session_chat_option_redetect(
        state,
        project_id,
        session_id,
        crate::session_chat_follower::session_chat_agent_for_session(&plan.session).as_deref(),
    );
}

enum Start {
    Up,
    SignedOut,
    Failed(String),
}

/// Watches the new agent come up: its Native host connected or its input box shown means it is
/// there, its own signed-out notice means it can't answer. One that shows neither in time counts
/// as up: a slow start is not a failure, and the chat says what it is waiting for.
async fn watch_start(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    family: &str,
    native: Option<&str>,
) -> Start {
    use crate::acp::startup_error;
    let failed = || {
        startup_error::get(project_id, session_id).map(|error| {
            if error.is_auth {
                Start::SignedOut
            } else {
                Start::Failed(error.message)
            }
        })
    };
    let started = Instant::now();
    let mut up_since: Option<Instant> = None;
    while started.elapsed() < START_WAIT {
        tokio::time::sleep(Duration::from_millis(500)).await;
        // A Native host reports a start that failed, and opens its channel once it is ready, which
        // ends the wait for its launch. Until then a channel is the old agent's, whose host may
        // look in once more while it ends.
        if let Some(native) = native {
            if let Some(failed) = failed() {
                return failed;
            }
            if startup_error::launched_ago(project_id, session_id).is_none()
                && crate::acp::channel::live(project_id, session_id, "send")
                    .is_some_and(|channel| channel.agent.strip_prefix("acp:") == Some(native))
            {
                // A returning Codex opens its old conversation only when asked to (`open` in
                // acp/driver_codex/). One that can't has reported why by the time it answers.
                if crate::acp::channel::live(project_id, session_id, "open").is_none()
                    || crate::acp::channel::request(
                        project_id,
                        session_id,
                        "open",
                        json!({}),
                        START_WAIT,
                    )
                    .await
                    .is_ok()
                {
                    return Start::Up;
                }
            }
            continue;
        }
        let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
        let (project, session, agent) = (
            project_id.to_string(),
            session_id.to_string(),
            family.to_string(),
        );
        let Ok(seen) = tokio::task::spawn_blocking(move || {
            detector.detect_blocking(&project, &session, Some(&agent), true)
        })
        .await
        else {
            continue;
        };
        if let Some(notice) = seen.notice.as_ref() {
            let signed_out = notice.kind
                == crate::session_chat_notice::SESSION_CHAT_NOTICE_LOGIN_EXPIRED
                || notice
                    .sign_in
                    .as_ref()
                    .and_then(|sign_in| sign_in.get("state"))
                    .is_some_and(|state| state == "signedOut" || state == "manual");
            if signed_out {
                return Start::SignedOut;
            }
        }
        // Asking whether it may use this folder is up too: the chat shows the question.
        let asks = seen.notice.as_ref().is_some_and(|notice| {
            [
                crate::session_chat_notice::SESSION_CHAT_NOTICE_TRUST_PROMPT,
                crate::session_chat_notice::SESSION_CHAT_NOTICE_PERMISSIONS_WARNING,
                "permissionPrompt",
            ]
            .contains(&notice.kind.as_str())
        });
        if seen.agent_gone && started.elapsed() > Duration::from_secs(5) {
            return Start::Failed("the agent's program ended".to_string());
        }
        // A signed-out agent can show its box a moment before it says so.
        if asks || seen.options.is_some() {
            let since = *up_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_secs(1) {
                return Start::Up;
            }
        }
    }
    native.and_then(|_| failed()).unwrap_or(Start::Up)
}
