//! How a coordinator's threads (the user calls them workers) reach the user: Settings >
//! Notifications > Workers (`workerNotifications`: Off, Silent or Sound), and the questions every
//! notification path asks about a worker.
//!
//! CDXC:Notifications 2026-11-14 DECISION:
//! User: "lets pls not show notifications on done for workers". On the worker-notifications page
//! (agent-work/Ghostex/worker-notifs/page.html) they picked, for a thread under a coordinator:
//! - Q3241: a finished turn leaves nothing, no Notifications row and no dot (stored as already
//!   seen, coordinators/quiet_turn_end.rs); its report to the coordinator is unchanged.
//! - Q3242: a message that has waited on the thread's input box goes to the coordinator only.
//! - Q3243: an approval still reaches the user (row, banner, sound, push), and opens the
//!   coordinator, where the card is relayed (`openSessionId` on the row and the push).
//! - Q3244: a built-in question card (`AskUserQuestion`, `request_user_input`) goes to the
//!   coordinator first (it already gets a "waiting for an answer" report). Since 2026-12-21
//!   (GitHub #1999, Q2184 and Q2185) the worker's row shows no pink dot (only its yellow working
//!   dot and its wait time), and a question still blocking the worker after a minute becomes a Ping
//!   in that coordinator's Inbox (coordinators/worker_question_ping.rs); this replaces "the user
//!   sees the pink dot only".
//! - CDXC:Notifications 2026-12-23 DECISION (GitHub #2069, Q1126 `all-inbox-questions` and Q1127
//!   `alert-from-ask`, `sleeping-pink-dot`, `settings-help-copy`):
//!   User chose Option A ("Every worker question sent to your Inbox") plus all three structural
//!   fixes: whenever a worker files a question directly into its coordinator's Inbox (`needs-you
//!   add --holds`, `needs-you add`, worker `coordinator item ask`, or a built-in question still
//!   blocking after 60s via `worker_question_ping.rs`), Ghostex fires one coordinator-owned
//!   `needsInput` alert directly from the ask (bell row, Needs You sound, system banner, and phone
//!   `Question` push opening the coordinator's Inbox), coalescing multiple asks in one worker turn,
//!   even while Workers is Off and whether the coordinator is idle, working, sleeping, or already
//!   in attention. Sleeping/released coordinators keep their pink `pendingQuestionCount` dot for
//!   open asks and Live pages (`coordinators/presentation.rs`). Worker finished turns, errors,
//!   stalls, and 0-60s routine built-in questions stay silent while Workers is Off (Q3241-Q3243,
//!   Q3245-Q3247 unchanged; updates the worker-question silence parts of Q3244 and Q2185).
//! - Q3245: not moving, an error Ghostex could not get past, and a memory-guard stop are the
//!   coordinator's to handle; the user sees the red dot only. Every account out of usage and a
//!   sign-in that stopped working still alert: only the user can fix those.
//!   Since 2026-12-31 (the Ghostex coordinator's decision on the user's R1011) one exception: a
//!   worker that stays stuck after its coordinator was told, when the coordinator ends its turn
//!   without asking the user, alerts once (coordinators/stuck_told.rs).
//! - Q3246: a session an ordinary agent started (not a coordinator) is not a worker; it notifies
//!   like the user's own sessions.
//! - Q3247: one Workers choice in Settings > Notifications, Off by default, brings them back:
//!   Silent puts them in the bell (unread, with their dots) without sound or system notification,
//!   Sound alerts like any session. A phone follows its own Workers choice (its former Thread
//!   reports choice, push/message.rs), for all of these, not only finished turns.
//! SEE-ALSO: packages/gx-core/src/alert_rule.rs (the rule for everything else),
//! server/src/presentation/attention_alerts.rs (the stamps), server/src/notification_feed/producer.rs.

#[cfg(not(test))]
use std::sync::Mutex;
#[cfg(not(test))]
use std::time::{Duration, Instant, SystemTime};

use rusqlite::Connection;
use serde_json::Value;

/// The setting's key in the shared settings file.
pub(crate) const WORKER_NOTIFICATIONS_SETTING: &str = "workerNotifications";

/// Settings > Notifications > Workers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WorkerAlerts {
    /// The default: workers report to their coordinator, with no bell rows; the user sees their
    /// yellow working dot, the coordinator's Inbox Ping for a question still blocking one after a
    /// minute, and approvals and account blocks, which always reach the user.
    #[default]
    Off,
    /// Their events are rows in the bell, unread, without sound or system notification.
    Silent,
    /// Their events alert like any session's.
    Sound,
}

impl WorkerAlerts {
    pub(crate) fn from_setting(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("silent") => Self::Silent,
            Some("sound") => Self::Sound,
            _ => Self::Off,
        }
    }

    /// Whether a worker's events get a Notifications row at all.
    pub(crate) fn rows(self) -> bool {
        self != Self::Off
    }
}

/// How often the cached choice looks at the settings file again.
#[cfg(not(test))]
const RECHECK_EVERY: Duration = Duration::from_secs(2);

#[cfg(not(test))]
struct Cached {
    checked_at: Instant,
    modified: Option<SystemTime>,
    choice: WorkerAlerts,
}

/// This computer's Workers choice. Read from the shared settings file, cached while the file is
/// unchanged, so the presentation can ask for every session it stamps.
#[cfg(not(test))]
pub(crate) fn worker_alerts() -> WorkerAlerts {
    static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Instant::now();
    if let Some(cached) = cache.as_ref() {
        if now.duration_since(cached.checked_at) < RECHECK_EVERY {
            return cached.choice;
        }
    }
    let paths = crate::paths::get_gxserver_paths(None);
    let modified = std::fs::metadata(crate::shared_settings_file::shared_settings_path(&paths))
        .and_then(|metadata| metadata.modified())
        .ok();
    if let Some(cached) = cache.as_mut() {
        if cached.modified == modified {
            cached.checked_at = now;
            return cached.choice;
        }
    }
    let settings = crate::shared_settings_file::read_shared_settings(&paths);
    let choice = WorkerAlerts::from_setting(
        settings
            .as_ref()
            .and_then(|settings| settings.get(WORKER_NOTIFICATIONS_SETTING))
            .and_then(serde_json::Value::as_str),
    );
    *cache = Some(Cached {
        checked_at: now,
        modified,
        choice,
    });
    choice
}

/// Tests never read this Mac's own settings: the default.
#[cfg(test)]
pub(crate) fn worker_alerts() -> WorkerAlerts {
    WorkerAlerts::Off
}

/// The coordinator of a session that is an open thread under one, if it is.
pub(crate) fn worker_coordinator(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Option<(String, String)> {
    crate::coordinators::read_thread(db, project_id, session_id)
        .ok()
        .flatten()
        .filter(|thread| !thread.is_resolved())
        .map(|thread| (thread.coordinator_project_id, thread.coordinator_session_id))
        .or_else(|| {
            // A subworker under a coordinator is that coordinator's worker too.
            let link = crate::agents::subworker_links::read_subworker_link(
                db, "", project_id, session_id,
            )?;
            crate::agents::subworker_links::coordinator_above(db, &link.opener_key())
        })
}

/// Whether the session is an open thread under a coordinator.
pub(crate) fn is_worker(db: &Connection, project_id: &str, session_id: &str) -> bool {
    worker_coordinator(db, project_id, session_id).is_some()
}

/// Whether `session` is a coordinator's thread for finished-turn suppression: linked in
/// `coordinator_threads` (open or resolved, until unlinked), started by a coordinator on another
/// computer (`remoteCoordinatorThreadOf`), or started as a thread (`coordinatorThread`) when not a
/// standalone coordinator itself.
///
/// CDXC:Notifications 2026-12-06 DECISION:
/// User: "Please don't show any done notifications from worker threads" (W262; a thread started by
/// a coordinator on another computer still showed a Finished row in Notifications because that
/// computer keeps no `coordinator_threads` row, only `remoteCoordinatorThreadOf`/`coordinatorThread`,
/// and a resolved local thread stopped matching `worker_coordinator`). Recognizing local open,
/// local resolved, and remote threads here keeps every worker thread's finished turns out of
/// Notifications, pushes, sounds, and Live Activity while leaving needs-input waits, approvals,
/// errors, coordinators, and plain sessions unchanged.
/// SEE-ALSO: server/src/coordinators/quiet_turn_end.rs (`quiet_thread_turn_end`),
/// server/src/notification_feed/producer.rs (`record_attention_row`),
/// server/src/presentation/attention_alerts.rs (`recorded_alert_role`, `insert_attention_alerts`),
/// server/src/live_activity/content.rs (`candidate_for`),
/// packages/gx-core/src/alert_rule.rs (`presentation_role`).
pub(crate) fn is_worker_session(db: &Connection, session: &Value) -> bool {
    let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let project_id = text("projectId");
    let session_id = text("sessionId");
    if crate::coordinators::read_thread(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some()
    {
        return true;
    }
    if crate::coordinators::remote_coordinator_of_session(session).is_some()
        || worker_coordinator(db, project_id, session_id).is_some()
        || crate::agents::subworker_links::remote_opener_of(session)
            .is_some_and(|opener| opener.under_coordinator)
    {
        return true;
    }
    if crate::coordinators::started_as_thread(session) {
        return crate::coordinators::read_coordinator(db, project_id, session_id)
            .ok()
            .flatten()
            .is_none();
    }
    false
}

/// Marks a Ghostex Help session started by `ghostex help ask` (another agent asking for help), so
/// its finished turns stay quiet like other Ghostex background sessions.
pub const HELP_ASK_SESSION_KEY: &str = "ghostexHelpAsk";

fn is_help_ask_session(session: &Value) -> bool {
    session
        .pointer(&format!("/runtimeSettings/{HELP_ASK_SESSION_KEY}"))
        .and_then(Value::as_bool)
        == Some(true)
}

/// Whether `session` is Ghostex's own background session whose finished turns never notify on any
/// computer (no dot, Notifications row, sound, system banner, phone push or Live Activity finished
/// row), regardless of `Alert me for` or `Workers`:
/// - Autopilot's supervisor (`autopilot-supervisor.json`, the Autopilot system project, or its
///   launch mark),
/// - An agent-started `ghostex help ask` helper (`runtimeSettings.ghostexHelpAsk`).
///
/// Waits that need the user (asks/Needs input, approvals, stuck, blocked) are not finished turns
/// and still notify.
///
/// CDXC:Notifications 2026-12-06 DECISION:
/// User (W282, showing a phone Notifications list full of Autopilot supervisor "Finished" rows):
/// "How can I get rid of the unnecessary notifications here please...". Ghostex's own background
/// sessions (the Autopilot supervisor and agent-started `ghostex help ask` helpers) are not the
/// user's chats: their finished turns never notify anywhere. If a `help ask` helper needs the user,
/// that stays an ask which still notifies; the supervisor's chat never asks at all
/// (CDXC:Autopilot 2026-12-30 in server/src/autopilot/supervisor.rs, `never_asks`).
/// SEE-ALSO: packages/gx-core/src/alert_rule.rs (`AlertRole::Background`, `should_alert`),
/// server/src/coordinators/quiet_turn_end.rs (`quiet_background_turn_end`),
/// server/src/notification_feed/producer.rs (`record_attention_row`),
/// server/src/presentation/attention_alerts.rs (`recorded_alert_role`, `insert_attention_alerts`),
/// server/src/push/events.rs (`announce_feed_row`),
/// server/src/live_activity/content.rs (`candidate_for`).
/// Automation run sessions that report to another chat (Ghostex AI, a coordinator, or a chosen
/// thread) notify the user through that target chat instead of emitting a duplicate alert here.
fn is_reported_automation_session(session: &Value) -> bool {
    crate::automations::automation_reports_to_of(session).is_some()
}

pub(crate) fn is_background_session_for_paths(
    paths: &crate::paths::GxserverPaths,
    repository: &crate::domain::DomainRepository<'_>,
    session: &Value,
) -> bool {
    is_help_ask_session(session)
        || is_reported_automation_session(session)
        || crate::autopilot::is_supervisor_session_for_paths(paths, repository, session)
}

/// [`is_background_session_for_paths`] resolved against this gxserver's own paths.
pub(crate) fn is_background_session(
    repository: &crate::domain::DomainRepository<'_>,
    session: &Value,
) -> bool {
    is_help_ask_session(session)
        || is_reported_automation_session(session)
        || crate::autopilot::is_supervisor_session(repository, session)
}

/// [`is_background_session`] when the caller already knows whether the session's project is the
/// Autopilot system project (for presentation snapshots and deltas without extra DB reads).
pub(crate) fn is_background_session_in_project(
    in_supervisor_project: bool,
    session: &Value,
) -> bool {
    is_help_ask_session(session)
        || is_reported_automation_session(session)
        || crate::autopilot::is_supervisor_session_in_project(in_supervisor_project, session)
}

/// Whether a worker's event that is the coordinator's to handle (Q3242, Q3244, Q3245) gets a
/// Notifications row: only when the Workers choice brings them back.
pub(crate) fn worker_event_gets_row(db: &Connection, project_id: &str, session_id: &str) -> bool {
    !is_worker(db, project_id, session_id) || worker_alerts().rows()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_reads_off_by_default() {
        assert_eq!(WorkerAlerts::from_setting(None), WorkerAlerts::Off);
        assert_eq!(WorkerAlerts::from_setting(Some("off")), WorkerAlerts::Off);
        assert_eq!(WorkerAlerts::from_setting(Some("bogus")), WorkerAlerts::Off);
        assert_eq!(
            WorkerAlerts::from_setting(Some("silent")),
            WorkerAlerts::Silent
        );
        assert_eq!(
            WorkerAlerts::from_setting(Some("sound")),
            WorkerAlerts::Sound
        );
        assert!(!WorkerAlerts::Off.rows());
        assert!(WorkerAlerts::Silent.rows());
    }
}
