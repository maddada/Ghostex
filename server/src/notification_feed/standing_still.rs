//! Two things that stop work and had no row in the bell: an update of Ghostex or of an agent that
//! failed, and a computer that can't be reached while a coordinator's agents worked on it.
//!
//! CDXC:Notifications 2026-12-28 DECISION:
//! User (Q3342 on the page "The bell: only what really needs you", see blocks.rs): both are on the
//! list of what counts in the bell's number. They are rows only, with no sound, system
//! notification or push, since the notifications stay as they are (Q3343). Each goes read by
//! itself once the update works or was dismissed in Updates, and once the computer answers again.
//! A laptop (a computer with a battery) never counts: closing its lid is normal, and from here it
//! looks the same as one that is gone. The page promised that, and it was asked for again on
//! 2026-12-28. A computer that hasn't said what it is counts.
//! Their `sessionId` starts with the account prefix for the reason the Storage rows' does (store.rs).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use super::blocks::BLOCKS_MARK;
use super::store::*;
use crate::connected_computers::ConnectedComputer;
use crate::coordinators::RemoteThreadRecord;
use crate::domain::{DomainRepository, DomainResult};
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// How long a computer is silent before its row comes: shorter than that is a network that blinked
/// or a restart.
const SILENT_MS: i64 = 10 * 60_000;

/// Writes the row, unless an unread one says the same: an automatic update that fails again and
/// again counts once.
fn put(state: &AppState, session_id: String, title: String, body: &str, agent: Option<String>) {
    let written = open_gxserver_database(&state.paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            let body = bounded_notification_body(body);
            let told = newest_unread_row(&db, &session_id).map_err(|error| error.message)?;
            if told.is_some_and(|(_, _, said)| said == body) {
                return Ok(false);
            }
            insert_notification_feed_row(
                &db,
                NewNotificationFeedRow {
                    project_id: ACCOUNT_NOTIFICATION_PROJECT_ID.to_string(),
                    session_id,
                    kind: NOTIFICATION_FEED_KIND_CUSTOM,
                    title,
                    subtitle: crate::connected_computers::this_computer_name(),
                    body,
                    agent_name: agent,
                    attention_event_id: Some(BLOCKS_MARK.to_string()),
                },
            )
            .map(|_| true)
            .map_err(|error| error.message)
        });
    match written {
        Ok(false) => {}
        Ok(true) => super::broadcast_notification_feed_changed(state),
        Err(error) => eprintln!("Could not write a bell row: {error}"),
    }
}

fn over(state: &AppState, session_id: &str) {
    let read = open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| mark_session_notifications_read(&db, session_id, true).ok());
    if read.unwrap_or(0) > 0 {
        super::broadcast_notification_feed_changed(state);
    }
}

fn update_row_id(item: &str) -> String {
    format!("{UPDATE_NOTIFICATION_SESSION_PREFIX}{item}")
}

/// An update of `item` (`app`, `agent:<id>`) of `name` failed with `error`.
pub(crate) fn update_failed(
    state: &AppState,
    item: &str,
    name: &str,
    error: &str,
    agent: Option<&str>,
) {
    put(
        state,
        update_row_id(item),
        format!("{name} could not be updated"),
        error,
        agent.map(str::to_string),
    );
}

/// The update of `item` worked, or the user dismissed its failure.
pub(crate) fn update_settled(state: &AppState, item: &str) {
    over(state, &update_row_id(item));
}

#[derive(Default)]
struct Silence {
    since: i64,
    told: bool,
}

fn silences() -> &'static Mutex<HashMap<String, Silence>> {
    static SILENCES: OnceLock<Mutex<HashMap<String, Silence>>> = OnceLock::new();
    SILENCES.get_or_init(Mutex::default)
}

/// One look of the supervisor of threads on other computers (coordinator_remote_runtime.rs) at a
/// computer that did not answer.
pub(crate) fn computer_silent(
    state: &AppState,
    repository: &DomainRepository<'_>,
    server_id: &str,
    threads: &[RemoteThreadRecord],
    now: i64,
) {
    {
        let mut silences = silences().lock().unwrap_or_else(PoisonError::into_inner);
        let silence = silences.entry(server_id.to_string()).or_insert(Silence {
            since: now,
            told: false,
        });
        if silence.told || now - silence.since < SILENT_MS {
            return;
        }
        silence.told = true;
    }
    if crate::connected_computers::known_laptop(server_id) == Some(true) {
        return;
    }
    let working = threads
        .iter()
        .filter(|thread| thread.observed_working && !in_muted_project(repository, thread))
        .count();
    if working == 0 {
        return;
    }
    let name = crate::connected_computers::known_name(server_id)
        .unwrap_or_else(|| "Another computer".to_string());
    let agents = if working == 1 {
        "1 agent was".to_string()
    } else {
        format!("{working} agents were")
    };
    put(
        state,
        format!("{SILENT_COMPUTER_NOTIFICATION_SESSION_PREFIX}{server_id}"),
        format!("{name} can't be reached"),
        &format!("{agents} working there. Check that it is on and connected."),
        None,
    );
}

fn in_muted_project(repository: &DomainRepository<'_>, thread: &RemoteThreadRecord) -> bool {
    let muted: DomainResult<bool> = repository.with_project_metadata(|projects| {
        crate::inbox_list::muted_ids(projects)
            .into_iter()
            .any(|id| id == thread.coordinator_project_id)
    });
    muted.unwrap_or(false)
}

/// The computer answered. Also the first answer after gxserver restarted, whose memory of the
/// silence is gone while the row isn't.
pub(crate) fn computer_answers(state: &AppState, computer: &ConnectedComputer) {
    let server_id = computer.server_id.as_str();
    static ANSWERED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let was_silent = silences()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(server_id)
        .is_some_and(|silence| silence.told);
    let first = {
        let mut answered = ANSWERED.lock().unwrap_or_else(PoisonError::into_inner);
        let first = !answered.iter().any(|id| id == server_id);
        if first {
            answered.push(server_id.to_string());
        }
        first
    };
    if was_silent || first {
        learn_battery(computer);
        over(
            state,
            &format!("{SILENT_COMPUTER_NOTIFICATION_SESSION_PREFIX}{server_id}"),
        );
    }
}

/// Asks the computer once whether it has a battery, by the reading every Ghostex with Free
/// computers answers (Windows too).
fn learn_battery(computer: &ConnectedComputer) {
    let answer = crate::server::remote_rpc(
        computer,
        crate::free_computers::READ_ENDPOINT,
        serde_json::json!({}),
    );
    if let Some(reading) = answer
        .as_ref()
        .and_then(|answer| answer["reading"].as_object())
    {
        let laptop = reading
            .get("batteryPercent")
            .is_some_and(serde_json::Value::is_u64);
        crate::connected_computers::note_laptop(&computer.server_id, &computer.name, laptop);
    }
}
