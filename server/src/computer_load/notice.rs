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
    mark_unread_computer_load_rows_read, NewNotificationFeedRow,
    COMPUTER_LOAD_NOTIFICATION_SESSION_ID, COMPUTER_NOTIFICATION_PROJECT_ID,
    NOTIFICATION_FEED_KIND_COMPUTER_LOAD,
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

/// Which lows were already told in the current episode, and which the user dismissed.
///
/// CDXC:Resources 2026-12-16 WHY: the told flags live in memory only, so a gxserver restart during a low episode notifies once more; the new row replaces the unread old one, so the bell still shows one. A dismissal is kept in `DISMISSED_FILE` instead, because a restart must not bring back a notice the user hid.
struct Latch {
    disk: bool,
    memory: bool,
    /// When memory was last seen calm while `memory` was told, for `MEMORY_REARM_CALM`.
    memory_calm_since: Option<std::time::Instant>,
    /// Whether an unread row may be up: true at start, so the first reading with nothing low
    /// clears a row the last run left behind.
    row: bool,
    disk_dismissed: bool,
    memory_dismissed: bool,
    /// When the current episode began (its first notice or dismissal), in Unix milliseconds: a fix
    /// session created since then is this episode's (`fix_session`).
    since_ms: Option<i64>,
}

static LATCH: Mutex<Latch> = Mutex::new(Latch {
    disk: false,
    memory: false,
    memory_calm_since: None,
    row: true,
    disk_dismissed: false,
    memory_dismissed: false,
    since_ms: None,
});

/// The dismissed lows and the episode start, `{disk, memory, sinceMs}`, in gxserver's state folder.
const DISMISSED_FILE: &str = "computer-load-dismissed.json";

fn dismissed_path(state: &AppState) -> std::path::PathBuf {
    state.paths.app_state_dir.join(DISMISSED_FILE)
}

fn save_dismissed(state: &AppState, latch: &Latch) {
    let path = dismissed_path(state);
    if !latch.disk_dismissed && !latch.memory_dismissed {
        let _ = std::fs::remove_file(path);
        return;
    }
    let value = serde_json::json!({
        "disk": latch.disk_dismissed,
        "memory": latch.memory_dismissed,
        "sinceMs": latch.since_ms,
    });
    let _ = std::fs::write(path, value.to_string());
}

/// A dismissal the last run saved: the dismissed lows count as told, so they neither show nor
/// notify again until they clear.
fn load_dismissed(state: &AppState) {
    let Some(saved) = std::fs::read_to_string(dismissed_path(state))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return;
    };
    if let Ok(mut latch) = LATCH.lock() {
        latch.disk_dismissed = saved["disk"] == true;
        latch.memory_dismissed = saved["memory"] == true;
        latch.disk |= latch.disk_dismissed;
        latch.memory |= latch.memory_dismissed;
        latch.since_ms = saved["sinceMs"].as_i64();
    }
}

/// Which lows the user dismissed for this episode: `(disk, memory)`.
pub(crate) fn dismissed() -> (bool, bool) {
    LATCH
        .lock()
        .map(|latch| (latch.disk_dismissed, latch.memory_dismissed))
        .unwrap_or_default()
}

/// Whether this disk episode was already told (or dismissed), so the Storage extension's own
/// low-space notice stays quiet instead of telling the same thing twice.
pub(crate) fn disk_episode_told() -> bool {
    LATCH.lock().is_ok_and(|latch| latch.disk)
}

/// When the current episode began, in Unix milliseconds.
pub(crate) fn episode_since_ms() -> Option<i64> {
    LATCH.lock().ok().and_then(|latch| latch.since_ms)
}

/// Hides what is low now until it clears (`/api/dismissComputerLoad`, or its bell row marked read
/// or dismissed): no sidebar row, no new notice, and the unread bell row is marked read.
///
/// CDXC:Resources 2026-12-16 DECISION:
/// User: "give me way to dismiss this memory low thing". A dismissal hides the warning on every client of this computer until that low clears; it comes back only when it clears and later recurs. Disk and memory are dismissed apart, so memory going low after the disk was dismissed shows again.
pub(crate) fn dismiss(state: &AppState, mark_row_read: bool) {
    let load = ComputerLoad::read();
    let (disk, memory) = (load.low_disk(), load.low_memory());
    if let Ok(mut latch) = LATCH.lock() {
        if disk {
            latch.disk = true;
            latch.disk_dismissed = true;
        }
        if memory {
            latch.memory = true;
            latch.memory_dismissed = true;
        }
        if latch.since_ms.is_none() && (disk || memory) {
            latch.since_ms = Some(chrono::Utc::now().timestamp_millis());
        }
        save_dismissed(state, &latch);
    }
    if mark_row_read {
        match crate::storage::open_gxserver_database(&state.paths)
            .map_err(|error| error.to_string())
            .and_then(|db| mark_unread_computer_load_rows_read(&db).map_err(|error| error.message))
        {
            Ok(0) => {}
            Ok(_) => crate::notification_feed::broadcast_notification_feed_changed(state),
            Err(error) => log(state, "computerLoadNoticeFailed", error),
        }
    }
}

/// Called once at gxserver start: reads the load every minute.
pub(crate) fn start(state: Arc<AppState>) {
    load_dismissed(&state);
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
    if !super::warnings_on(&state.paths) {
        let row_up = LATCH
            .lock()
            .is_ok_and(|mut latch| std::mem::take(&mut latch.row));
        if row_up {
            clear_row(state);
        }
        return;
    }
    let load = ComputerLoad::read();
    // CDXC:Resources 2026-12-16 WHY: Storage's "Warn when low on space" switch (storageLowSpaceWarning) turns the disk notice off; the sidebar row still shows.
    let disk = load.low_disk() && crate::storage_extension::low_space_warning_on(state);
    let memory = load.low_memory();
    let (new_disk, new_memory, still_told, row_up) = {
        let Ok(mut latch) = LATCH.lock() else {
            return;
        };
        let was_dismissed = (latch.disk_dismissed, latch.memory_dismissed);
        if latch.disk
            && !load.low_disk()
            && load.free_disk.is_none_or(|bytes| bytes >= DISK_REARM_BYTES)
        {
            latch.disk = false;
            latch.disk_dismissed = false;
        }
        if latch.memory && !memory {
            let calm_since = *latch
                .memory_calm_since
                .get_or_insert_with(std::time::Instant::now);
            if calm_since.elapsed() >= MEMORY_REARM_CALM {
                latch.memory = false;
                latch.memory_dismissed = false;
                latch.memory_calm_since = None;
            }
        } else {
            latch.memory_calm_since = None;
        }
        if !latch.disk && !latch.memory {
            latch.since_ms = None;
        }
        if was_dismissed != (latch.disk_dismissed, latch.memory_dismissed) {
            save_dismissed(state, &latch);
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
    // A low the user dismissed is left out of the words, as it is out of the sidebar row.
    let (disk_dismissed, memory_dismissed) = dismissed();
    let (title, body) = notice_text(
        &name,
        load,
        disk && !disk_dismissed,
        memory && !memory_dismissed,
    );
    if notify(state, title, body, !still_told) {
        if let Ok(mut latch) = LATCH.lock() {
            latch.disk |= new_disk;
            latch.memory |= new_memory;
            latch.row = true;
            latch
                .since_ms
                .get_or_insert_with(|| chrono::Utc::now().timestamp_millis());
        }
    }
}

/// The bell row's title and body: what is low and on which computer, then what a click does.
fn notice_text(name: &str, load: ComputerLoad, disk: bool, memory: bool) -> (String, String) {
    let free = load.free_disk.map(format_gigabytes).unwrap_or_default();
    match (disk, memory) {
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
