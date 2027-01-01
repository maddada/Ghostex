//! The notification for this computer running low on disk or memory: one row in the bell of every
//! client of this computer and one push to its paired phones per episode, naming the computer
//! (CDXC:Resources 2026-12-17 at the top of `computer_load.rs`).
//!
//! CDXC:Resources 2026-12-17 DECISION:
//! User (W582, Q1779): brief `< 60s` memory spikes are ignored completely; sustained Warning shows
//! the quiet bottom sidebar row without ringing the bell or pushing to the phone; desktop bell +
//! phone push fire only when memory reaches Critical OR Warning holds continuously for 5+ minutes.
//! Dismiss hides the notice across every device until 30 minutes of continuous calm; Snooze hides
//! memory alerts for a chosen duration (default 2 hours).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{format_gigabytes, ComputerLoad};
use crate::logging::{GxserverLogInput, LogLevel};
use crate::memory_guard::PressureLevel;
use crate::notification_feed::store::{
    bounded_notification_body, delete_unread_computer_load_rows, insert_notification_feed_row,
    mark_unread_computer_load_rows_read, NewNotificationFeedRow,
    COMPUTER_LOAD_NOTIFICATION_SESSION_ID, COMPUTER_NOTIFICATION_PROJECT_ID,
    NOTIFICATION_FEED_KIND_COMPUTER_LOAD,
};
use crate::server::AppState;

/// Poll every 15 seconds so the 60-second Warning hold and 5-minute escalation are measured closely.
const TICK: Duration = Duration::from_secs(15);
const FIRST_TICK: Duration = Duration::from_secs(15);

/// How long Warning must hold continuously before the quiet bottom sidebar row shows.
const MEMORY_WARN_HOLD: Duration = Duration::from_secs(60);
/// How long Warning must hold continuously before escalating to a desktop bell row + phone push.
const MEMORY_WARN_ESCALATE: Duration = Duration::from_secs(5 * 60);

/// Free disk must climb back to this before a new disk episode can notify again.
///
/// CDXC:Resources 2026-12-16 WHY: disk use moves by a few GB as builds come and go, so re-arming at the 20 GB line itself would notify again every time free space wobbled around it.
const DISK_REARM_BYTES: u64 = 25 * 1024 * 1024 * 1024;

/// Memory must stay out of the warning level this long before a new memory episode can notify.
///
/// CDXC:Resources 2026-12-16 WHY: memory pressure drops in and out of the warning level within minutes while agents build, so re-arming on the first calm reading would push to the phone again and again.
const MEMORY_REARM_CALM: Duration = Duration::from_secs(30 * 60);

fn warn_hold() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("GHOSTEX_COMPUTER_LOAD_TEST_HOLD_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        return Duration::from_secs(secs);
    }
    MEMORY_WARN_HOLD
}

fn warn_escalate() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("GHOSTEX_COMPUTER_LOAD_TEST_ESCALATE_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        return Duration::from_secs(secs);
    }
    MEMORY_WARN_ESCALATE
}

/// Which lows were already told in the current episode, and which the user dismissed or snoozed.
struct Latch {
    disk: bool,
    memory: bool,
    /// When memory continuously entered Warning/Critical (cleared on Normal), for the 60s hold and
    /// 5-minute bell/push escalation.
    memory_warn_since: Option<Instant>,
    /// When memory was last seen calm while `memory` was told/dismissed, for `MEMORY_REARM_CALM`.
    memory_calm_since: Option<Instant>,
    /// Whether an unread row may be up: true at start, so the first reading with nothing low
    /// clears a row the last run left behind.
    row: bool,
    disk_dismissed: bool,
    memory_dismissed: bool,
    /// Optional 2-hour snooze deadline in Unix ms (persisted across restarts).
    memory_snoozed_until_ms: Option<i64>,
    /// When the current episode began (its first notice or dismissal), in Unix milliseconds.
    since_ms: Option<i64>,
}

static LATCH: Mutex<Latch> = Mutex::new(Latch {
    disk: false,
    memory: false,
    memory_warn_since: None,
    memory_calm_since: None,
    row: true,
    disk_dismissed: false,
    memory_dismissed: false,
    memory_snoozed_until_ms: None,
    since_ms: None,
});

/// The dismissed/snoozed lows and the episode start in gxserver's state folder.
const DISMISSED_FILE: &str = "computer-load-dismissed.json";

fn dismissed_path(state: &AppState) -> std::path::PathBuf {
    state.paths.app_state_dir.join(DISMISSED_FILE)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn snooze_active(until_ms: Option<i64>) -> bool {
    until_ms.is_some_and(|until| until > now_ms())
}

fn save_dismissed(state: &AppState, latch: &Latch) {
    let path = dismissed_path(state);
    let snoozed = latch
        .memory_snoozed_until_ms
        .filter(|until| *until > now_ms());
    if !latch.disk_dismissed && !latch.memory_dismissed && snoozed.is_none() {
        let _ = std::fs::remove_file(path);
        return;
    }
    let value = serde_json::json!({
        "disk": latch.disk_dismissed,
        "memory": latch.memory_dismissed,
        "memorySnoozedUntilMs": snoozed,
        "sinceMs": latch.since_ms,
    });
    let _ = std::fs::write(path, value.to_string());
}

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
        latch.memory_snoozed_until_ms = saved["memorySnoozedUntilMs"]
            .as_i64()
            .filter(|until| *until > now_ms());
        latch.since_ms = saved["sinceMs"].as_i64();
    }
}

/// Which lows are currently hidden from notices & sidebar rows: `(disk_hidden, memory_hidden)`.
pub(crate) fn hidden() -> (bool, bool) {
    LATCH
        .lock()
        .map(|latch| {
            (
                latch.disk_dismissed,
                latch.memory_dismissed || snooze_active(latch.memory_snoozed_until_ms),
            )
        })
        .unwrap_or_default()
}

/// Active snooze deadline for memory alerts in Unix ms, if any.
pub(crate) fn memory_snoozed_until_ms() -> Option<i64> {
    LATCH
        .lock()
        .ok()
        .and_then(|latch| latch.memory_snoozed_until_ms)
        .filter(|until| *until > now_ms())
}

/// Updates the Warning hold clock from `pressure` and returns whether memory pressure has been
/// sustained long enough to show the bottom sidebar row (`Critical` immediately, `Warning` after
/// 60s continuous hold).
pub(crate) fn sustained_memory_low(pressure: Option<PressureLevel>) -> bool {
    let Ok(mut latch) = LATCH.lock() else {
        return pressure.is_some_and(|level| level >= PressureLevel::Warning);
    };
    match pressure {
        Some(PressureLevel::Critical) => {
            latch.memory_warn_since.get_or_insert_with(Instant::now);
            true
        }
        Some(PressureLevel::Warning) => {
            let since = *latch.memory_warn_since.get_or_insert_with(Instant::now);
            since.elapsed() >= warn_hold()
        }
        _ => {
            latch.memory_warn_since = None;
            false
        }
    }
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
            latch.since_ms = Some(now_ms());
        }
        save_dismissed(state, &latch);
    }
    if mark_row_read {
        mark_bell_rows_read(state);
    }
}

/// Snoozes memory-low sidebar row, bell row, and phone push for `minutes` (default 120 = 2 hours).
pub(crate) fn snooze_memory(state: &AppState, minutes: u64) {
    let until = now_ms().saturating_add(i64::try_from(minutes).unwrap_or(120) * 60_000);
    if let Ok(mut latch) = LATCH.lock() {
        latch.memory_snoozed_until_ms = Some(until);
        latch.memory = true;
        save_dismissed(state, &latch);
    }
    mark_bell_rows_read(state);
}

fn mark_bell_rows_read(state: &AppState) {
    match crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| error.to_string())
        .and_then(|db| mark_unread_computer_load_rows_read(&db).map_err(|error| error.message))
    {
        Ok(0) => {}
        Ok(_) => crate::notification_feed::broadcast_notification_feed_changed(state),
        Err(error) => log(state, "computerLoadNoticeFailed", error),
    }
}

/// Called once at gxserver start: reads the load every 15 seconds.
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

/// What one reading changes:
/// - Tracks Warning hold duration (`MEMORY_WARN_HOLD = 60s` for sidebar row, `MEMORY_WARN_ESCALATE = 5m` for bell+push).
/// - Raises a bell row + phone push for disk-low immediately (when Storage warning is on), and for
///   memory-low ONLY when Critical or sustained Warning >= 5 minutes (and not dismissed or snoozed).
/// - Clears the unread bell row once neither disk nor memory is low.
fn pass(state: &AppState) {
    if !super::warnings_on(&state.paths) {
        let row_up = LATCH.lock().is_ok_and(|mut latch| {
            latch.memory_warn_since = None;
            std::mem::take(&mut latch.row)
        });
        if row_up {
            clear_row(state);
        }
        return;
    }
    let load = ComputerLoad::read();
    // CDXC:Resources 2026-12-16 WHY: Storage's "Warn when low on space" switch (storageLowSpaceWarning) turns the disk notice off; the sidebar row still shows.
    let disk = load.low_disk() && crate::storage_extension::low_space_warning_on(state);
    let raw_memory = load.low_memory();

    let (new_disk, new_memory, still_told, row_up, notify_disk, notify_memory) = {
        let Ok(mut latch) = LATCH.lock() else {
            return;
        };
        let was_persisted = (
            latch.disk_dismissed,
            latch.memory_dismissed,
            latch.memory_snoozed_until_ms,
        );

        // Expire snooze once its deadline passes.
        if latch
            .memory_snoozed_until_ms
            .is_some_and(|until| until <= now_ms())
        {
            latch.memory_snoozed_until_ms = None;
            latch.memory = false;
            latch.memory_dismissed = false;
        }

        // Update continuous Warning timer.
        if raw_memory {
            latch.memory_warn_since.get_or_insert_with(Instant::now);
        } else {
            latch.memory_warn_since = None;
        }

        // Disk re-arm hysteresis (25 GB).
        if latch.disk
            && !load.low_disk()
            && load.free_disk.is_none_or(|bytes| bytes >= DISK_REARM_BYTES)
        {
            latch.disk = false;
            latch.disk_dismissed = false;
        }

        // Memory re-arm hysteresis (30 minutes of continuous calm).
        if latch.memory && !raw_memory {
            let calm_since = *latch.memory_calm_since.get_or_insert_with(Instant::now);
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
        if was_persisted
            != (
                latch.disk_dismissed,
                latch.memory_dismissed,
                latch.memory_snoozed_until_ms,
            )
        {
            save_dismissed(state, &latch);
        }

        let memory_snoozed = snooze_active(latch.memory_snoozed_until_ms);
        // Bell + phone push fire for memory ONLY on Critical or Warning sustained >= 5 minutes.
        let memory_should_push = !memory_snoozed
            && !latch.memory_dismissed
            && match load.pressure {
                Some(PressureLevel::Critical) => true,
                Some(PressureLevel::Warning) => latch
                    .memory_warn_since
                    .is_some_and(|since| since.elapsed() >= warn_escalate()),
                _ => false,
            };

        let still_told = (latch.disk && disk) || (latch.memory && memory_should_push);
        let new_disk = disk && !latch.disk && !latch.disk_dismissed;
        let new_memory = memory_should_push && !latch.memory;
        let row_up = latch.row;
        let active_notice_disk = disk && !latch.disk_dismissed;
        let active_notice_memory = memory_should_push;

        if !active_notice_disk && !raw_memory {
            latch.row = false;
        }
        (
            new_disk,
            new_memory,
            still_told,
            row_up,
            active_notice_disk,
            active_notice_memory,
        )
    };

    if !disk && !raw_memory {
        if row_up {
            clear_row(state);
        }
        return;
    }
    if !new_disk && !new_memory {
        return;
    }

    let name = crate::connected_computers::this_computer_name();
    let (title, body) = notice_text(&name, load, notify_disk, notify_memory);
    if notify(state, title, body, !still_told) {
        if let Ok(mut latch) = LATCH.lock() {
            latch.disk |= new_disk;
            latch.memory |= new_memory;
            latch.row = true;
            latch.since_ms.get_or_insert_with(now_ms);
        }
    }
}

/// The bell row's title and body: what is low and on which computer, then what a click does.
fn notice_text(name: &str, load: ComputerLoad, disk: bool, memory: bool) -> (String, String) {
    let free = load.free_disk.map(format_gigabytes).unwrap_or_default();
    match (disk, memory) {
        (true, true) => (
            format!("Memory and disk low on {name}"),
            format!(
                "Only {free} of disk space left and memory is short. Open this to free up room."
            ),
        ),
        (true, false) => (
            format!("Disk almost full on {name}"),
            format!("Only {free} of disk space left. Open this to have an agent free up space."),
        ),
        _ => (
            format!("Memory low on {name}"),
            "Agents may slow down. Open this to inspect memory and free up room.".to_string(),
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
            occurred_at_ms: now_ms(),
            worker: false,
            open_session_id: None,
            inbox_item: None,
            url: Some("ghostex://computer-load".to_string()),
            screen_target: None,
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
