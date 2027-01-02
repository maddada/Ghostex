//! What agents may change in Ghostex for the user, one way in (`/api/agentControls`), and the list
//! of what they changed with an undo.
//!
//! CDXC:AgentControls 2026-12-24 DECISION:
//! User (Q2477, the Live page "What else agents should be able to control"): agents get "Which model new threads use", "One list of everything agents changed", "Turn features and extensions on or off", "Tidy your Inbox and notifications", "Open any page in the app", "Reconnect or wake a computer", "Default model for each agent", "Tidy the sidebar", "Check phone versions" and "Computer names and icons". As that page promised: a new thread model, turning a feature on and waking a computer wait for the user's tap; the rest happens right away. Every change is in one list with Undo. Answering approval cards, sign-ins, passwords, pairing, limit resets and when work may start on each computer stay the user's.
//! SEE-ALSO: packages/gx-protocol/src/approval.rs (`STILL_ASKS`), server/src/server/security_gates.rs (the older routes to the same things ask too), server/src/ghostex_cli/agent_controls.rs (the commands), apps/desktop/src/app/window/settings_modal/tabs/security/ and the phone's Permissions screen (the list).

mod changes;
mod controls;
mod inbox;
mod target;
pub(crate) mod wake;

use std::sync::Arc;

use axum::http::StatusCode;
use ghostex_gx_protocol::approval::{SensitiveAction, APPROVAL_ID_PARAM};
use serde_json::{json, Map, Value};

use crate::agent_model_pins::{
    AGENT_DEFAULT_EFFORTS_SETTING_KEY, AGENT_DEFAULT_MODELS_SETTING_KEY,
};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::{ActionRequest, Principal};
use crate::server::zmx_http::{save_settings_patch, SettingsSaveError};
use crate::server::{
    domain_error_response, internal_rpc, require_owner_presence, routed_json, AppState,
    RoutedResponse,
};
use crate::storage::open_gxserver_database;
use changes::{Author, Change};
use target::Target;

pub(crate) use controls::feature_of_switch;

pub const AGENT_CONTROLS_ENDPOINT: &str = "/api/agentControls";

type Result<T> = std::result::Result<T, DomainStateError>;

const LIST_LIMIT: usize = 50;
const APP_TIMEOUT_MS: u64 = 8_000;
/// How long a saved value may take to show: the app answers a save before its file reaches the
/// copy gxserver reads in WSL.
const SHOWS_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);
const LOOK_AGAIN_AFTER: std::time::Duration = std::time::Duration::from_millis(100);

fn bad(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

fn text<'a>(params: &'a Map<String, Value>, key: &str) -> &'a str {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// One change at a time, so each knows what it replaces and none writes over another.
static CHANGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn open_db(state: &AppState) -> Result<crate::storage::GxserverDatabase> {
    open_gxserver_database(&state.paths).map_err(|error| bad(error.to_string()))
}

/// Who a change is listed under; `None` when the user made it, since the list is what agents did.
fn author(state: &AppState, caller: &Principal) -> Option<Author> {
    if caller.is_users_own_caller() {
        return None;
    }
    let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return Some(Author {
            project_id: String::new(),
            session_id: String::new(),
            title: "An agent in a terminal".to_string(),
        });
    };
    let title = crate::switch_requests::lookup_session(state, project_id, session_id)
        .and_then(|session| session["title"].as_str().map(str::to_string))
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| "An agent".to_string());
    Some(Author {
        project_id: project_id.clone(),
        session_id: session_id.clone(),
        title,
    })
}

/// Lists a change an agent made. A list that can't be written never undoes the change itself.
fn note(
    db: &rusqlite::Connection,
    author: Option<&Author>,
    title: &str,
    detail: &str,
    target: &Target,
    before: &Value,
    after: &Value,
) -> Option<i64> {
    changes::add(db, author?, title, detail, target, before, after)
        .inspect_err(|error| eprintln!("[gxserver] agent change not listed: {}", error.message))
        .ok()
}

/// A Control panel switch a coordinator set on itself (coordinators/control.rs), for the one list.
pub(crate) fn note_panel_switch(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &(String, String),
    answer: &Value,
) {
    let (Some(number), Some(label), Some(value)) = (
        answer["number"].as_u64(),
        answer["label"].as_str(),
        answer["value"].as_str(),
    ) else {
        return;
    };
    let title = crate::switch_requests::lookup_session(state, &key.0, &key.1)
        .and_then(|session| session["title"].as_str().map(str::to_string))
        .unwrap_or_else(|| "A coordinator".to_string());
    let author = Author {
        project_id: key.0.clone(),
        session_id: key.1.clone(),
        title,
    };
    note(
        db,
        Some(&author),
        &format!("Turned {value} {label}"),
        "In its own Control panel",
        &Target::Panel {
            project_id: key.0.clone(),
            session_id: key.1.clone(),
            number,
        },
        &Value::Null,
        &json!("stands"),
    );
}

/// What `target` reads as once it no longer reads as `old`; `old` when it still does after a while.
async fn read_changed(state: &Arc<AppState>, target: &Target, old: &Value) -> Result<Value> {
    let give_up = std::time::Instant::now() + SHOWS_WITHIN;
    loop {
        let now = target.read(state).await?;
        if now != *old || std::time::Instant::now() >= give_up {
            return Ok(now);
        }
        tokio::time::sleep(LOOK_AGAIN_AFTER).await;
    }
}

/// Saves the model and effort new chats of one agent start on, leaving the other agents' picks as
/// they are, for a device of the user's (server/agent_default_model_menu.rs). An empty effort is
/// the model's own.
pub(crate) async fn save_agent_default(
    state: &Arc<AppState>,
    family: &str,
    model: &str,
    effort: &str,
) -> std::result::Result<(), SettingsSaveError> {
    let keys = [
        AGENT_DEFAULT_MODELS_SETTING_KEY,
        AGENT_DEFAULT_EFFORTS_SETTING_KEY,
    ]
    .map(str::to_string);
    let _changing = CHANGING.lock().await;
    let before = target::saved_settings(state, &keys);
    let mut patch = Map::new();
    for (key, value) in keys.iter().zip([model, effort]) {
        let mut picks = before[key].as_object().cloned().unwrap_or_default();
        if value.is_empty() {
            picks.remove(family);
        } else {
            picks.insert(family.to_string(), json!(value));
        }
        if before[key].as_object().cloned().unwrap_or_default() != picks {
            patch.insert(key.clone(), Value::Object(picks));
        }
    }
    if patch.is_empty() {
        return Ok(());
    }
    let mut payload = Map::new();
    payload.insert("patch".to_string(), Value::Object(patch));
    payload.insert("source".to_string(), json!("agentDefaultModel"));
    save_settings_patch(state, payload, APP_TIMEOUT_MS).await?;
    // The next change starts from this one, and the caller reads its own pick back.
    let target = Target::Settings {
        keys: keys.to_vec(),
    };
    let _ = read_changed(state, &target, &before).await;
    Ok(())
}

/// The settings an agent is about to save through the ordinary settings save, as they were.
pub(crate) struct SettingsBefore {
    author: Author,
    keys: Vec<String>,
    before: Value,
    /// Whether the save asks for another value than the saved one.
    differs: bool,
    _changing: tokio::sync::MutexGuard<'static, ()>,
}

pub(crate) async fn settings_before(
    state: &AppState,
    caller: &Principal,
    patch: Option<&Value>,
) -> Option<SettingsBefore> {
    let author = author(state, caller)?;
    let patch = patch?.as_object()?;
    let keys: Vec<String> = patch.keys().cloned().collect();
    let changing = CHANGING.lock().await;
    let before = target::saved_settings(state, &keys);
    Some(SettingsBefore {
        author,
        differs: patch.iter().any(|(key, value)| before[key] != *value),
        keys,
        before,
        _changing: changing,
    })
}

/// "on", "14", "midnight"; `None` for a value too long or too deep to read in a line.
fn plain_value(key: &str, value: &Value) -> Option<String> {
    match &ghostex_settings_catalog::new_chats_open_in::named(key, value.clone()) {
        Value::Bool(true) => Some("on".to_string()),
        Value::Bool(false) => Some("off".to_string()),
        Value::Number(number) => Some(number.to_string()),
        Value::String(text) if !text.is_empty() && text.chars().count() <= 40 => {
            Some(text.replace('\n', " "))
        }
        _ => None,
    }
}

impl SettingsBefore {
    /// Lists the settings whose saved value is another one now.
    pub(crate) async fn saved(self, state: &Arc<AppState>) {
        let saved = Target::Settings {
            keys: self.keys.clone(),
        };
        let after = if self.differs {
            read_changed(state, &saved, &self.before).await
        } else {
            saved.read(state).await
        };
        let (Ok(after), Ok(db)) = (after, open_db(state)) else {
            return;
        };
        let catalog = ghostex_settings_catalog::help::catalog();
        for key in self.keys {
            let (was, now) = (&self.before[&key], &after[&key]);
            if was == now {
                continue;
            }
            let entry = catalog.settings.iter().find(|entry| entry.key == key);
            // App state saved beside the settings is nothing the user would look for here.
            let Some(entry) = entry.filter(|entry| {
                entry.section != ghostex_settings_catalog::help::INTERNAL_STATE_SECTION
            }) else {
                continue;
            };
            let default = ghostex_settings_catalog::default_value(&key).map(|value| {
                use ghostex_settings_catalog::json::ToJson;
                value.to_json().to_value()
            });
            let was = if was.is_null() {
                default.as_ref().unwrap_or(was)
            } else {
                was
            };
            if was == now {
                continue;
            }
            let detail = match (plain_value(&key, was), plain_value(&key, now)) {
                (Some(was), Some(now)) => format!("From {was} to {now}"),
                (None, Some(now)) => format!("To {now}"),
                _ => format!("In Settings > {}", entry.tab_title),
            };
            note(
                &db,
                Some(&self.author),
                &format!("Changed {}", entry.title),
                &detail,
                &Target::Settings {
                    keys: vec![key.clone()],
                },
                &json!({ key.clone(): self.before[&key] }),
                &json!({ key.clone(): now }),
            );
        }
    }
}

/// Whether undoing `change` still makes sense: nothing else changed it since.
async fn stands(state: &Arc<AppState>, change: &Change, own: bool) -> Result<Target> {
    let target = change
        .target
        .clone()
        .filter(|target| !matches!(target, Target::Told {}))
        .ok_or_else(|| bad("This change can't be undone."))?;
    if change.undone() {
        return Err(bad("This change was already undone."));
    }
    if changes::changed_since(&*open_db(state)?, change.id, &target)?
        || target.read(state).await? != change.after
    {
        return Err(bad(
            "It was changed again since, so undoing would lose the newer choice.",
        ));
    }
    if let Some(message) = target.write_refusal(state, &change.before, own) {
        return Err(bad(message));
    }
    Ok(target)
}

async fn list_changes(
    state: &Arc<AppState>,
    params: &Map<String, Value>,
    own: bool,
) -> Result<Value> {
    let since = params.get("sinceMs").and_then(Value::as_i64).unwrap_or(0);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(LIST_LIMIT, |limit| {
            (limit as usize).clamp(1, changes::KEEP as usize)
        });
    let rows = changes::list(&*open_db(state)?, since, limit)?;
    // Whether each can still be undone reads what it changed, which can take a while.
    if params.get("countOnly") == Some(&Value::Bool(true)) {
        return Ok(json!({ "count": rows.len() }));
    }
    let mut shown = Vec::with_capacity(rows.len());
    // Newest first: only the newest change of a thing can still be undone, so an older one of the
    // same thing is not read again.
    let mut seen: Vec<Target> = Vec::new();
    for change in &rows {
        let can_undo = match &change.target {
            Some(target) if !change.undone() && !seen.contains(target) => {
                seen.push(target.clone());
                stands(state, change, own).await.is_ok()
            }
            _ => false,
        };
        shown.push(change.view(can_undo));
    }
    Ok(json!({ "changes": shown }))
}

async fn undo(
    state: &Arc<AppState>,
    caller: &Principal,
    params: &Map<String, Value>,
    own: bool,
    body: &Value,
    request_id: &str,
) -> Result<Answer> {
    let _changing = CHANGING.lock().await;
    let change = match params.get("id").and_then(Value::as_i64) {
        Some(id) => changes::get(&*open_db(state)?, id)?.ok_or_else(|| {
            bad(format!(
                "There is no change {id}. `ghostex changes` lists them."
            ))
        })?,
        None => return Err(bad("Say which change: `ghostex changes` lists them.")),
    };
    let target = stands(state, &change, own).await?;
    let grant = if controls::asks_first(&target, &change.before) {
        let action = asking_action(&target);
        let ask = format!("Undo: {}", change.title);
        match ask_first(state, caller, action, &ask, params, body, request_id) {
            Ok(grant) => grant,
            Err(response) => return Ok(Answer::Routed(response)),
        }
    } else {
        None
    };
    if let Target::Panel {
        project_id,
        session_id,
        number,
    } = &target
    {
        let db = open_db(state)?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let request = json!({
            "op": "undo",
            "projectId": project_id,
            "sessionId": session_id,
            "number": number,
        });
        let session = match caller {
            Principal::Session {
                project_id,
                session_id,
                ..
            } => Some((project_id.as_str(), session_id.as_str())),
            _ => None,
        };
        crate::coordinators::control::handle(
            state,
            &db,
            &repository,
            request.as_object().unwrap_or(&Map::new()),
            own,
            session,
        )?;
    } else {
        let written = if grant.is_some() {
            write_approved(state, &target, &change.before).await
        } else {
            target.write(state, &change.before).await
        };
        if let Some(grant) = &grant {
            crate::collab_shim::http::performed(state, caller, grant, written.is_ok());
        }
        written?;
        // Only what really went back counts as undone; otherwise it can be tried again.
        if read_changed(state, &target, &change.after)
            .await
            .is_ok_and(|now| now == change.after)
        {
            return Err(bad(
                "It could not be saved, so nothing was undone. Try again.",
            ));
        }
    }
    let by = author(state, caller).map_or_else(|| "you".to_string(), |author| author.title);
    let db = open_db(state)?;
    changes::mark_undone(&db, change.id, &by)?;
    let undone = changes::get(&db, change.id)?.unwrap_or(change);
    Ok(Answer::Value(json!({ "undone": undone.view(false) })))
}

/// Projects in the sidebar whose chats were last used before `before_ms`, longest ago first.
/// Pinned projects and ones with a chat running are never offered.
fn unused_projects(state: &AppState, before_ms: i64) -> Result<Value> {
    let db = open_db(state)?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let ms = |value: &Value| {
        value
            .as_str()
            .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
            .map(|time| time.timestamp_millis())
    };
    let running: Vec<String> = repository
        .running_sessions()?
        .iter()
        .filter_map(|session| session["projectId"].as_str().map(str::to_string))
        .collect();
    let mut rows = Vec::new();
    for project in repository.list_projects_without_session_history()? {
        let Some(id) = project["projectId"].as_str() else {
            continue;
        };
        if project["visibility"] == "hidden"
            || project["isRecentProject"] == true
            || project["isPinned"] == true
            || running.iter().any(|project| project == id)
        {
            continue;
        }
        let used: Option<String> = db
            .query_row(
                "SELECT MAX(COALESCE(lastActiveAt, updatedAt)) FROM sessions WHERE projectId = ?1",
                [id],
                |row| row.get(0),
            )
            .map_err(crate::domain::sql_error)?;
        let Some(used) = ms(&json!(used)).or_else(|| ms(&project["createdAt"])) else {
            continue;
        };
        if used < before_ms {
            rows.push((
                used,
                json!({ "projectId": id, "name": project["name"], "lastUsedMs": used }),
            ));
        }
    }
    rows.sort_by_key(|(used, _)| *used);
    Ok(json!({ "projects": rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>() }))
}

/// Connects again to a computer: this gxserver's own link to it, and the app's.
async fn reconnect(state: &Arc<AppState>, params: &Map<String, Value>) -> Result<Value> {
    let name = text(params, "computer");
    if name.is_empty() {
        return Err(bad("Say which computer."));
    }
    if let Some(connected) = connected(state, name).await {
        return Ok(json!({ "computer": connected, "already": true }));
    }
    let payload = json!({ "computer": name });
    let app = state
        .event_hub
        .dispatch_renderer_command(
            "reconnectComputer".to_string(),
            payload.as_object().cloned().unwrap_or_default(),
            APP_TIMEOUT_MS,
        )
        .await
        .ok();
    // The user has to say which; reconnecting one of them would look like the answer.
    if let Some(several) = app
        .as_ref()
        .and_then(|answer| answer["error"].as_str())
        .filter(|error| error.starts_with("Several"))
    {
        return Err(bad(several));
    }
    let linked = crate::remote_access::server_link_dialer::reconnect_now(&state.paths, name);
    let found = app
        .filter(|answer| answer["ok"] == true)
        .and_then(|answer| answer["computer"].as_str().map(str::to_string))
        .or(linked)
        .ok_or_else(|| {
            bad(format!(
                "No saved computer called \"{name}\" could be reached from here. They are in Settings > Devices."
            ))
        })?;
    Ok(json!({ "computer": found }))
}

/// The name of the connected computer called `name`, when it answers now: a paired one stays on
/// the list while it sleeps.
async fn connected(state: &Arc<AppState>, name: &str) -> Option<String> {
    let computer = crate::connected_computers::list()
        .into_iter()
        .filter(|computer| computer.waiting_message().is_none())
        .find(|computer| {
            computer.name.eq_ignore_ascii_case(name)
                || computer.server_id.eq_ignore_ascii_case(name)
        })?;
    crate::free_computers::answers(state, &computer.server_id, &computer.name)
        .await
        .then_some(computer.name)
}

/// The owner's Approve for `summary` when an agent asks; nothing for the user's own call.
fn ask_first(
    state: &AppState,
    caller: &Principal,
    action: SensitiveAction,
    summary: &str,
    params: &Map<String, Value>,
    body: &Value,
    request_id: &str,
) -> std::result::Result<Option<crate::security::PresenceGrant>, RoutedResponse> {
    if caller.is_users_own_caller() {
        return Ok(None);
    }
    let mut bound = params.clone();
    bound.remove(APPROVAL_ID_PARAM);
    let request = ActionRequest::new(action, summary.to_string()).params(Value::Object(bound));
    require_owner_presence(
        state,
        caller,
        request,
        body,
        AGENT_CONTROLS_ENDPOINT,
        request_id,
    )
    .map(Some)
}

/// Writes `value` the user approved. A target saved through another route goes there as the user's
/// own call: that route asks an agent too, and this approval is already spent.
async fn write_approved(state: &Arc<AppState>, target: &Target, value: &Value) -> Result<()> {
    let approval = crate::audit::current_caller().and_then(|(_, approval)| approval);
    let own = crate::audit::Caller::SharedToken {
        claimed_session: None,
    };
    crate::audit::within_caller(Some((own, approval)), target.write(state, value)).await
}

fn asking_action(target: &Target) -> SensitiveAction {
    match target {
        Target::ThreadModel { .. }
        | Target::CaseModels { .. }
        | Target::WorkKind { .. }
        | Target::CarryOn {}
        | Target::LowUsage {} => SensitiveAction::ChangeThreadModels,
        _ => SensitiveAction::TurnOnFeature,
    }
}

enum Answer {
    Value(Value),
    Routed(RoutedResponse),
}

async fn change(
    state: &Arc<AppState>,
    caller: &Principal,
    params: &Map<String, Value>,
    body: &Value,
    request_id: &str,
) -> Result<Answer> {
    let _changing = CHANGING.lock().await;
    let plan = controls::plan(state, params).await?;
    let before = plan.target.read(state).await?;
    if before == plan.value {
        return Ok(Answer::Value(
            json!({ "changed": false, "title": plan.done }),
        ));
    }
    let grant = if plan.asks_first {
        let action = asking_action(&plan.target);
        // The approval is for what the card named: a call that left a part to the saved choice
        // asks again when that choice changed meanwhile.
        let mut exact = params.clone();
        exact.insert("resolved".to_string(), plan.value.clone());
        match ask_first(state, caller, action, &plan.ask, &exact, body, request_id) {
            Ok(grant) => grant,
            Err(response) => return Ok(Answer::Routed(response)),
        }
    } else {
        None
    };
    let written = if grant.is_some() {
        write_approved(state, &plan.target, &plan.value).await
    } else {
        plan.target.write(state, &plan.value).await
    };
    if let Some(grant) = &grant {
        crate::collab_shim::http::performed(state, caller, grant, written.is_ok());
    }
    written?;
    // What it reads as once saved, which is what an undo compares with.
    let after = read_changed(state, &plan.target, &before)
        .await
        .unwrap_or_else(|_| plan.value.clone());
    if after == before {
        return Err(bad("Ghostex kept it as it was, so nothing changed."));
    }
    let number = note(
        &*open_db(state)?,
        author(state, caller).as_ref(),
        &plan.done,
        "",
        &plan.target,
        &before,
        &after,
    );
    Ok(Answer::Value(
        json!({ "changed": true, "title": plan.done, "id": number }),
    ))
}

/// Notes something done that has nothing to put back.
fn told(state: &AppState, caller: &Principal, title: &str, detail: &str) -> Result<Option<i64>> {
    Ok(note(
        &*open_db(state)?,
        author(state, caller).as_ref(),
        title,
        detail,
        &Target::Told {},
        &Value::Null,
        &Value::Null,
    ))
}

async fn wake_computer(
    state: &Arc<AppState>,
    caller: &Principal,
    params: &Map<String, Value>,
    body: &Value,
    request_id: &str,
) -> Result<Answer> {
    let name = text(params, "computer");
    if name.is_empty() {
        return Err(bad("Say which computer."));
    }
    if let Some(name) = connected(state, name).await {
        return Ok(Answer::Value(json!({ "computer": name, "already": true })));
    }
    let sleeper = wake::find(state, name)?.ok_or_else(|| {
        bad(format!(
            "Ghostex doesn't know how to wake \"{name}\" yet. It learns that while the computer is on and connected to this one with the newest Ghostex."
        ))
    })?;
    let ask = format!("Wake {}", sleeper.name);
    let grant = match ask_first(
        state,
        caller,
        SensitiveAction::WakeComputer,
        &ask,
        params,
        body,
        request_id,
    ) {
        Ok(grant) => grant,
        Err(response) => return Ok(Answer::Routed(response)),
    };
    let sent = wake::send(&sleeper);
    if let Some(grant) = &grant {
        crate::collab_shim::http::performed(state, caller, grant, sent.is_ok());
    }
    sent?;
    crate::remote_access::server_link_dialer::reconnect_now(&state.paths, &sleeper.server_id);
    told(state, caller, &format!("Woke {}", sleeper.name), "")?;
    Ok(Answer::Value(json!({ "computer": sleeper.name })))
}

async fn answer(
    state: &Arc<AppState>,
    caller: &Principal,
    params: &Map<String, Value>,
    body: &Value,
    request_id: &str,
) -> Result<Answer> {
    let own = caller.is_users_own_caller();
    let value = match text(params, "op") {
        "change" => return change(state, caller, params, body, request_id).await,
        "wake" => return wake_computer(state, caller, params, body, request_id).await,
        "changes" => list_changes(state, params, own).await?,
        "undo" => return undo(state, caller, params, own, body, request_id).await,
        "features" => {
            let list = controls::feature_list(state)?;
            json!({ "features": list.iter().map(|feature| feature.view()).collect::<Vec<_>>() })
        }
        "clearFinished" => {
            let before = params
                .get("beforeMs")
                .and_then(Value::as_i64)
                .ok_or_else(|| bad("Say from before when."))?;
            let cleared = inbox::clear(state, before)?;
            let count = |key: &str| cleared[key].as_u64().unwrap_or(0);
            let (notifications, reports) = (count("notifications"), count("reports"));
            if notifications + reports > 0 {
                let plural =
                    |n: u64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
                told(
                    state,
                    caller,
                    "Cleared finished items",
                    &format!(
                        "{}, {}",
                        plural(notifications, "notification"),
                        plural(reports, "Inbox report")
                    ),
                )?;
            }
            cleared
        }
        "reconnect" => {
            let answer = reconnect(state, params).await?;
            if answer["already"] != true {
                let name = answer["computer"].as_str().unwrap_or_default();
                told(state, caller, &format!("Reconnected to {name}"), "")?;
            }
            answer
        }
        "unusedProjects" => {
            let before = params
                .get("beforeMs")
                .and_then(Value::as_i64)
                .ok_or_else(|| bad("Say from before when."))?;
            unused_projects(state, before)?
        }
        "phones" => {
            let db = open_db(state)?;
            let devices = crate::remote_access::paired_devices::list_paired_devices_json(&db)
                .map_err(|error| bad(error.to_string()))?;
            json!({
                "phones": crate::remote_access::phone_apps::phone_apps_json(&devices),
                "computerVersion": crate::constants::GXSERVER_VERSION,
            })
        }
        "spaces" => internal_rpc(state, "/api/readSidebarSpaces", json!({}))
            .await
            .map_err(bad)?,
        other => return Err(bad(format!("Unknown request \"{other}\"."))),
    };
    Ok(Answer::Value(value))
}

pub(crate) async fn handle_agent_controls_http(
    state: &Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    match answer(state, caller, &params, body, &request_id).await {
        Ok(Answer::Value(value)) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, value),
        ),
        Ok(Answer::Routed(response)) => response,
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}
