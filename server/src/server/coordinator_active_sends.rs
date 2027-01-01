//! The coordinator supervisor's own messages: a changed scope told to an item's workers, items
//! that became ready to start, a standing rule that fired, a wait that came due. Each is kept
//! until it is delivered.
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! These were queued in memory and tried once, with the outcome dropped. `item scope` answered
//! "scopePushedTo" and the worker kept building the old scope whenever its computer was offline at
//! that moment or gxserver restarted first; a due wait was marked as announced before its one
//! try. They are rows of `metadata` now, tried again until they go under the same send id (so the
//! send ledger delivers one once), and a scope change that stays undelivered is said to the
//! coordinator, which can then act on it.
//! SEE-ALSO: coordinator_report_retry.rs (thread reports have no outbox: each tick reads them anew).

use super::*;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::coordinator_runtime::{now_ms, send_to_coordinator, RETRY_DELAYS_MS};
use crate::coordinators::{self, SessionKey};
use ghostex_gx_chat_core::session::appended_notes::{system_message, with_system_notes};

const KEY_PREFIX: &str = "coordinatorActiveSend:";
const MAX_KEPT: usize = 256;
/// Ends the id of a message sent a second time.
const AGAIN: &str = ":again";
/// The wait once `RETRY_DELAYS_MS` ran through.
const SLOW_RETRY_MS: i64 = 5 * 60_000;
/// How long an undelivered scope change waits before its coordinator hears about it.
const TELL_COORDINATOR_AFTER_MS: i64 = 10 * 60_000;
/// How long a message is worth delivering: a wake is about now, a scope holds until it changes.
const WAKE_KEPT_MS: i64 = 24 * 60 * 60_000;
const SCOPE_KEPT_MS: i64 = 7 * WAKE_KEPT_MS;
/// The check for items nobody works on and the scout say it anew every half hour.
const REPEATING_WAKE_KEPT_MS: i64 = 30 * 60_000;

/// One wake or worker scope update, sent on the supervisor loop's next tick.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingActiveSend {
    pub(crate) target: SessionKey,
    pub(crate) remote_server_id: Option<String>,
    pub(crate) message: String,
    pub(crate) request_id: String,
    /// `(coord, item_number, thread_key, scope_version)` recorded once delivered.
    pub(crate) scope_sync: Option<(SessionKey, i64, String, u32)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Kept {
    send: PendingActiveSend,
    queued_at_ms: i64,
    #[serde(default)]
    failures: usize,
    #[serde(default)]
    retry_at_ms: i64,
    #[serde(default)]
    told_coordinator: bool,
    #[serde(skip)]
    in_flight: bool,
}

/// How one try ended.
enum Tried {
    Delivered,
    /// Nothing says it can't go later.
    Failed(String),
    /// gxserver restarted in the middle of an earlier try and the chat does not show the message.
    Unknown,
}

#[derive(Default)]
struct Outbox {
    loaded: bool,
    kept: Vec<Kept>,
}

fn outbox() -> std::sync::MutexGuard<'static, Outbox> {
    static OUTBOX: std::sync::OnceLock<Mutex<Outbox>> = std::sync::OnceLock::new();
    OUTBOX
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write(db: &rusqlite::Connection, kept: &Kept) {
    let Ok(value) = serde_json::to_string(kept) else {
        return;
    };
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![
            format!("{KEY_PREFIX}{}", kept.send.request_id),
            value,
            coordinators::now_iso()
        ],
    );
}

fn forget(db: &rusqlite::Connection, request_id: &str) {
    let _ = db.execute(
        "DELETE FROM metadata WHERE key = ?1",
        params![format!("{KEY_PREFIX}{request_id}")],
    );
}

/// Reads what an earlier run left, once.
fn load(db: &rusqlite::Connection, outbox: &mut Outbox) {
    if std::mem::replace(&mut outbox.loaded, true) {
        return;
    }
    let Ok(mut statement) =
        db.prepare("SELECT value FROM metadata WHERE key LIKE ?1 ORDER BY updatedAt")
    else {
        return;
    };
    let rows = statement.query_map(params![format!("{KEY_PREFIX}%")], |row| {
        row.get::<_, String>(0)
    });
    for value in rows.into_iter().flatten().flatten() {
        let Ok(kept) = serde_json::from_str::<Kept>(&value) else {
            continue;
        };
        if !outbox
            .kept
            .iter()
            .any(|known| known.send.request_id == kept.send.request_id)
        {
            outbox.kept.push(kept);
        }
    }
}

/// The item and worker a scope update is for, whatever its version.
fn scope_of(send: &PendingActiveSend) -> Option<(&SessionKey, i64, &str)> {
    send.scope_sync
        .as_ref()
        .map(|(coordinator, item, thread, _)| (coordinator, *item, thread.as_str()))
}

/// Keeps `send` and sends it on the supervisor loop's next tick.
pub(crate) fn enqueue_active_send(db: &rusqlite::Connection, send: PendingActiveSend) {
    let mut outbox = outbox();
    load(db, &mut outbox);
    if outbox
        .kept
        .iter()
        .any(|known| known.send.request_id == send.request_id)
    {
        return;
    }
    // A newer scope replaces one the worker never got.
    if let Some(scope) = scope_of(&send) {
        outbox.kept.retain(|known| {
            let replaced = !known.in_flight && scope_of(&known.send) == Some(scope);
            if replaced {
                forget(db, &known.send.request_id);
            }
            !replaced
        });
    }
    if outbox.kept.len() >= MAX_KEPT {
        return;
    }
    let kept = Kept {
        send,
        queued_at_ms: now_ms(),
        failures: 0,
        retry_at_ms: 0,
        told_coordinator: false,
        in_flight: false,
    };
    write(db, &kept);
    outbox.kept.push(kept);
}

/// Whether a scope update still has a worker to tell. Sending to a thread marked done would open
/// it again.
fn still_wanted(db: &rusqlite::Connection, send: &PendingActiveSend) -> bool {
    let Some((coordinator, item, _)) = scope_of(send) else {
        return true;
    };
    let open = match &send.remote_server_id {
        Some(server_id) => coordinators::read_remote_thread(
            db,
            &(
                server_id.clone(),
                send.target.0.clone(),
                send.target.1.clone(),
            ),
        )
        .map(|thread| thread.is_none_or(|thread| thread.resolved_at.is_none())),
        None => coordinators::read_thread(db, &send.target.0, &send.target.1)
            .map(|thread| thread.is_none_or(|thread| !thread.is_resolved())),
    };
    let item_open = coordinators::list_work_items(db, coordinator).map(|items| {
        items.iter().any(|known| {
            known.number == item && known.finished_at.is_none() && known.dropped_at.is_none()
        })
    });
    // A read that failed decides nothing.
    open.unwrap_or(true) && item_open.unwrap_or(true)
}

/// The kept messages to try now.
pub(super) fn take_due_active_sends(db: &rusqlite::Connection) -> Vec<PendingActiveSend> {
    let now = now_ms();
    // One for a coordinator on its way to another computer waits until it arrived, and follows it.
    let Ok(on_their_way) = crate::coordinator_move::on_their_way(db) else {
        return Vec::new();
    };
    let mut outbox = outbox();
    load(db, &mut outbox);
    let mut due = Vec::new();
    outbox.kept.retain_mut(|kept| {
        // A scout's summary was written while its coordinator may have got a message from the user or
        // begun to compact: it waits as a report does.
        let held = kept.send.request_id.starts_with("scout:")
            && super::coordinator_compaction::is_holding_reports(&kept.send.target);
        let waits = held
            || kept.send.remote_server_id.is_none() && on_their_way.contains(&kept.send.target);
        if kept.in_flight || kept.retry_at_ms > now || waits {
            return true;
        }
        let kept_for = match kept.send.scope_sync {
            Some(_) => SCOPE_KEPT_MS,
            None if ["pipeline-unowned:", "scout:"]
                .iter()
                .any(|kind| kept.send.request_id.starts_with(kind)) =>
            {
                REPEATING_WAKE_KEPT_MS
            }
            None => WAKE_KEPT_MS,
        };
        if now - kept.queued_at_ms > kept_for
            || (kept.failures > 0 && !still_wanted(db, &kept.send))
        {
            forget(db, &kept.send.request_id);
            return false;
        }
        kept.in_flight = true;
        due.push(kept.send.clone());
        true
    });
    due
}

/// Whether a send was refused because gxserver restarted in the middle of it and the chat does
/// not show the message.
fn outcome_unknown(error: &str) -> bool {
    // The code travels in a local refusal's body; another computer's keeps only its words.
    error.contains(crate::session_chat_send_requests::SEND_OUTCOME_UNKNOWN)
        || error.contains("restarted while this message was being sent")
}

/// A message sent again under its second id, with a hidden note for the agent. The note goes last:
/// a report's first words are what makes it a card.
fn said_again(message: &str) -> String {
    with_system_notes(
        message,
        &["Ghostex restarted while it was sending this, so you may have it already."],
    )
}

/// Sends `message` under `request_id`, and once more under a second id when a restart cut the
/// first try off: that id is refused for a day, so the retries of a report would never get it
/// through. Hearing a report twice costs a line.
pub(super) async fn send_settled(
    state: &Arc<AppState>,
    target: &SessionKey,
    message: &str,
    request_id: &str,
) -> Result<(), String> {
    match send_to_coordinator(state, target, message, request_id).await {
        Err(error) if outcome_unknown(&error) => {
            let again = format!("{request_id}{AGAIN}");
            match send_to_coordinator(state, target, &said_again(message), &again).await {
                // Cut off twice: one of the two is as good as there.
                Err(error) if outcome_unknown(&error) => Ok(()),
                sent => sent,
            }
        }
        sent => sent,
    }
}

/// A message to a coordinator or worker that did not go this time and is tried again.
pub(super) fn log_deferred(
    state: &AppState,
    target: &SessionKey,
    request_id: &str,
    computer: Option<&str>,
    error: &str,
) {
    let error: String = error.chars().take(300).collect();
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "coordinatorMessageDeferred".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error),
        details: Some(json!({
            "projectId": target.0,
            "sessionId": target.1,
            "sendRequestId": request_id,
            "computer": computer,
        })),
    });
}

async fn try_send(state: &Arc<AppState>, active: &PendingActiveSend) -> Tried {
    let outcome = if let Some(server_id) = active.remote_server_id.clone() {
        let active = active.clone();
        tokio::task::spawn_blocking(move || {
            let computer = crate::connected_computers::find(&server_id)
                .filter(|computer| computer.agent_access && computer.waiting.is_none())
                .ok_or_else(|| "its computer is not connected".to_string())?;
            crate::gbots::call_computer(
                &computer,
                "/api/sendSessionChatMessage",
                json!({
                    "projectId": active.target.0,
                    "sessionId": active.target.1,
                    "text": active.message,
                    "sendRequestId": active.request_id,
                }),
            )
            .map(|_| ())
            .map_err(|error| error.message)
        })
        .await
        .unwrap_or_else(|error| Err(error.to_string()))
    } else {
        send_to_coordinator(state, &active.target, &active.message, &active.request_id).await
    };
    match outcome {
        Ok(()) => Tried::Delivered,
        Err(error) if outcome_unknown(&error) => Tried::Unknown,
        Err(error) => Tried::Failed(error),
    }
}

/// Tries one message [`take_due_active_sends`] handed out and settles its row.
pub(super) async fn deliver_active_send(state: &Arc<AppState>, active: PendingActiveSend) {
    let tried = try_send(state, &active).await;
    let settle_state = state.clone();
    let _ = tokio::task::spawn_blocking(move || settle(&settle_state, &active, tried)).await;
}

fn settle(state: &AppState, active: &PendingActiveSend, tried: Tried) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        // The row stays; the next tick tries it again under the same id.
        if let Some(kept) = outbox()
            .kept
            .iter_mut()
            .find(|kept| kept.send.request_id == active.request_id)
        {
            kept.in_flight = false;
            kept.retry_at_ms = now_ms() + RETRY_DELAYS_MS[0];
        }
        return;
    };
    let now = now_ms();
    let mut outbox = outbox();
    let Some(at) = outbox
        .kept
        .iter()
        .position(|kept| kept.send.request_id == active.request_id)
    else {
        return;
    };
    let error = match tried {
        Tried::Delivered => {
            outbox.kept.remove(at);
            forget(&db, &active.request_id);
            drop(outbox);
            if let Some((coordinator, item, thread, version)) = &active.scope_sync {
                coordinators::mark_thread_scope_synced(&db, coordinator, *item, thread, *version);
            }
            return;
        }
        // The first id can never go again. Hearing one of these twice costs a line; not hearing
        // it is what this file is here to stop. A second id cut off the same way is let go.
        Tried::Unknown => {
            let mut kept = outbox.kept.remove(at);
            forget(&db, &active.request_id);
            if !active.request_id.ends_with(AGAIN) {
                kept.send.request_id.push_str(AGAIN);
                kept.send.message = said_again(&kept.send.message);
                kept.in_flight = false;
                write(&db, &kept);
                outbox.kept.push(kept);
            }
            return;
        }
        Tried::Failed(error) => error,
    };
    let kept = &mut outbox.kept[at];
    kept.in_flight = false;
    kept.retry_at_ms = now
        + RETRY_DELAYS_MS
            .get(kept.failures)
            .copied()
            .unwrap_or(SLOW_RETRY_MS);
    kept.failures += 1;
    let first = kept.failures == 1;
    let tell = !kept.told_coordinator
        && kept.send.scope_sync.is_some()
        && now - kept.queued_at_ms >= TELL_COORDINATOR_AFTER_MS;
    kept.told_coordinator |= tell;
    write(&db, kept);
    drop(outbox);
    if first || tell {
        log_deferred(
            state,
            &active.target,
            &active.request_id,
            active.remote_server_id.as_deref(),
            &error,
        );
    }
    let (true, Some((coordinator, item, thread, version))) = (tell, &active.scope_sync) else {
        return;
    };
    let place = match active.remote_server_id {
        Some(_) => "it is on another computer that this one can't reach now",
        None => "it isn't taking messages now",
    };
    // For the coordinator only: its chat draws no row for it (CDXC:Coordinators 2026-12-19).
    let Some(message) = system_message(&[&format!(
        "Scope v{version} of W{item} has not reached its worker {thread}: {place}, so it may still be building the old scope. Ghostex keeps trying; check that worker before you count on its result."
    )]) else {
        return;
    };
    enqueue_active_send(
        &db,
        PendingActiveSend {
            target: coordinator.clone(),
            remote_server_id: None,
            message,
            request_id: format!("scope-late:W{item}:v{version}:{thread}"),
            scope_sync: None,
        },
    );
}
