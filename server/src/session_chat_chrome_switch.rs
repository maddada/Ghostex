//! The Mode menu's "Claude in Chrome" switch: one Claude Code chat connects or drops Claude in
//! Chrome, restarting Claude on its own conversation once it is idle.
//!
//! CDXC:SessionChat 2026-11-28 DECISION:
//! GitHub #790 and the user's answers on the Chrome switch page: Q5313 "B. Mode menu" (at the
//! bottom of the Mode pill menu, next to the approval levels), Q5314 "B. Claude in Chrome" with
//! the line "Browser tools for this chat", Q5315 "A. Restart when idle": an idle chat restarts at
//! once keeping its conversation, a busy one shows "Waiting for Claude to be idle" and restarts
//! once the reply ends. The switch starts on when the chat was created with `--chrome` or its
//! account's Claude Code has Chrome on by default (`claudeInChromeDefaultEnabled`), and it is
//! offered on Claude Code chats only, not in a box (which cannot reach this computer's Chrome).
//! WHY: Claude Code connects or drops Chrome only when it starts, so a change needs a restart, the
//! same limit and the same wait as the Mode menu's Full permissions switch
//! (session_chat_mode_restart.rs). The choice is kept on the chat (`CLAUDE_CHROME_KEY`), so every
//! later start, resume, fork and Native/Terminal switch of that one chat passes `--chrome` or
//! `--no-chrome` (acp/claude_chrome.rs). Only the user's own clients turn Chrome on, since it hands
//! Claude their signed-in browser; any client may turn it off or cancel a waiting restart.
//! SEE-ALSO: server/src/acp/claude_chrome.rs, packages/gx-chat-core/src/menus/chrome_switch.rs (the
//! row), apps/desktop/src/app/native_chat/option_menu/render.rs (the desktop's switch),
//! apps/mobile/app/src/chat/native/composer/ModelMenuSheet.tsx (the phone's Mode page).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::http::StatusCode;
use ghostex_gx_protocol::ClaudeChromeSwitch;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::acp::claude_chrome::{chat_starts_with_chrome, CLAUDE_CHROME_KEY};
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::protocol::rpc_success;
use crate::security::Principal;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::session_chat_compacting::SessionChatCompactingPublisher;
use crate::storage::open_gxserver_database;

/// Runtime-settings key holding a waiting restart, a JSON string (`Restart`).
const RESTART_KEY: &str = "sessionChatChromeRestart";
/// How often a waiting restart looks at the agent again.
const POLL: Duration = Duration::from_secs(2);

/// A restart that brings Chrome on or off, as the switch keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Restart {
    #[serde(default)]
    pending: bool,
    /// What the restart brings.
    #[serde(default)]
    on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
    /// While Claude is idle but background shells or monitors hold the restart: how many.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    background_tasks: Option<u32>,
    /// The user pressed Restart now: the restart ends those background tasks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    now: bool,
}

fn read_restart(session: &Value) -> Restart {
    session
        .pointer(&format!("/runtimeSettings/{RESTART_KEY}"))
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

fn runtime(session: &Value) -> Option<&Map<String, Value>> {
    session.get("runtimeSettings").and_then(Value::as_object)
}

/// Whether this chat has the switch: Claude Code, not in a box.
fn offered(session: &Value) -> bool {
    crate::agents::identity::normalize_agent_id(
        crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
    )
    .as_deref()
        == Some("claude")
        && !crate::agentbox::is_agentbox_session(session)
}

/// The switch as the Mode menu shows it.
pub(crate) fn switch_state(session: &Value) -> ClaudeChromeSwitch {
    if !offered(session) {
        return ClaudeChromeSwitch::default();
    }
    let restart = read_restart(session);
    ClaudeChromeSwitch {
        offered: true,
        on: if restart.pending {
            restart.on
        } else {
            chat_starts_with_chrome(runtime(session))
        },
        pending: restart.pending,
        failed: restart.failed,
        background_tasks: restart.background_tasks.filter(|_| restart.pending),
    }
}

/// The queue snapshot's reading of the switch, so it rides every frame (session_chat_queue.rs).
pub(crate) fn read_switch(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> ClaudeChromeSwitch {
    let json_column = |row: &rusqlite::Row<'_>, index: usize| -> Value {
        row.get::<_, String>(index)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or(Value::Null)
    };
    db.query_row(
        "SELECT agentId, launchSettingsJson, runtimeSettingsJson FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
        rusqlite::params![project_id, session_id],
        |row| {
            Ok(json!({
                "projectId": project_id,
                "sessionId": session_id,
                "agentId": row.get::<_, Option<String>>(0)?,
                "launchSettings": json_column(row, 1),
                "runtimeSettings": json_column(row, 2),
            }))
        },
    )
    .map(|session| switch_state(&session))
    .unwrap_or_default()
}

fn running_restarts() -> &'static Mutex<HashSet<String>> {
    static RUNNING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    RUNNING.get_or_init(Mutex::default)
}

/// Writes the switch's state over the stored one (`Restart::default()` removes it). The waiting
/// loop writes with `only_if_present`, so a restart the user cancelled meanwhile stays cancelled.
fn write_restart(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    restart: &Restart,
    only_if_present: bool,
) {
    let publisher = SessionChatCompactingPublisher::new(state);
    match serde_json::to_string(restart)
        .ok()
        .filter(|_| restart != &Restart::default())
    {
        Some(raw) => {
            publisher.replace_marker(project_id, session_id, RESTART_KEY, &raw, only_if_present)
        }
        None => publisher.publish_marker(project_id, session_id, RESTART_KEY, None),
    };
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
}

/// Keeps the chat's own choice, which every later launch of it reads (acp/claude_chrome.rs).
fn write_choice(state: &AppState, project_id: &str, session_id: &str, on: bool) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, ?3, json(?4)), updatedAt = ?5 WHERE projectId = ?1 AND sessionId = ?2",
        rusqlite::params![
            project_id,
            session_id,
            format!("$.{CLAUDE_CHROME_KEY}"),
            if on { "true" } else { "false" },
            crate::domain::now_iso(),
        ],
    )
    .is_ok_and(|changed| changed == 1)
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

/// `/api/setSessionClaudeChrome`: `{projectId, sessionId, on}` moves the switch. Back to what the
/// chat already runs with cancels a waiting restart. `{projectId, sessionId, now: true}` is the
/// Mode menu's Restart now: a restart waiting on background tasks happens at once, ending them.
pub(crate) async fn handle_set_session_claude_chrome_http(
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
                "setSessionClaudeChrome requires projectId and sessionId.",
            ));
        }
        let restart_now_asked = params.get("now").and_then(Value::as_bool) == Some(true);
        let on = params.get("on").and_then(Value::as_bool);
        if on.is_none() && !restart_now_asked {
            return Err(DomainStateError::bad_request(
                "setSessionClaudeChrome requires on: true or false.",
            ));
        }
        let session = read_session(state, &project_id, &session_id)
            .ok_or_else(|| DomainStateError::not_found("Session not found."))?;
        if restart_now_asked {
            if !is_users_own_client(caller) {
                return Err(DomainStateError::bad_request(
                    "Only you can restart Claude now, from its Mode menu.",
                ));
            }
            let restart = read_restart(&session);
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
        let on = on.unwrap_or_default();
        if !offered(&session) {
            return Err(DomainStateError::bad_request(
                "Claude in Chrome is only for Claude Code chats that run on this computer.",
            ));
        }
        if on == chat_starts_with_chrome(runtime(&session)) {
            write_restart(state, &project_id, &session_id, &Restart::default(), false);
            return Ok(answer(state, &project_id, &session_id));
        }
        if on && !is_users_own_client(caller) {
            return Err(DomainStateError::bad_request(
                "Only you can connect Chrome to a chat, from its Mode menu.",
            ));
        }
        // A chat that isn't running (a sleeping Native chat) has nothing to restart: it starts
        // with the choice when it wakes, so the switch settles here and the answer says so.
        if session["lifecycleState"].as_str() != Some("running") {
            write_choice(state, &project_id, &session_id, on);
            write_restart(state, &project_id, &session_id, &Restart::default(), false);
            return Ok(answer(state, &project_id, &session_id));
        }
        write_restart(
            state,
            &project_id,
            &session_id,
            &Restart {
                pending: true,
                on,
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

/// The answer to a move of the switch: `pending` and `on` (read by chat cores before 2026-12-11),
/// and `claudeChrome`, the switch as gxserver now holds it, which a chat core adopts at once.
///
/// CDXC:SessionChat 2026-12-11 WHY:
/// User, of a Native ShortPoint chat whose pill said "Chrome on when idle" and whose switch said
/// "Waiting for Claude to be idle" while the chat was Idle: "no idea why this happens even full
/// reload doesn't fix it". gxserver had saved the choice and dropped the wait the moment the chat
/// went to sleep, but a sleeping chat has no follower, so no frame ever told the chat, and its saved
/// copy kept the "pending" frame it got while the chat was awake. The answer now carries the
/// switch's real state, so a chat core never waits on a guess (packages/gx-chat-core/src/menus/
/// chrome_switch.rs `settled`), and a chat reopened without a live stream takes it from its read
/// (session/events.rs `light_seed_settled`).
fn answer(state: &AppState, project_id: &str, session_id: &str) -> Value {
    let switch = read_session(state, project_id, session_id)
        .map(|session| switch_state(&session))
        .unwrap_or_default();
    json!({ "pending": switch.pending, "on": switch.on, "claudeChrome": switch })
}

/// The user's own clients: the desktop app, a paired phone, the CLI in their terminal.
fn is_users_own_client(caller: &Principal) -> bool {
    matches!(
        caller,
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
    )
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
            .is_some_and(|session| read_restart(&session).pending)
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

/// Waits until Claude is idle and restarts it with the switch's choice. `Ok` also when the user
/// moved the switch back meanwhile. `Err` says why it did not happen, in the user's words.
///
/// CDXC:SessionChat 2026-12-07 DECISION:
/// User, of a coordinator whose pill said "Chrome on when idle" for hours: "this never finished
/// even tho im on a coordinator and it already went idle many times / pls fix". A coordinator is
/// not held for coordinating threads: they run in their own sessions, so a restart between turns
/// does not touch them (the Native switch's rule, `background_work_a_restart_would_end`). Only
/// background shells or monitors of Claude's own hold it, and then the pill says how many and the
/// menu offers Restart now, which ends them; it never waits without saying why.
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
        let restart = read_restart(&session);
        if !restart.pending {
            return Ok(());
        }
        // A chat that isn't running starts with the choice the next time it wakes.
        if session["lifecycleState"].as_str() != Some("running") {
            write_choice(state, project_id, session_id, restart.on);
            write_restart(state, project_id, session_id, &Restart::default(), false);
            return Ok(());
        }
        let target = match crate::session_chat_send::resolve_session_chat_send_target(
            state,
            &params,
            "chromeRestart",
        ) {
            Ok(target) => target,
            Err(error) if error.code == "internalError" => {
                tokio::time::sleep(POLL).await;
                continue;
            }
            Err(_) => return Err("the chat was closed".to_string()),
        };
        if !crate::session_chat_queue_runtime::can_start_on_its_conversation(state, &target.session)
            .await
        {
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
        let background_tasks = if busy || restart.now {
            None
        } else {
            crate::session_chat_queue_runtime::background_tasks_a_restart_would_end(&target).await
        };
        if !busy && background_tasks.is_none() {
            return restart_now(state, project_id, session_id, restart.on).await;
        }
        if background_tasks != restart.background_tasks {
            write_restart(
                state,
                project_id,
                session_id,
                &Restart {
                    background_tasks,
                    ..restart
                },
                true,
            );
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn restart_now(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    on: bool,
) -> Result<(), String> {
    let before = read_session(state, project_id, session_id)
        .and_then(|session| crate::acp::claude_chrome::claude_chrome_choice(runtime(&session)));
    write_choice(state, project_id, session_id, on);
    if let Err(failure) =
        crate::session_chat_queue_runtime::cycle_session_explained(state, project_id, session_id)
            .await
    {
        match before {
            Some(previous) => write_choice(state, project_id, session_id, previous),
            None => remove_choice(state, project_id, session_id),
        };
        return Err(format!("Ghostex couldn't restart Claude: {failure}"));
    }
    crate::session_chat_agent_restart::note_agent_restarted(state, project_id, session_id);
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        if on {
            "sessionAgentRestartedWithChrome"
        } else {
            "sessionAgentRestartedWithoutChrome"
        },
        project_id,
        session_id,
        if on {
            "Restarted Claude on its own conversation with Claude in Chrome, as the user asked in the Mode menu."
        } else {
            "Restarted Claude on its own conversation without Claude in Chrome, as the user asked in the Mode menu."
        },
        &[],
    );
    write_restart(state, project_id, session_id, &Restart::default(), false);
    Ok(())
}

fn remove_choice(state: &AppState, project_id: &str, session_id: &str) -> bool {
    SessionChatCompactingPublisher::new(state).publish_marker(
        project_id,
        session_id,
        CLAUDE_CHROME_KEY,
        None,
    )
}
