//! Chief's session: created by gxserver in the home project (the project at the home folder,
//! home.rs), as a coordinator titled "Chief of Staff".
//!
//! CDXC:Chief 2026-11-08 DECISION:
//! User: "one per computer" (Q1741); "ask which agent on first open" (Q1740); "one ongoing chat, plus New Chat that keeps its memory" (Q1742); right-click Change Agent. New Chat starts a new session and moves the coordinator's goal, instructions, memory, threads and board items to it, then points the record at it, so the head role moves with it (head.rs) and nothing it was following is lost. Change Agent did the same until 2026-12-24; it now keeps the chat (CDXC:SessionChat 2026-12-24 in joined_chat/role.rs), and starts a new one only for an agent with no chat view.
//! CDXC:Chief 2026-11-08 DECISION:
//! User (Q1910, "both"): New Chat asks first, with a Don't ask again box (the clients), and earlier Chief chats stay under the row, folded like a project's sessions, one click away and resumable. So the old session is put to sleep instead of closed, kept in the record's `earlier` list (presented as `chiefEarlier`), and retitled with the day it started when it still has Chief's own title. Supersedes closing the old session, which left it only in Previous Sessions. Chief's sessions are created in the home project (Q1914, home.rs) instead of the Ghostex config folder's.
//! SEE-ALSO: server/src/feedback/agent.rs (the same server-side create), server/src/server/route_http/sessions.rs (`/api/createAgentSession`, whose coordinator steps this repeats).

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::record::{read_record, ChiefRecord, EarlierChat};
use crate::agents::{
    apply_created_session_identity, create_agent_session_params_for_project, read_agent_settings,
};
use crate::coordinators::{
    coordinator_create_params, coordinator_launcher_family, now_iso, read_coordinator,
    register_created_coordinator, write_coordinator, CoordinatorLaunch, SessionKey,
};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::{
    dispatch_zmx_lifecycle_http_blocking, prepare_coordinator_create_params,
    restore_parked_project_for_new_session, schedule_presentation_session_delta,
    start_orchestrator_role, AppState,
};
use crate::sidebar_hud::sidebar_agent_buttons_from_projects;
use crate::storage::open_gxserver_database;
use crate::zmx::{dispatch_zmx_lifecycle_endpoint, ZmxEndpointError, ZmxServerContext};

/// Chief's goal, shown in Coordinator Details.
pub(crate) const CHIEF_GOAL: &str =
    "Answer the user about anything in Ghostex, and steer their agents and coordinators for them.";

/// What follows the coordinator skill line in Chief's first message.
pub(super) const CHIEF_FIRST_REQUEST: &str = "You are Ghostex AI, the Ghostex-wide coordinator on this computer and the user's starting point in Ghostex: they ask you about any session, agent, project or computer, or about Ghostex itself, and you help them set it up. Before your first reply, and again after any context compaction, run `ghostex chief guide` and follow it; where it differs from the coordinator guide, it wins. Then greet the user as its \"Your first reply\" section says.";

/// The launchers Chief can run on: set up to start, and an agent family a coordinator runs on.
/// GBots run on the same list (server/src/gbots/session.rs).
pub(crate) fn chief_agent_rows(projects: &[Value]) -> Vec<Value> {
    sidebar_agent_buttons_from_projects(projects)
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|row| {
            row.get("command")
                .and_then(Value::as_str)
                .is_some_and(|command| !command.trim().is_empty())
                && coordinator_launcher_family(row).is_some()
        })
        .collect()
}

fn text_of(value: &Value, key: &str) -> Result<String, DomainStateError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| DomainStateError::corrupt_state(format!("Missing {key}.")))
}

fn database(state: &AppState) -> Result<crate::storage::GxserverDatabase, DomainStateError> {
    open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })
}

/// Whether the recorded session is still open: not removed, and not closed.
///
/// CDXC:Chief 2026-11-22 WHY: Close on Ask Ghostex AI asked "Close Ask Ghostex AI?" and closed the
/// chat, but a closed session still counted as Ghostex AI's own, so the next open (its row, the
/// sidebar's Ask Ghostex AI, a phone) went back to that closed chat and it seemed never to close.
/// A closed chat now ends like New Chat's old one, except it stays closed (Previous Sessions, the
/// home's History): the next open starts a fresh chat that takes over its goal, memory and threads.
pub(super) fn session_open(repository: &DomainRepository<'_>, record: &ChiefRecord) -> bool {
    repository
        .get_session(&record.project_id, &record.session_id)
        .ok()
        .flatten()
        .is_some_and(|session| crate::presentation::session_attributes::is_active(&session))
}

/// Ghostex AI's current chat; `None` before its first open and once that chat is closed.
pub(crate) fn open_record(state: &AppState, db: &Connection) -> Option<ChiefRecord> {
    let repository = DomainRepository::new(db, &state.metadata.server_id);
    super::record::read_record(db).filter(|record| session_open(&repository, record))
}

/// Ghostex AI's open chat, for Change Agent to `agent_id`.
pub(super) struct OpenChat {
    pub record: ChiefRecord,
    /// The new agent's messages can show in it.
    pub shows: bool,
    pub family: String,
    /// What the agent starts on when none is named; `None` for one that had this chat before,
    /// which keeps its own.
    pub model: Option<super::model::ChiefModel>,
}

/// `None` without an open chat.
pub(super) fn open_chat_for_agent(
    state: &AppState,
    agent_id: &str,
) -> Result<Option<OpenChat>, DomainStateError> {
    let db = database(state)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let Some(record) = read_record(&db).filter(|record| session_open(&repository, record)) else {
        return Ok(None);
    };
    let family = chief_agent_rows(&repository.list_projects()?)
        .iter()
        .find(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id))
        .and_then(coordinator_launcher_family)
        .map(str::to_string);
    // An agent Ghostex AI can't run on is refused by the change itself.
    let family = family.unwrap_or_default();
    let had_it = repository
        .get_session(&record.project_id, &record.session_id)?
        .and_then(|session| crate::joined_chat::record::JoinedChat::of_session(&session))
        .is_some_and(|joined| joined.part(agent_id).is_some());
    Ok(Some(OpenChat {
        shows: family.is_empty()
            || crate::agents::chat_supported_base_agent_id(Some(&family)).is_some(),
        model: (!had_it && !family.is_empty())
            .then(|| {
                super::model::for_new_chat(
                    crate::agent_model_pins::default_key(agent_id, &family),
                    record.model.as_ref(),
                )
            })
            .flatten(),
        family,
        record,
    }))
}

/// The first open: the record when Chief already has a live session, otherwise a new session on
/// `agent_id` (the user's pick). `None` agent with no session asks the client to pick one.
pub(super) fn open_chief(
    state: &AppState,
    agent_id: Option<&str>,
) -> Result<Value, DomainStateError> {
    let db = database(state)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    if let Some(record) = read_record(&db).filter(|record| session_open(&repository, record)) {
        let record = move_off_missing_agent(state, &db, &repository, record)?;
        return Ok(json!({ "status": "existing", "chief": record }));
    }
    // No agent named: the user's default agent (model.rs, CDXC:Chief 2026-11-21).
    let picked = match agent_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(agent_id) => Some(agent_id.to_string()),
        None => super::model::agent_for_next_chat(
            &state.paths,
            &db,
            &chief_agent_rows(&repository.list_projects()?),
        ),
    };
    let Some(agent_id) = picked else {
        return Err(DomainStateError {
            code: "chiefNeedsAgent",
            message: "No agent can run Ghostex AI yet. Set up Claude, Codex or Antigravity in Settings > Agents first.".to_string(),
        });
    };
    let agent_id = agent_id.as_str();
    // A Chief whose session was closed or removed keeps its earlier chats, and a closed one joins them.
    let old = read_record(&db);
    let hand_pick = old.as_ref().and_then(|record| record.model.clone());
    let earlier = old
        .as_ref()
        .map(|record| {
            let closed = EarlierChat {
                project_id: record.project_id.clone(),
                session_id: record.session_id.clone(),
            };
            let chats = std::iter::once(closed).chain(record.earlier.clone());
            kept_earlier(&repository, chats.collect())
        })
        .unwrap_or_default();
    let closed = old.as_ref().map(ChiefRecord::key);
    let record = create_chief_session(
        state,
        &db,
        &repository,
        agent_id,
        earlier,
        hand_pick,
        closed.as_ref(),
        false,
    )?;
    spawn_start_provider(state, &record.project_id, &record.session_id);
    Ok(json!({ "status": "created", "chief": record, "providerStarted": true }))
}

/// A Chief chat that never started a conversation, on an agent whose CLI isn't installed (one
/// picked before Ghostex checked), switches in place to the installed default agent, the way the
/// chat's own agent tabs switch it (CDXC:AgentLauncher 2026-11-21 in agents/cli_missing.rs). A
/// chat with a conversation keeps its agent: Change Agent moves it.
fn move_off_missing_agent(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    record: ChiefRecord,
) -> Result<ChiefRecord, DomainStateError> {
    let rows = chief_agent_rows(&repository.list_projects()?);
    let on_missing_agent = rows
        .iter()
        .find(|row| row.get("agentId").and_then(Value::as_str) == Some(record.agent_id.as_str()))
        .is_some_and(|row| {
            crate::agents::launcher_row_cli_missing_fresh(row, state.paths.agent_config_home_dir())
        });
    if !on_missing_agent {
        return Ok(record);
    }
    let unstarted = repository
        .get_session(&record.project_id, &record.session_id)?
        .is_some_and(|session| crate::agents::session_has_no_conversation(db, &session));
    let Some(agent_id) = super::model::default_agent(&state.paths, db, &rows)
        .filter(|agent_id| unstarted && *agent_id != record.agent_id)
    else {
        return Ok(record);
    };
    let mut params = Map::new();
    params.insert("projectId".into(), json!(record.project_id));
    params.insert("sessionId".into(), json!(record.session_id));
    params.insert("agentId".into(), json!(agent_id));
    let _ = crate::server::dispatch_agent_http_blocking(
        state,
        "/api/switchDraftAgent".to_string(),
        "chief-agent-not-installed".to_string(),
        params,
    );
    Ok(read_record(db).unwrap_or(record))
}

/// The model and effort the user chose with the agent; an effort alone goes with the model that
/// agent would start on.
#[derive(Default)]
pub(super) struct PickedModel {
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
}

/// New Chat (`agent_id` `None`) and Change Agent: a new session that takes over the old one's
/// coordinator data; the old one is put to sleep and kept as an earlier chat. `picked` is the model
/// and effort the user chose with the agent (the chat's model picker), kept like a hand pick made
/// in the chat itself.
pub(super) fn replace_chief(
    state: &AppState,
    agent_id: Option<&str>,
    picked: PickedModel,
) -> Result<Value, DomainStateError> {
    replace_pinned(state, agent_id, None, picked)
}

fn replace_pinned(
    state: &AppState,
    agent_id: Option<&str>,
    expected: Option<&SessionKey>,
    picked: PickedModel,
) -> Result<Value, DomainStateError> {
    let db = database(state)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let Some(old) = read_record(&db) else {
        return Err(DomainStateError {
            code: "chiefNeedsAgent",
            message: "Ghostex AI has not been opened yet. Open it and pick its agent first."
                .to_string(),
        });
    };
    let agent_id = agent_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .unwrap_or(&old.agent_id)
        .to_string();
    if expected.is_some_and(|key| key != &old.key()) {
        return Err(DomainStateError::bad_request(
            "The pinned Ghostex AI chat changed. Refresh before handing off.",
        ));
    }
    let old_alive = session_open(&repository, &old);
    let mut earlier = vec![EarlierChat {
        project_id: old.project_id.clone(),
        session_id: old.session_id.clone(),
    }];
    earlier.extend(old.earlier.clone());
    let earlier = kept_earlier(&repository, earlier);
    let hand_pick = if picked.model.is_none() && picked.effort.is_none() {
        old.model.clone()
    } else {
        let rows = chief_agent_rows(&repository.list_projects()?);
        let family = rows
            .iter()
            .find(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id.as_str()))
            .and_then(coordinator_launcher_family)
            .map(|family| crate::agent_model_pins::default_key(&agent_id, family));
        let kept = family.and_then(|family| super::model::for_new_chat(family, old.model.as_ref()));
        let model = picked
            .model
            .or_else(|| kept.map(|kept| kept.model))
            .ok_or_else(|| DomainStateError::bad_request("Name the model with the effort."))?;
        family.map(|family| super::model::ChiefModel {
            family: family.to_string(),
            model,
            effort: picked.effort,
            by_hand: true,
        })
    };
    let record = create_chief_session(
        state,
        &db,
        &repository,
        &agent_id,
        earlier,
        hand_pick,
        Some(&old.key()),
        expected.is_some(),
    )?;
    spawn_start_provider(state, &record.project_id, &record.session_id);
    if old_alive {
        // CDXC:Chief 2026-12-10 DECISION: User, of New Chat on Ghostex AI's row: "should be instant
        // when i click it please". The new chat is answered as soon as it exists, so the client
        // opens it at once; retiring the old chat (its title, its pin, stopping its agent) follows
        // on a thread of its own instead of holding that answer.
        let (state, old) = (state.clone(), old.clone());
        let _ = std::thread::Builder::new()
            .name("chief-retire-earlier".to_string())
            .spawn(move || put_earlier_chat_to_sleep(&state, &old));
    }
    Ok(json!({
        "status": "replaced",
        "chief": record,
        "previous": old,
        "providerStarted": true,
    }))
}

/// Retires the chat New Chat or Change Agent replaced ([`retire_earlier`]) and puts it to sleep.
fn put_earlier_chat_to_sleep(state: &AppState, old: &ChiefRecord) {
    let Ok(db) = database(state) else {
        return;
    };
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    retire_earlier(state, &db, &repository, old);
    let mut params = Map::new();
    params.insert("projectId".into(), json!(old.project_id));
    params.insert("sessionId".into(), json!(old.session_id));
    params.insert("reason".into(), json!("chiefNewChat"));
    let _ = dispatch_zmx_lifecycle_http_blocking(
        state,
        "/api/sleepSession".to_string(),
        "chief-new-chat".to_string(),
        params,
    );
    // Its coordinator fields and `chiefEarlier` changed with the record.
    let _ = schedule_presentation_session_delta(
        state,
        &db,
        &repository,
        &old.project_id,
        &old.session_id,
    );
}

/// How many past chats the record keeps, the newest first.
const EARLIER_KEPT: usize = 200;

/// The earlier chats that still exist, closed ones too (the user may have deleted some).
fn kept_earlier(repository: &DomainRepository<'_>, chats: Vec<EarlierChat>) -> Vec<EarlierChat> {
    let mut chats: Vec<EarlierChat> = chats
        .into_iter()
        .filter(|chat| {
            repository
                .get_session(&chat.project_id, &chat.session_id)
                .ok()
                .flatten()
                .is_some()
        })
        .collect();
    chats.truncate(EARLIER_KEPT);
    chats
}

/// Ghostex AI's past chats, newest first: `projectId`, `sessionId`, `title`, `lastActiveAt`, and
/// `closed` on one that has to be restored to open it.
///
/// CDXC:Chief 2026-12-28 DECISION:
/// User (Q3465): "in history we show all past ones from all sessinos". Earlier Chats lists every past Ghostex AI chat of every connected computer, the closed ones too; it used to list only those still open (asleep). A chat closed before this was dropped from the record, so the home project's chats still named after Ghostex AI are read as well.
/// SEE-ALSO: apps/desktop/src/app/native_sidebar/chief.rs `chief_earlier_menu_items`, apps/mobile/app/src/contract/chief.ts `earlierChiefRows`.
pub(super) fn past_chats(repository: &DomainRepository<'_>, db: &Connection) -> Vec<Value> {
    let Some(record) = read_record(db) else {
        return Vec::new();
    };
    let current = session_open(repository, &record).then(|| record.key());
    let mut seen = std::collections::HashSet::new();
    let recorded = std::iter::once(record.key())
        .chain(
            record
                .earlier
                .iter()
                .map(|chat| (chat.project_id.clone(), chat.session_id.clone())),
        )
        .filter_map(|key| repository.get_session(&key.0, &key.1).ok().flatten());
    let named = repository
        .list_sessions(Some(&record.project_id))
        .unwrap_or_default()
        .into_iter()
        .filter(|session| {
            session
                .get("sessionId")
                .and_then(Value::as_str)
                .is_some_and(|id| {
                    was_ghostex_ai(db, &(record.project_id.clone(), id.to_string()), session)
                })
        });
    let mut chats: Vec<Value> = recorded
        .chain(named)
        .filter_map(|session| {
            let text = |key: &str| session.get(key).and_then(Value::as_str).map(str::to_string);
            let key = (text("projectId")?, text("sessionId")?);
            if Some(&key) == current.as_ref() || !seen.insert(key.clone()) {
                return None;
            }
            let title = text("title").unwrap_or_else(|| super::CHIEF_TITLE.to_string());
            // One closed while it was the current chat was never renamed after its day.
            let title = match text("createdAt") {
                Some(at) if title == super::CHIEF_TITLE => dated_title(&title, &at),
                _ => title,
            };
            Some(json!({
                "projectId": key.0,
                "sessionId": key.1,
                "title": title,
                "lastActiveAt": text("lastActiveAt").or_else(|| text("createdAt")),
                "closed": !crate::presentation::session_attributes::is_active(&session),
            }))
        })
        .collect();
    chats.sort_by(|a, b| {
        b["lastActiveAt"]
            .as_str()
            .unwrap_or_default()
            .cmp(a["lastActiveAt"].as_str().unwrap_or_default())
    });
    chats.truncate(EARLIER_KEPT);
    chats
}

/// "8 Nov, 1:30 PM" or "8 Nov, 13:30", the day [`dated_title`] writes, whichever way Settings wrote
/// times when it did.
pub(super) fn is_started_day(started: &str) -> bool {
    let Some((day, time)) = started.split_once(", ") else {
        return false;
    };
    let Some((date, month)) = day.split_once(' ') else {
        return false;
    };
    ghostex_i18n::clock::parse(time).is_some()
        && date
            .parse::<u32>()
            .is_ok_and(|date| (1..=31).contains(&date))
        && [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ]
        .contains(&month)
}

/// Whether a chat of Ghostex AI's home project that its record doesn't name was one of its chats:
/// still called what Ghostex called it, and neither a coordinator nor a GBot's chat.
fn was_ghostex_ai(db: &Connection, key: &SessionKey, session: &Value) -> bool {
    session
        .get("title")
        .and_then(Value::as_str)
        .is_some_and(is_ghostex_ai_title)
        && !crate::agents::is_gbot_chat(session.get("runtimeSettings").and_then(Value::as_object))
        && matches!(read_coordinator(db, &key.0, &key.1), Ok(None))
}

/// Whether `title` is one Ghostex gave a Ghostex AI chat: its name, or that name and its day
/// ([`dated_title`]).
fn is_ghostex_ai_title(title: &str) -> bool {
    std::iter::once(&super::CHIEF_TITLE)
        .chain(super::OLD_CHIEF_TITLES.iter())
        .any(|name| {
            title.strip_prefix(name).is_some_and(|rest| {
                rest.is_empty() || rest.strip_prefix(" \u{b7} ").is_some_and(is_started_day)
            })
        })
}

/// Whether `key` is one of the chats [`past_chats`] lists, or the current one: in the record, or a
/// chat of its home project still named after Ghostex AI (one closed before the record kept those).
pub(crate) fn is_ghostex_ai_chat(db: &Connection, key: &SessionKey) -> bool {
    read_record(db).is_some_and(|record| belongs_to(db, &record, key))
}

fn belongs_to(db: &Connection, record: &ChiefRecord, key: &SessionKey) -> bool {
    record.owns(key)
        || (record.project_id == key.0
            && db
                .query_row(
                    "SELECT title, runtimeSettingsJson FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
                    rusqlite::params![key.0, key.1],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .is_ok_and(|(title, runtime)| {
                    let runtime: Value = runtime
                        .and_then(|text| serde_json::from_str(&text).ok())
                        .unwrap_or_default();
                    was_ghostex_ai(db, key, &json!({ "title": title, "runtimeSettings": runtime }))
                }))
}

/// Whether `key` is the chat Ghostex AI's record names, open or closed.
///
/// CDXC:Chief 2026-12-29 WHY: Its goal, memory, threads and `role:chief` belong to Ghostex AI, not to that chat, and the
/// next open moves them from the recorded chat (`open_chief`). A restore that took them along left them with an earlier
/// chat, whose threads nobody answers, and the next Ghostex AI started with nothing. The restored chat can't become the
/// current one instead: only a chat gxserver made for it may hold the head role (head.rs).
pub(crate) fn is_recorded_chat(db: &Connection, key: &SessionKey) -> bool {
    read_record(db).is_some_and(|record| record.key() == *key)
}

/// A closed Ghostex AI chat came back as a new session (previous_session_restore.rs), which takes
/// its place among the earlier chats; it never becomes the current one.
pub(crate) fn carry_restored_chat(
    db: &Connection,
    old: &SessionKey,
    new: &SessionKey,
) -> Result<(), DomainStateError> {
    let sql = |error: rusqlite::Error| DomainStateError::corrupt_state(error.to_string());
    // Read and written in one go: a New Chat in between would be overwritten.
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
        .map_err(sql)?;
    let Some(mut record) = read_record(&tx).filter(|record| belongs_to(&tx, record, old)) else {
        return Ok(());
    };
    let restored = EarlierChat {
        project_id: new.0.clone(),
        session_id: new.1.clone(),
    };
    let place = record
        .earlier
        .iter_mut()
        .find(|chat| chat.project_id == old.0 && chat.session_id == old.1);
    match place {
        Some(place) => *place = restored,
        None => record.earlier.insert(0, restored),
    }
    super::record::store_record(&tx, &record)?;
    tx.commit().map_err(sql)
}

/// The title a closed Ghostex AI chat comes back with when it was closed as the current one, still
/// called "Ghostex AI" like the row: the one it has under Earlier Chats. `None` for any other chat.
pub(crate) fn restored_chat_title(
    db: &Connection,
    old: &SessionKey,
    title: &str,
    created_at: &str,
) -> Option<String> {
    let is_plain = title == super::CHIEF_TITLE || super::OLD_CHIEF_TITLES.contains(&title);
    (is_plain && is_ghostex_ai_chat(db, old)).then(|| dated_title(super::CHIEF_TITLE, created_at))
}

/// What a chat called `title` is called once a new one took its place: "Ghostex AI · 8 Nov, 1:30 PM",
/// after the moment it started. Flow's chats are renamed the same way (flow_agent/chat.rs).
pub(crate) fn dated_title(title: &str, created_at: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(created_at) {
        Ok(at) => {
            let started =
                crate::clock_text::moment(&at.with_timezone(&chrono::Local), "%-d %b, {time}");
            format!("{title} \u{b7} {started}")
        }
        Err(_) => title.to_string(),
    }
}

/// Retires an earlier Chief chat: unpins it (if it had `isPinned` written while it was Chief) so
/// it moves out of Pinned into Chats unless the user pins it themselves later, and renames a chat
/// still titled "Ghostex AI" after the day it started ("Ghostex AI · 8 Nov, 1:30 PM"). A
/// title the user gave it stays.
fn retire_earlier(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    old: &ChiefRecord,
) {
    let Some(session) = repository
        .get_session(&old.project_id, &old.session_id)
        .ok()
        .flatten()
    else {
        return;
    };
    let was_pinned = session.get("isPinned").and_then(Value::as_bool) == Some(true);
    let titled_chief = matches!(
        session.get("title").and_then(Value::as_str),
        Some(title) if title == super::CHIEF_TITLE || super::OLD_CHIEF_TITLES.contains(&title)
    );
    if !was_pinned && !titled_chief {
        return;
    }
    let mut params = Map::new();
    params.insert("projectId".into(), json!(old.project_id));
    params.insert("sessionId".into(), json!(old.session_id));
    if was_pinned {
        params.insert("isPinned".into(), json!(false));
    }
    if titled_chief {
        let title = dated_title(super::CHIEF_TITLE, &old.created_at);
        params.insert("title".into(), json!(title));
    }
    if repository.update_session(&params).is_ok() {
        let _ = schedule_presentation_session_delta(
            state,
            db,
            repository,
            &old.project_id,
            &old.session_id,
        );
    }
}

/// Creates the session, makes it a coordinator, queues its first message and writes the record.
/// The agent itself starts on a background thread (`spawn_start_provider`) after any coordinator
/// handover commits, so New Chat and first open answer immediately instead of blocking on provider
/// startup.
fn create_chief_session(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    agent_id: &str,
    earlier: Vec<EarlierChat>,
    hand_pick: Option<super::model::ChiefModel>,
    previous: Option<&SessionKey>,
    verified: bool,
) -> Result<ChiefRecord, DomainStateError> {
    let projects = repository.list_projects()?;
    let agent_rows = chief_agent_rows(&projects);
    if !agent_rows
        .iter()
        .any(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id))
    {
        return Err(DomainStateError::bad_request(format!(
            "Ghostex AI can't run on {agent_id}: pick one of {}.",
            crate::coordinators::coordinator_agent_families_text()
        )));
    }
    let project = super::home::home_project(state, db, repository)?;
    let project_id = text_of(&project, "projectId")?;
    let family = agent_rows
        .iter()
        .find(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id))
        .and_then(crate::coordinators::coordinator_launcher_family);
    if let Some(family) = family {
        crate::agent_model_catalog::ensure_lineup(
            family,
            &state.paths,
            &state.event_hub,
            state.metadata.server_id.as_str(),
        );
    }
    let model_key = family.map(|family| crate::agent_model_pins::default_key(agent_id, family));
    let model = model_key.and_then(|key| super::model::for_new_chat(key, hand_pick.as_ref()));
    // The coordinator's automatic catalog pick would count as an explicit model, bypassing
    // the Terminal-based OpenCode launch default. Keep a model the person picked for Chief.
    let opencode_default = if family == Some("opencode")
        && !model.as_ref().is_some_and(|model| model.by_hand)
    {
        crate::session_chat_opencode::terminal_launch_default(agent_id, &read_agent_settings(db)?)
    } else {
        None
    };
    let mut params = coordinator_create_params(CoordinatorLaunch {
        agent_rows: &agent_rows,
        project_id: &project_id,
        agent_id,
        title: Some(super::CHIEF_TITLE.to_string()),
        goal: CHIEF_GOAL.to_string(),
        task: CHIEF_FIRST_REQUEST.to_string(),
        model: model.as_ref().map(|model| model.model.clone()),
        effort: model.as_ref().and_then(|model| model.effort.clone()),
    })
    .as_object()
    .cloned()
    .unwrap_or_default();
    if opencode_default.is_some() {
        params.remove("agentModel");
        params.remove("agentEffort");
    }
    // CDXC:Chief 2026-12-10 DECISION:
    // User: "please remove this for ghostex AI threads like we did for coordinator threads". A Ghostex AI chat no longer holds its first message on the "First message · Not sent yet" Start card: the role prompt goes to the agent as the chat starts, like a coordinator's thread. Supersedes the 2026-11-21 decision that held it until the user pressed Start.
    params.insert("surface".into(), json!("workspace"));
    params.insert("requireLaunchCommand".into(), json!(true));
    // CDXC:GBots 2026-11-09 DECISION: Codex's sandbox below Full blocks `ghostex` from reaching
    // gxserver (server/src/gbots/session.rs `unattended_approval`), so Chief of Staff on Codex starts
    // at Full. At the home folder that becomes "never ask" inside the `ghostex-home` profile, which
    // still denies the secret folders (server/src/agents/home_secret_folders.rs).
    let codex = family == Some("codex");
    if codex {
        if let Some(launch) = params
            .get_mut("launchSettings")
            .and_then(Value::as_object_mut)
        {
            launch.insert("acceptAllMode".into(), json!("enabled"));
        }
    }
    let params = prepare_coordinator_create_params(&params)?;
    let create_params = create_agent_session_params_for_project(db, &project, &params)?;
    // Publish the pinned record and role only with a successful work transfer.
    let sql = |e: rusqlite::Error| DomainStateError::corrupt_state(e.to_string());
    let _threads_guard = previous.map(|_| crate::coordinators::CoordinatorThreadsWriteGuard::new());
    let _remote_threads_guard =
        previous.map(|_| crate::coordinators::RemoteThreadsWriteGuard::new());
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
        .map_err(sql)?;
    if read_record(db).map(|r| r.key()).as_ref() != previous {
        return Err(DomainStateError::bad_request(
            "The pinned Ghostex AI chat changed. Refresh and retry.",
        ));
    }
    if let Some(old) = previous.filter(|_| verified) {
        let pending:bool=db.query_row(
            "SELECT EXISTS (SELECT 1 FROM delayed_sends WHERE projectId=?1 AND sessionId=?2 AND state IN ('armed','firing')
             UNION ALL SELECT 1 FROM session_chat_queued_prompts WHERE projectId=?1 AND sessionId=?2
             UNION ALL SELECT 1 FROM session_chat_send_requests WHERE projectId=?1 AND sessionId=?2 AND state='sending' AND updatedAtMs>?3)",
             rusqlite::params![old.0,old.1,chrono::Utc::now().timestamp_millis()-86400000],|r|r.get(0)).map_err(sql)?;
        if pending {
            return Err(DomainStateError::bad_request(
                "Settle queued, delayed and unconfirmed sends in the pinned Ghostex AI chat first.",
            ));
        }
    }
    let created = repository.create_session(&create_params, false)?;
    let session = apply_created_session_identity(repository, &created, &create_params)?;
    register_created_coordinator(db, &params, &session)?;
    let session_id = text_of(&session, "sessionId")?;
    let record = ChiefRecord {
        project_id: project_id.clone(),
        session_id: session_id.clone(),
        agent_id: agent_id.to_string(),
        created_at: now_iso(),
        earlier,
        // What this chat starts on; with none to pick, an earlier hand pick stays remembered.
        model: opencode_default
            .map(|pin| super::model::ChiefModel {
                family: model_key.unwrap_or("opencode").to_string(),
                model: pin.model,
                effort: pin.effort,
                by_hand: false,
            })
            .or(model)
            .or(hand_pick),
    };
    if let Some(old) = previous {
        move_coordinator(db, old, &record.key()).map_err(|error| {
            eprintln!("Could not move Ghostex AI to its new chat: {}", error.message);
            DomainStateError {
                code: error.code,
                message: "Couldn't move Ghostex AI to a new chat, so it stays in the old one. Try again, or restart Ghostex if it keeps happening.".to_string(),
            }
        })?;
        if verified {
            if crate::session_chat_send::merge_held_for_handoff(
                db,
                (&old.0, &old.1),
                (&record.project_id, &record.session_id),
                false,
            )?
            .is_none()
            {
                return Err(DomainStateError::bad_request(
                    "Settle the held Ghostex AI messages first.",
                ));
            }
            crate::coordinators::transfer_coordinator_digests(db, old, &record.key(), false);
        }
    }
    crate::coordinators::sync_chief_role_address(
        db,
        &state.metadata.server_id,
        &record.key(),
        previous,
        None,
    )?;
    super::record::store_record(db, &record)?;
    super::record::commit_pin(tx, &state.paths, record.key())?;
    drop(_threads_guard);
    drop(_remote_threads_guard);
    crate::session_chat_opencode::queue_start_model(db, &project, &session);
    if let Some(family) = crate::agents::session_agent_family_id(&project, &session) {
        // The record is written: a failed skill install or queue is the role's problem to report,
        // not a reason to leave a session nobody points at.
        let _ = start_orchestrator_role(state, &project_id, &session_id, &family, &params);
    }
    restore_parked_project_for_new_session(state, db, repository, &project_id)?;
    schedule_presentation_session_delta(state, db, repository, &project_id, &session_id)?;
    Ok(record)
}

/// Starts a newly created Chief session's agent in the background so `/api/chief` answers as soon
/// as the session row and coordinator state are committed.
pub(crate) fn spawn_start_provider(state: &AppState, project_id: &str, session_id: &str) {
    let state = state.clone();
    let project_id = project_id.to_string();
    let session_id = session_id.to_string();
    let _ = std::thread::Builder::new()
        .name("chief-start-provider".to_string())
        .spawn(move || {
            let Ok(db) = database(&state) else {
                return;
            };
            let repository = DomainRepository::new(&db, &state.metadata.server_id);
            let _ = start_provider(&state, &db, &repository, &project_id, &session_id);
        });
}

/// Starts the agent of a session gxserver just created; answers whether it started. GBot chats
/// start the same way (server/src/gbots/session.rs).
pub(crate) fn start_provider(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> bool {
    let context = ZmxServerContext {
        auth_token_file: state.paths.auth_token_file.to_string_lossy().to_string(),
        base_url: format!(
            "http://{}:{}",
            state.config.listeners.local.host, state.config.listeners.local.port
        ),
    };
    let Ok(agent_settings) = read_agent_settings(db) else {
        return false;
    };
    let mut provider_params = Map::new();
    provider_params.insert("projectId".into(), json!(project_id));
    provider_params.insert("sessionId".into(), json!(session_id));
    let started = match dispatch_zmx_lifecycle_endpoint(
        repository,
        "/api/startSessionProvider",
        &provider_params,
        &context,
        &agent_settings,
    ) {
        Ok(_) => true,
        Err(ZmxEndpointError::DependencyUnavailable(_) | ZmxEndpointError::Domain(_)) => false,
    };
    let _ = schedule_presentation_session_delta(state, db, repository, project_id, session_id);
    started
}

/// Moves a coordinator's goal, instructions, memory, standing rules, threads (here and on other
/// computers), the sessions it leads, its work items with their notes and archive, and the record
/// of the guide it last read, from session `old` to session `new`, and drops the old coordinator
/// row. All of it is one transaction: a coordinator reading its
/// guide meanwhile never sees the old row gone with its guide records not yet moved (it would
/// drop them as a removed coordinator's), and a failure moves nothing.
pub(super) fn move_coordinator(
    db: &Connection,
    old: &SessionKey,
    new: &SessionKey,
) -> Result<(), DomainStateError> {
    let sql = |error: rusqlite::Error| DomainStateError {
        code: "internalError",
        message: format!("SQLite Ghostex AI error: {error}"),
    };
    let own_transaction = db.is_autocommit();
    let _threads_guard =
        own_transaction.then(crate::coordinators::CoordinatorThreadsWriteGuard::new);
    let _remote_threads_guard =
        own_transaction.then(crate::coordinators::RemoteThreadsWriteGuard::new);
    let transaction = if own_transaction {
        Some(
            rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
                .map_err(sql)?,
        )
    } else {
        None
    };
    if let Some(mut record) = read_coordinator(db, &old.0, &old.1)? {
        record.project_id = new.0.clone();
        record.session_id = new.1.clone();
        write_coordinator(db, &record)?;
    }
    let params = rusqlite::params![new.0, new.1, old.0, old.1];
    for table in [
        "coordinator_threads",
        "coordinator_remote_threads",
        "coordinator_board_items",
        "coordinator_work_items",
        "coordinator_work_archive",
        "coordinator_coming_pages",
        "coordinator_user_requests",
    ] {
        db.execute(
            &format!(
                "UPDATE {table} SET coordinatorProjectId = ?1, coordinatorSessionId = ?2 \
                 WHERE coordinatorProjectId = ?3 AND coordinatorSessionId = ?4"
            ),
            params,
        )
        .map_err(sql)?;
    }
    db.execute(
        "UPDATE lead_links SET leadProjectId = ?1, leadSessionId = ?2, updatedAt = ?5 \
         WHERE leadProjectId = ?3 AND leadSessionId = ?4",
        rusqlite::params![new.0, new.1, old.0, old.1, now_iso()],
    )
    .map_err(sql)?;
    // The timer and composer must remain in the same chat.
    db.execute(
        "UPDATE agent_reminders SET projectId = ?1, sessionId = ?2, updatedAt = ?5 \
         WHERE projectId = ?3 AND sessionId = ?4 AND status = 'pending'",
        rusqlite::params![new.0, new.1, old.0, old.1, now_iso()],
    )
    .map_err(sql)?;
    db.execute(
        "DELETE FROM coordinators WHERE projectId = ?1 AND sessionId = ?2",
        rusqlite::params![old.0, old.1],
    )
    .map_err(sql)?;
    crate::coordinators::carry_guide_records(db, old, new)?;
    crate::coordinators::carry_item_outcomes(db, old, new)?;
    crate::coordinators::carry_standing_rules(db, old, new)?;
    if let Some(tx) = transaction {
        tx.commit().map_err(sql)?;
    }
    drop(_threads_guard);
    drop(_remote_threads_guard);
    crate::coordinators::note_work_items_written();
    crate::coordinators::note_remote_threads_written();
    Ok(())
}

/// Owner-controlled verified pinned-Chief transition (`ghostex chief handoff`, GitHub #1604).
/// Never spawns a duplicate unpinned Chief; moves threads, items, coming pages, user requests,
/// reminders, and `role:chief` atomically into the pinned Chief slot.
pub(super) fn handoff_chief(
    state: &AppState,
    agent_id: Option<&str>,
    dry_run: bool,
) -> Result<Value, DomainStateError> {
    let db = database(state)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let server_id = state.metadata.server_id.as_str();
    let Some(old) = read_record(&db) else {
        return Err(DomainStateError {
            code: "chiefNeedsAgent",
            message: "Ghostex AI has not been opened yet. Open it and pick its agent first."
                .to_string(),
        });
    };
    let old_key = old.key();
    let old_ref =
        crate::ids::create_global_session_ref(server_id, &old.project_id, &old.session_id);
    let compaction = crate::coordinators::compaction_handoff_status(&db, &repository, &old_key);
    let threads = crate::coordinators::list_threads_for(&db, &old.project_id, &old.session_id)?;
    let remotes = crate::coordinators::list_remote_threads_for(&db, &old_key)?;
    let items = crate::coordinators::list_work_items(&db, &old_key)?;
    let open_items = items
        .iter()
        .filter(|it| it.dropped_at.is_none() && it.finished_at.is_none() && it.status != "finished")
        .count();
    let reminders: usize = db
        .query_row(
            "SELECT COUNT(*) FROM agent_reminders WHERE projectId = ?1 AND sessionId = ?2 AND status = 'pending'",
            rusqlite::params![old.project_id, old.session_id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    if dry_run {
        return Ok(json!({
            "dryRun": true,
            "pinnedTransition": true,
            "roleAddress": "role:chief",
            "current": {
                "projectId": old.project_id,
                "sessionId": old.session_id,
                "globalRef": old_ref,
                "agentId": old.agent_id,
            },
            "targetAgentId": agent_id.unwrap_or(&old.agent_id),
            "counts": {
                "openWorkItems": open_items,
                "localThreads": threads.len(),
                "remoteThreads": remotes.len(),
                "pendingReminders": reminders,
            },
            "compactionPolicy": compaction,
        }));
    }
    let replaced = replace_pinned(state, agent_id, Some(&old_key), Default::default())?;
    let new_project = replaced
        .pointer("/chief/projectId")
        .and_then(Value::as_str)
        .unwrap_or(&old.project_id)
        .to_string();
    let new_session = replaced
        .pointer("/chief/sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let new_ref = crate::ids::create_global_session_ref(server_id, &new_project, &new_session);
    Ok(json!({
        "status": "handedOff",
        "pinnedTransition": true,
        "roleAddress": "role:chief",
        "previous": {
            "projectId": old.project_id,
            "sessionId": old.session_id,
            "globalRef": old_ref,
        },
        "chief": {
            "projectId": new_project,
            "sessionId": new_session,
            "globalRef": new_ref,
            "agentId": agent_id.unwrap_or(&old.agent_id),
        },
        "counts": {
            "openWorkItems": open_items,
            "localThreads": threads.len(),
            "remoteThreads": remotes.len(),
            "pendingReminders": reminders,
        },
        "compactionPolicy": compaction,
        "providerStarted": true,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinators::insert_coordinator;
    use crate::paths::get_gxserver_paths;
    use crate::storage::{initialize_gxserver_storage, open_gxserver_database};

    #[test]
    fn a_move_that_fails_to_carry_the_guide_records_moves_nothing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        let old = ("P1".to_string(), "OLD".to_string());
        let new = ("P1".to_string(), "NEW".to_string());
        insert_coordinator(&db, &old.0, &old.1, "The goal", "").expect("old");
        insert_coordinator(&db, &new.0, &new.1, "", "").expect("new");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES ('coordinatorGuideReads', ?1, '')",
            [json!({ "P1:OLD": "version" }).to_string()],
        )
        .expect("read record");
        db.execute_batch(
            "CREATE TRIGGER refuse_metadata_update BEFORE UPDATE ON metadata \
             BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END; \
             CREATE TRIGGER refuse_metadata_insert BEFORE INSERT ON metadata \
             BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END;",
        )
        .expect("trigger");

        assert!(move_coordinator(&db, &old, &new).is_err());
        let old_record = read_coordinator(&db, &old.0, &old.1).expect("read old");
        assert_eq!(old_record.expect("old row kept").goal, "The goal");
        let new_record = read_coordinator(&db, &new.0, &new.1).expect("read new");
        assert_eq!(new_record.expect("new row").goal, "");
    }

    #[test]
    fn move_coordinator_invalidates_cached_remote_threads() {
        let temp = tempfile::tempdir().expect("tempdir");
        let db_path = temp.path().join("state.db");
        let mut db = Connection::open(&db_path).expect("open db");
        crate::storage::run_gxserver_migrations(&mut db).expect("migrations");
        let old = ("P1".to_string(), "OLD".to_string());
        let new = ("P1".to_string(), "NEW".to_string());
        insert_coordinator(&db, &old.0, &old.1, "Chief", "").expect("old");
        let remote_key = ("S4k".to_string(), "P7".to_string(), "R1".to_string());
        crate::coordinators::link_remote_thread(&db, &remote_key, &old, "Task", "Task")
            .expect("link");

        // Warm the file-backed cache under `old`.
        let before = crate::coordinators::cached_remote_threads_presentation_by_coordinator(&db);
        assert!(before.contains_key(&old));

        move_coordinator(&db, &old, &new).expect("move");
        let after = crate::coordinators::cached_remote_threads_presentation_by_coordinator(&db);
        assert!(!after.contains_key(&old));
        assert!(after.contains_key(&new));
    }

    #[test]
    fn no_chat_shows_the_first_request() {
        use crate::session_chat_queue_runtime::ghostex_mark_check::shows;
        for family in ["claude", "codex"] {
            let first =
                crate::coordinators::orchestrator_first_message(family, CHIEF_FIRST_REQUEST);
            shows(&first, "");
        }
    }
}
