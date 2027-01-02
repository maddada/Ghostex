//! The Mode menu's "Restart in Bypass when idle" switch: a Claude started without Bypass is
//! restarted on its own conversation, in Bypass, once it is idle, and keeps starting in Bypass.
//!
//! CDXC:SessionChat 2026-11-14 DECISION:
//! User, of the greyed Bypass row's "This session wasn't started with the skip-permissions flag…" line: "the message we have now for bypass permissions sucks. and we need to have a toggle right there and the user can pick 'reload with bypass permissions when agent is idle' so we apply bypass permissions". Beside a greyed Bypass, the Mode menu has a switch; turned on, the agent restarts in Bypass as soon as it is idle (at once when it already is), resumes its own conversation, and every later start of that one chat starts in Bypass too (`START_IN_BYPASS_KEY`, read by agents/resume_plan.rs). Turning it off before then cancels it. Only that one chat changes: no setting, no other session. The restart never cuts into work: it waits while the agent works, compacts, asks something or runs background tasks, and while messages wait in the queue. Only the user's own clients turn it on (the desktop app, a paired phone, the CLI in their terminal); an agent's own token, another computer and a Collab guest are refused, while any client may cancel.
//! WHY: Accept all has no rule about who may turn it on (unlike Trust project folders automatically, packages/settings-catalog/src/folder_trust.rs), and the menu could already pick Bypass for a Claude that allows it, so this is the same choice made one restart later. Side chats and read-only coordinator threads start in their own restricted modes on every launch, so they are not offered it.
//! SEE-ALSO: server/src/session_chat_mode_availability.rs (the greyed row and this switch's state), packages/gx-chat-core/src/menus/option_menus.rs (the menu rows), apps/desktop/src/app/native_chat/option_menu/render.rs (the switch), server/src/agents/bypass_consent.rs (Claude's warning, accepted for a bypass launch).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::http::StatusCode;
use ghostex_gx_protocol::ModeRestart;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::session_chat_compacting::SessionChatCompactingPublisher;
use crate::storage::open_gxserver_database;

/// Runtime-settings key holding the switch's state, a JSON string (`Restart`).
pub(crate) const RESTART_KEY: &str = "sessionChatBypassRestart";
/// Runtime-settings key that makes every launch of this chat's Claude start in Bypass.
pub(crate) const START_IN_BYPASS_KEY: &str = "sessionChatStartInBypass";
const START_IN_BYPASS_ON: &str = "on";
/// How often a waiting restart looks at the agent again.
const POLL: Duration = Duration::from_secs(2);

/// Whether this chat's Claude starts in Bypass on every launch, because the user restarted it in
/// Bypass from the Mode menu.
pub(crate) fn starts_in_bypass(runtime_settings: &Map<String, Value>) -> bool {
    runtime_settings
        .get(START_IN_BYPASS_KEY)
        .and_then(Value::as_str)
        == Some(START_IN_BYPASS_ON)
}

/// The switch's state as gxserver keeps it: what the menu shows (`ModeRestart`) and whether the
/// user pressed Restart now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Restart {
    #[serde(default)]
    pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
    /// While the agent is idle but background shells or monitors hold the restart: how many.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    background_tasks: Option<u32>,
    /// The user pressed Restart now: the restart ends those background tasks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    now: bool,
}

fn read_stored(session: &Value) -> Restart {
    session
        .pointer(&format!("/runtimeSettings/{RESTART_KEY}"))
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

/// The switch's state, as the menu shows it.
pub(crate) fn read_restart(session: &Value) -> ModeRestart {
    let stored = read_stored(session);
    ModeRestart {
        pending: stored.pending,
        failed: stored.failed,
        background_tasks: stored.background_tasks.filter(|_| stored.pending),
    }
}

/// Whether a restart can bring Bypass to this Claude: never a side chat or a read-only thread,
/// which start in their own restricted modes on every launch, nor a box session.
pub(crate) fn restart_offered(session: &Value) -> bool {
    let runtime = session.get("runtimeSettings").and_then(Value::as_object);
    crate::side_chats::parent_of(session).is_none()
        && !crate::coordinators::is_read_only_thread(runtime)
        && crate::agentbox::refuse_for_agentbox_session(session, "").is_ok()
}

fn running_restarts() -> &'static Mutex<HashSet<String>> {
    static RUNNING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    RUNNING.get_or_init(Mutex::default)
}

fn write(state: &AppState, project_id: &str, session_id: &str, key: &str, value: Option<&str>) {
    SessionChatCompactingPublisher::new(state).publish_marker(project_id, session_id, key, value);
}

/// Every later start of this chat's Claude is in Bypass.
pub(crate) async fn start_in_bypass(state: &AppState, project_id: &str, session_id: &str) {
    write(
        state,
        project_id,
        session_id,
        START_IN_BYPASS_KEY,
        Some(START_IN_BYPASS_ON),
    );
    take_saved_level_away(state, project_id, session_id).await;
}

/// The user's restart in Bypass is a later pick than a level saved for this Terminal chat, as another
/// mode in its Mode menu is. A lower level picked since took the switch away again, and stays.
async fn take_saved_level_away(state: &AppState, project_id: &str, session_id: &str) {
    if read_session(state, project_id, session_id)
        .as_ref()
        .and_then(|session| session["runtimeSettings"].as_object())
        .is_some_and(starts_in_bypass)
    {
        let _ = crate::acp::channel::let_terminal_follow_again(state, project_id, session_id).await;
    }
}

/// Writes the switch's state over the stored one (`Restart::default()` removes it). The waiting
/// loop writes with `only_if_present`, so a restart the user turned off meanwhile stays off.
fn write_restart(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    restart: &Restart,
    only_if_present: bool,
) {
    match serde_json::to_string(restart)
        .ok()
        .filter(|_| restart != &Restart::default())
    {
        Some(raw) => {
            SessionChatCompactingPublisher::new(state).replace_marker(
                project_id,
                session_id,
                RESTART_KEY,
                &raw,
                only_if_present,
            );
        }
        None => write(state, project_id, session_id, RESTART_KEY, None),
    }
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
}

/// The answer to a move of the switch: `pending` (read by chat cores before 2026-12-11) and
/// `restart`, the switch as gxserver now holds it, which a chat core adopts at once.
///
/// CDXC:SessionChat 2026-12-11 WHY:
/// User, of a Native chat whose Mode switch said "Waiting for Claude to be idle" while the chat was
/// Idle: "no idea why this happens even full reload doesn't fix it". gxserver had saved the choice
/// and dropped the wait the moment the chat went to sleep, but a sleeping chat has no follower, so
/// no frame ever told the chat, and its saved copy kept the "pending" frame it got while the chat
/// was awake. The answer carries the switch's real state, so a chat core never waits on a guess.
fn answer(state: &AppState, project_id: &str, session_id: &str) -> Value {
    let restart = read_session(state, project_id, session_id)
        .map(|session| read_restart(&session))
        .unwrap_or_default();
    json!({ "pending": restart.pending, "restart": restart })
}

/// The user's own clients: the desktop app, a paired phone, the CLI in their terminal.
fn is_users_own_client(caller: &Principal) -> bool {
    matches!(
        caller,
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
    )
}

fn read_session(state: &AppState, project_id: &str, session_id: &str) -> Option<Value> {
    try_read_session(state, project_id, session_id)
        .ok()
        .flatten()
}

/// The session, `Ok(None)` when it is gone, `Err` when the database did not answer (busy, or out
/// of file handles), which the waiting loop treats as "look again" rather than "gone".
fn try_read_session(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<Option<Value>, ()> {
    let db = open_gxserver_database(&state.paths).map_err(|_| ())?;
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(project_id, session_id)
        .map_err(|_| ())
}

/// `/api/restartSessionInMode`: `{projectId, sessionId, mode: "bypass", enabled}` turns the
/// switch on or off. `{projectId, sessionId, mode: "bypass", now: true}` is the Mode menu's
/// Restart now: a restart waiting on background tasks happens at once, ending them.
pub(crate) async fn handle_restart_session_in_mode_http(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let outcome = async {
        let params = read_domain_rpc_params(body)?;
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let (project_id, session_id) = (text("projectId"), text("sessionId"));
        if project_id.is_empty() || session_id.is_empty() {
            return Err(DomainStateError::bad_request(
                "restartSessionInMode requires projectId and sessionId.",
            ));
        }
        if text("mode") != "bypass" {
            return Err(DomainStateError::bad_request(
                "Only Full permissions can be turned on with a restart.",
            ));
        }
        let enabled = params.get("enabled").and_then(Value::as_bool) == Some(true);
        let session = read_session(state, &project_id, &session_id)
            .ok_or_else(|| DomainStateError::not_found("Session not found."))?;
        if params.get("now").and_then(Value::as_bool) == Some(true) {
            if !is_users_own_client(caller) {
                return Err(DomainStateError::bad_request(
                    "Only you can restart Claude now, from its Mode menu.",
                ));
            }
            let restart = read_stored(&session);
            if !restart.pending {
                return Err(DomainStateError::bad_request(
                    "No restart is waiting for this chat.",
                ));
            }
            write_restart(
                state,
                &project_id,
                &session_id,
                &Restart {
                    now: true,
                    ..restart
                },
                true,
            );
            spawn_restart(state, &project_id, &session_id);
            return Ok(json!({ "pending": true, "now": true }));
        }
        if !enabled {
            write_restart(state, &project_id, &session_id, &Restart::default(), false);
            return Ok(answer(state, &project_id, &session_id));
        }
        if !is_users_own_client(caller) {
            return Err(DomainStateError::bad_request(
                "Only you can turn on Full permissions for a chat, from its Mode menu.",
            ));
        }
        if !crate::session_chat_mode_availability::bypass_restart_offered(&session) {
            return Err(DomainStateError::bad_request(
                "This Claude can't be restarted in Full permissions.",
            ));
        }
        // A chat that isn't running (a sleeping Native chat) starts in Bypass when it wakes: the
        // switch settles here (`answer`).
        if session["lifecycleState"].as_str() != Some("running") {
            start_in_bypass(state, &project_id, &session_id).await;
            write_restart(state, &project_id, &session_id, &Restart::default(), false);
            return Ok(answer(state, &project_id, &session_id));
        }
        write_restart(
            state,
            &project_id,
            &session_id,
            &Restart {
                pending: true,
                ..Restart::default()
            },
            false,
        );
        spawn_restart(state, &project_id, &session_id);
        Ok(answer(state, &project_id, &session_id))
    }
    .await;
    match outcome {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

/// gxserver start: the restarts that were waiting when it stopped wait again.
pub(crate) fn resume_waiting_restarts(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let Ok(mut statement) = db.prepare(
        "SELECT projectId, sessionId FROM sessions WHERE json_extract(runtimeSettingsJson, ?1) IS NOT NULL",
    ) else {
        return;
    };
    let waiting: Vec<(String, String)> = statement
        .query_map([format!("$.{RESTART_KEY}")], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default();
    for (project_id, session_id) in waiting {
        if read_session(state, &project_id, &session_id)
            .is_some_and(|session| read_stored(&session).pending)
        {
            spawn_restart(state, &project_id, &session_id);
        }
    }
}

fn spawn_restart(state: &AppState, project_id: &str, session_id: &str) {
    let key = format!("{project_id}|{session_id}");
    if !running_restarts()
        .lock()
        .is_ok_and(|mut running| running.insert(key.clone()))
    {
        return;
    }
    let state = state.clone();
    let (project_id, session_id) = (project_id.to_string(), session_id.to_string());
    tokio::spawn(async move {
        if let Err(why) = restart_when_idle(&state, &project_id, &session_id).await {
            write_restart(
                &state,
                &project_id,
                &session_id,
                &Restart {
                    failed: Some(why),
                    ..Restart::default()
                },
                true,
            );
        }
        if let Ok(mut running) = running_restarts().lock() {
            running.remove(&key);
        }
    });
}

/// Waits until the agent is idle and restarts it in Bypass. `Ok` also when the user turned the
/// switch off meanwhile. `Err` says why it did not happen, in the user's words.
///
/// CDXC:SessionChat 2026-12-07 DECISION:
/// User, of a coordinator whose pill waited on a restart for hours: "this never finished even tho
/// im on a coordinator and it already went idle many times / pls fix". A coordinator is not held
/// for coordinating threads: they run in their own sessions, so a restart between turns does not
/// touch them (`background_work_a_restart_would_end`). Only background shells or monitors of
/// Claude's own hold it, and then the pill says how many and the menu offers Restart now, which
/// ends them; it never waits without saying why.
async fn restart_when_idle(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<(), String> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    loop {
        // A database that did not answer this time is asked again on the next look; before, the
        // wait ended there and left the switch waiting with nothing behind it.
        let session = match try_read_session(state, project_id, session_id) {
            Ok(Some(session)) => session,
            Ok(None) => return Ok(()),
            Err(()) => {
                tokio::time::sleep(POLL).await;
                continue;
            }
        };
        let stored = read_stored(&session);
        if !stored.pending {
            return Ok(());
        }
        // A chat that isn't running starts in Bypass the next time it wakes; nothing to restart.
        if session["lifecycleState"].as_str() != Some("running") {
            start_in_bypass(state, project_id, session_id).await;
            write_restart(state, project_id, session_id, &Restart::default(), false);
            return Ok(());
        }
        let target = match crate::session_chat_send::resolve_session_chat_send_target(
            state,
            &params,
            "bypassRestart",
        ) {
            Ok(target) => target,
            Err(error) if error.code == "internalError" => {
                tokio::time::sleep(POLL).await;
                continue;
            }
            Err(_) => return Err("the chat was closed".to_string()),
        };
        if !crate::session_chat_queue_runtime::has_conversation_to_resume(&target.session).await {
            return Err(
                "Claude has nothing to come back to yet. Send it a message first".to_string(),
            );
        }
        let busy = crate::session_chat_queue_runtime::agent_is_busy(&target.session).await
            || open_gxserver_database(&state.paths).is_ok_and(|db| {
                crate::session_chat_queue::session_has_pending_session_chat_queue(
                    &db, project_id, session_id,
                )
            });
        let background_tasks = if busy || stored.now {
            None
        } else {
            crate::session_chat_queue_runtime::background_tasks_a_restart_would_end(&target).await
        };
        if !busy && background_tasks.is_none() {
            return restart(state, project_id, session_id).await;
        }
        if background_tasks != stored.background_tasks {
            write_restart(
                state,
                project_id,
                session_id,
                &Restart {
                    background_tasks,
                    ..stored
                },
                true,
            );
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn restart(state: &AppState, project_id: &str, session_id: &str) -> Result<(), String> {
    write(
        state,
        project_id,
        session_id,
        START_IN_BYPASS_KEY,
        Some(START_IN_BYPASS_ON),
    );
    if let Err(failure) =
        crate::session_chat_queue_runtime::cycle_session_explained(state, project_id, session_id)
            .await
    {
        write(state, project_id, session_id, START_IN_BYPASS_KEY, None);
        return Err(format!("Ghostex couldn't restart Claude: {failure}"));
    }
    take_saved_level_away(state, project_id, session_id).await;
    crate::session_chat_agent_restart::note_agent_restarted(state, project_id, session_id);
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        "sessionAgentRestartedInBypass",
        project_id,
        session_id,
        "Restarted Claude on its own conversation in Full permissions, as the user asked in the Mode menu.",
        &[],
    );
    write_restart(state, project_id, session_id, &Restart::default(), false);
    Ok(())
}
