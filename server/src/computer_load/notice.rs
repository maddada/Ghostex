//! The notification for this computer running low on disk or memory: one row in the bell of every
//! client of this computer and one push to its paired phones per episode, naming the computer
//! (CDXC:Resources 2026-12-16 at the top of `computer_load.rs`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::{format_gigabytes, ComputerLoad};
use crate::logging::{GxserverLogInput, LogLevel};
use crate::notification_feed::store::{
    bounded_notification_body, delete_unread_computer_load_rows, insert_notification_feed_row,
    NewNotificationFeedRow, COMPUTER_LOAD_NOTIFICATION_SESSION_ID,
    COMPUTER_NOTIFICATION_PROJECT_ID, NOTIFICATION_FEED_KIND_COMPUTER_LOAD,
};
use crate::server::AppState;

const TICK: Duration = Duration::from_secs(60);
const FIRST_TICK: Duration = Duration::from_secs(30);

/// Free disk must climb back to this before a new disk episode can notify again.
///
/// CDXC:Resources 2026-12-16 WHY: disk use moves by a few GB as builds come and go, so re-arming at the 20 GB line itself would notify again every time free space wobbled around it.
const DISK_REARM_BYTES: u64 = 25 * 1024 * 1024 * 1024;

/// Memory must stay out of the warning level this long before a new memory episode can notify.
///
/// CDXC:Resources 2026-12-16 WHY: memory pressure drops in and out of the warning level within minutes while agents build, so re-arming on the first calm reading would push to the phone again and again.
const MEMORY_REARM_CALM: Duration = Duration::from_secs(30 * 60);

/// Which lows were already told in the current episode.
///
/// CDXC:Resources 2026-12-16 WHY: the latch lives in memory only, so a gxserver restart during a low episode notifies once more; the new row replaces the unread old one, so the bell still shows one.
struct Latch {
    disk: bool,
    memory: bool,
    /// When memory was last seen calm while `memory` was told, for `MEMORY_REARM_CALM`.
    memory_calm_since: Option<std::time::Instant>,
    /// Whether an unread row may be up: true at start, so the first reading with nothing low
    /// clears a row the last run left behind.
    row: bool,
}

static LATCH: Mutex<Latch> = Mutex::new(Latch {
    disk: false,
    memory: false,
    memory_calm_since: None,
    row: true,
});

/// Called once at gxserver start: reads the load every minute.
pub(crate) fn start(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut delay = FIRST_TICK;
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(delay) => {}
            }
            delay = TICK;
            let pass_state = state.clone();
            if let Err(join) = tokio::task::spawn_blocking(move || pass(&pass_state)).await {
                log(&state, "computerLoadNoticePanicked", join.to_string());
            }
        }
    });
}

/// What one reading changes: a new row (with a push when no earlier low of this episode is still
/// showing), or the unread row taken away once nothing is low.
fn pass(state: &AppState) {
    let load = ComputerLoad::read();
    let disk = load.low_disk();
    let memory = load.low_memory();
    let (new_disk, new_memory, still_told, row_up) = {
        let Ok(mut latch) = LATCH.lock() else {
            return;
        };
        if latch.disk && !disk && load.free_disk.is_none_or(|bytes| bytes >= DISK_REARM_BYTES) {
            latch.disk = false;
        }
        if latch.memory && !memory {
            let calm_since = *latch
                .memory_calm_since
                .get_or_insert_with(std::time::Instant::now);
            if calm_since.elapsed() >= MEMORY_REARM_CALM {
                latch.memory = false;
                latch.memory_calm_since = None;
            }
        } else {
            latch.memory_calm_since = None;
        }
        // An earlier low of this episode whose row is still up: a new low only updates the row.
        let still_told = (latch.disk && disk) || (latch.memory && memory);
        let new_disk = disk && !latch.disk;
        let new_memory = memory && !latch.memory;
        let row_up = latch.row;
        if !disk && !memory {
            latch.row = false;
        }
        (new_disk, new_memory, still_told, row_up)
    };
    if !disk && !memory {
        if row_up {
            clear_row(state);
        }
        return;
    }
    if !new_disk && !new_memory {
        return;
    }
    let name = crate::connected_computers::this_computer_name();
    let (title, body) = notice_text(&name, load);
    if notify(state, title, body, !still_told) {
        if let Ok(mut latch) = LATCH.lock() {
            latch.disk |= new_disk;
            latch.memory |= new_memory;
            latch.row = true;
        }
    }
}

/// The bell row's title and body: what is low and on which computer, then what a click does.
fn notice_text(name: &str, load: ComputerLoad) -> (String, String) {
    let free = load.free_disk.map(format_gigabytes).unwrap_or_default();
    match (load.low_disk(), load.low_memory()) {
        (true, true) => (
            format!("Memory and disk low on {name}"),
            format!("Only {free} of disk space left and memory is short. Open this to have an agent free up room."),
        ),
        (true, false) => (
            format!("Disk almost full on {name}"),
            format!("Only {free} of disk space left. Open this to have an agent free up space."),
        ),
        _ => (
            format!("Memory low on {name}"),
            "Agents may slow down. Open this to have an agent free up memory.".to_string(),
        ),
    }
}

/// Writes the bell row and, when `push`, pushes it to the paired phones; false when the row could
/// not be written (the next tick tries again).
fn notify(state: &AppState, title: String, body: String, push: bool) -> bool {
    let row = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| error.to_string())
        .and_then(|db| {
            insert_notification_feed_row(
                &db,
                NewNotificationFeedRow {
                    project_id: COMPUTER_NOTIFICATION_PROJECT_ID.into(),
                    session_id: COMPUTER_LOAD_NOTIFICATION_SESSION_ID.into(),
                    kind: NOTIFICATION_FEED_KIND_COMPUTER_LOAD,
                    title: title.clone(),
                    subtitle: "Ghostex".to_string(),
                    body: bounded_notification_body(&body),
                    agent_name: None,
                    attention_event_id: None,
                },
            )
            .map_err(|error| error.message)
        });
    let row = match row {
        Ok(row) => row,
        Err(error) => {
            log(state, "computerLoadNoticeFailed", error);
            return false;
        }
    };
    crate::notification_feed::broadcast_notification_feed_changed(state);
    if push {
        state.push.enqueue_alert(crate::push::message::AlertEvent {
            kind: crate::push::message::AlertKind::ComputerLoad,
            project_id: COMPUTER_NOTIFICATION_PROJECT_ID.into(),
            session_id: COMPUTER_LOAD_NOTIFICATION_SESSION_ID.into(),
            notification_id: row
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            agent_name: title,
            project_name: String::new(),
            session_title: String::new(),
            occurred_at_ms: chrono::Utc::now().timestamp_millis(),
            worker: false,
            open_session_id: None,
            url: Some("ghostex://computer-load".to_string()),
        });
    }
    true
}

fn clear_row(state: &AppState) {
    match crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| error.to_string())
        .and_then(|db| delete_unread_computer_load_rows(&db).map_err(|error| error.message))
    {
        Ok(0) => {}
        Ok(_) => crate::notification_feed::broadcast_notification_feed_changed(state),
        Err(error) => log(state, "computerLoadNoticeFailed", error),
    }
}

fn log(state: &AppState, event: &str, error: String) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error),
        details: None,
    });
}
