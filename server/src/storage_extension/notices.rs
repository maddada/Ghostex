//! The Storage notices: a computer low on space (the bell, and a push to the paired phones), and
//! what a cleanup freed (the bell only, written read).
//!
//! CDXC:Storage 2026-12-16 DECISION:
//! User (Q6 "phone shows only the low-space notice"): when this computer's home disk drops under 20 GB free (the same reading and limit as the Resources warning, computer_load.rs), and `storageLowSpaceWarning` is on (the default), one notice per computer per day reaches the desktop's bell and the phone ("Arch is low on space" · "12 GB free. Storage shows what fills it."); a newer one replaces an unread older one. What a cleanup freed is a quiet bell row the phone doesn't show. User (Q1747, "Start the fix agent"): when the disk is low, the one notice is the computer-load notice (server/src/computer_load/notice.rs), once per episode, whose click starts an agent that frees up space; this daily notice stays quiet while that episode has been told, and `storageLowSpaceWarning` turns both off.
//! SEE-ALSO: server/src/notification_feed/store.rs (`STORAGE_NOTIFICATION_SESSION_PREFIX`, why these rows look like account rows), server/src/push/message.rs (`AlertKind::LowDisk`).

use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_protocol::storage_component::SpaceItem;

use crate::notification_feed::store::{
    insert_notification_feed_row, mark_notification_feed_row_read, NewNotificationFeedRow,
    NOTIFICATION_FEED_KIND_CUSTOM, NOTIFICATION_FEED_KIND_STORAGE, STORAGE_NOTIFICATION_PROJECT_ID,
    STORAGE_NOTIFICATION_SESSION_PREFIX,
};
use crate::server::AppState;

const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);
/// The first check waits for startup work.
const FIRST_CHECK: Duration = Duration::from_secs(2 * 60);
/// Where the day of the last low-space notice is kept, so a restart doesn't notify again.
const MARKER_FILE: &str = "storage-low-space-notice";
/// Where a tap on the phone's push goes: a link phones ignore, so it opens no session.
const STORAGE_LINK: &str = "ghostex://storage";

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// "12 GB", "850 MB", "28 KB".
pub(super) fn size_text(bytes: u64) -> String {
    let bytes = bytes as f64;
    let mb = bytes / (1024.0 * 1024.0);
    if bytes >= GB {
        let gb = bytes / GB;
        if gb >= 10.0 {
            format!("{gb:.0} GB")
        } else {
            format!("{gb:.1} GB")
        }
    } else if mb >= 1.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.0} KB", (bytes / 1024.0).max(1.0))
    }
}

fn computer_name() -> String {
    crate::connected_computers::this_computer_name()
}

fn write_row(
    state: &AppState,
    session_suffix: &str,
    kind: &'static str,
    title: String,
    body: String,
    quiet: bool,
) -> Option<String> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let row = insert_notification_feed_row(
        &db,
        NewNotificationFeedRow {
            project_id: STORAGE_NOTIFICATION_PROJECT_ID.to_string(),
            session_id: format!("{STORAGE_NOTIFICATION_SESSION_PREFIX}{session_suffix}"),
            kind,
            title,
            subtitle: computer_name(),
            body: crate::notification_feed::store::bounded_notification_body(&body),
            agent_name: None,
            attention_event_id: None,
        },
    )
    .ok()?;
    let id = row
        .get("id")
        .and_then(serde_json::Value::as_str)?
        .to_string();
    if quiet {
        let _ = mark_notification_feed_row_read(&db, &id);
    }
    crate::notification_feed::broadcast_notification_feed_changed(state);
    Some(id)
}

/// The low-space notice, once a day, when the switch is on and the disk is under the limit.
fn check_low_space(state: &AppState) {
    if !super::settings::switch(state, super::settings::LOW_SPACE_WARNING) {
        return;
    }
    let Some(free) = crate::computer_load::free_disk_bytes() else {
        return;
    };
    if free >= crate::computer_load::LOW_DISK_BYTES {
        return;
    }
    // The computer-load notice already told this disk episode (Q1747 in the comment at the top).
    if crate::computer_load::disk_episode_told() {
        return;
    }
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let marker = state.paths.app_state_dir.join(MARKER_FILE);
    if std::fs::read_to_string(&marker)
        .ok()
        .as_deref()
        .map(str::trim)
        == Some(today.as_str())
    {
        return;
    }
    let name = computer_name();
    let title = format!("{name} is low on space");
    let body = format!("{} free. Storage shows what fills it.", size_text(free));
    let Some(id) = write_row(
        state,
        "lowSpace",
        NOTIFICATION_FEED_KIND_CUSTOM,
        title.clone(),
        body,
        false,
    ) else {
        return;
    };
    let _ = std::fs::write(&marker, &today);
    state.push.enqueue_alert(crate::push::message::AlertEvent {
        kind: crate::push::message::AlertKind::LowDisk,
        project_id: STORAGE_NOTIFICATION_PROJECT_ID.to_string(),
        session_id: format!("{STORAGE_NOTIFICATION_SESSION_PREFIX}lowSpace"),
        notification_id: id,
        agent_name: title,
        project_name: String::new(),
        session_title: String::new(),
        occurred_at_ms: chrono::Utc::now().timestamp_millis(),
        worker: false,
        open_session_id: None,
        inbox_item: None,
        url: Some(STORAGE_LINK.to_string()),
        screen_target: None,
    });
}

pub(super) fn start_low_space_watch(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut wait = FIRST_CHECK;
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(wait) => {}
            }
            wait = CHECK_EVERY;
            let check_state = state.clone();
            let _ = tokio::task::spawn_blocking(move || check_low_space(&check_state)).await;
        }
    });
}

/// "Freed 12 GB on Arch", listing what went, written read (quiet).
pub(super) fn freed(state: &AppState, items: &[SpaceItem], freed_bytes: i64) {
    let name = computer_name();
    let title = if freed_bytes > 0 {
        format!("Freed {} on {name}", size_text(freed_bytes as u64))
    } else {
        format!("Cleaned up {name}")
    };
    let mut names: Vec<&str> = items
        .iter()
        .map(|item| item.title.as_str())
        .take(4)
        .collect();
    let more = items.len().saturating_sub(names.len());
    let more_text = format!("and {more} more");
    if more > 0 {
        names.push(&more_text);
    }
    let body = format!("Removed {}.", names.join(", "));
    let stamp = chrono::Utc::now().timestamp_millis().to_string();
    let _ = write_row(
        state,
        &format!("freed:{stamp}"),
        NOTIFICATION_FEED_KIND_STORAGE,
        title,
        body,
        true,
    );
}
